// DeskAura 前端 启动流程、文件扫描、拖放入盒、后端事件监听、外观选项
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

  declareModule('main', ['state', 'layout', 'drag-select', 'weather', 'widgets', 'render', 'modals', 'box-rename', 'context-menu', 'toolbar', 'undo']);

  let perfInitLogged = false;
  async function init() {
    const t0 = performance.now();
    let scanMs = 0, itemCount = 0, iconCount = 0, unchanged = false;
    if (invoke) {
      const tScan = performance.now();
      const res = await invoke('get_desktop_items', { knownSignature: lastDesktopSignature, knownIcons: knownIconMap() });
      scanMs = Math.round(performance.now() - tScan);
      if (res && typeof res === 'object' && !Array.isArray(res) && 'items' in res) {
        if (!res.unchanged) {
          desktopItems = mergeDesktopItems(res.items);
          lastDesktopSignature = res.signature;
        }
        // 未变化时复用内存中的桌面条目，跳过图标数据 IPC 传输
        unchanged = !!res.unchanged;
        if (Array.isArray(res.items)) {
          itemCount = res.items.length;
          iconCount = res.items.filter(i => i && i.icon_data).length;
        }
      } else if (Array.isArray(res)) {
        desktopItems = res;
        itemCount = res.length;
        iconCount = res.filter(i => i && i.icon_data).length;
      }
      const portalDirs = [];
      for (const b of boxes) {
        if ((!b.widgetType || b.widgetType === 'files') && b.portalPath) {
          const activeDir = getActivePortalDir(b);
          portalDirs.push(activeDir);
          const portalItems = await invoke('get_folder_items', { folderPath: activeDir });
          // 传送门目录里常有照片：超大图标（整张原图）直接丢掉，别让它撑爆 JS 堆
          portalCache[b.id] = Array.isArray(portalItems)
            ? portalItems.map(it => (it && it.icon_data && it.icon_data.length > MAX_ICON_BYTES
              ? { ...it, icon_data: null }
              : it))
            : portalItems;
        }
      }
      await invoke('watch_directories', { extraDirs: portalDirs });
    }
    const tRender = performance.now();
    renderDesktop(searchInput.value);
    const renderMs = Math.round(performance.now() - tRender);
    // 性能埋点：冷启动第一条必记，之后只在明显变慢（>800ms）时记，避免刷爆诊断日志
    const total = Math.round(performance.now() - t0);
    if (invoke && (!perfInitLogged || total > 800)) {
      perfInitLogged = true;
      invoke('log_perf', {
        msg: `init ${total}ms（扫描 ${scanMs}ms / 渲染 ${renderMs}ms）· 条目 ${itemCount} · 回传图标 ${iconCount}`
          + ` · 签名未变=${unchanged} · 启动至今 ${Math.round(performance.now())}ms`
      }).catch(() => {});
    }
  }

  // 桌面扫描签名缓存（增量：签名未变则不重复传输图标数据）
  let lastDesktopSignature = null;

  // 图标增量：后端只回传变动项的 base64，未变项带 icon_unchanged 标记，
  // 这里用本地缓存补齐 —— 桌面动一个文件不再重发几 MB 的图标数据
  const desktopIconCache = new Map();
  // 图标缓存上限：Map 保持插入顺序，先删再设 = 刷新成最新；超限时从队首淘汰最久未用的，
  // 避免长时间运行、频繁换图标时内存只增不减。
  const ICON_CACHE_MAX = 2000;

  function rememberIcon(path, modified, data) {
    // 超大图标（整张原图）不进缓存：留在内存里只会让 V8 的完整 GC 变成 0.6 秒的整页冻结
    if (!data || data.length > MAX_ICON_BYTES) return;
    desktopIconCache.delete(path);
    desktopIconCache.set(path, { modified, data });
    while (desktopIconCache.size > ICON_CACHE_MAX) {
      const oldest = desktopIconCache.keys().next().value;
      desktopIconCache.delete(oldest);
    }
  }

  function knownIconMap() {
    const out = {};
    desktopItems.forEach(it => {
      if (it && it.path && it.icon_data) out[it.path] = it.modified || 0;
    });
    return out;
  }

  function mergeDesktopItems(incoming) {
    const prevByPath = new Map(desktopItems.map(i => [i.path, i]));
    const merged = incoming.map(item => {
      const modified = item.modified || 0;
      if (item.icon_data) {
        if (item.icon_data.length > MAX_ICON_BYTES) return { ...item, icon_data: null };
        rememberIcon(item.path, modified, item.icon_data);
        return item;
      }
      if (!item.icon_unchanged) return item;
      const hit = desktopIconCache.get(item.path);
      if (hit && hit.data && hit.modified === modified) return { ...item, icon_data: hit.data };
      const prev = prevByPath.get(item.path);
      if (prev && prev.icon_data && (prev.modified || 0) === modified) {
        rememberIcon(item.path, modified, prev.icon_data);
        return { ...item, icon_data: prev.icon_data };
      }
      return item;
    });
    const alive = new Set(merged.map(i => i.path));
    Array.from(desktopIconCache.keys()).forEach(k => { if (!alive.has(k)) desktopIconCache.delete(k); });
    return merged;
  }

  // 「清理图标缓存并刷新」必须连前端缓存一起清，否则后端以为图标没变不再重发
  function resetDesktopScanCache() {
    lastDesktopSignature = null;
    desktopIconCache.clear();
  }

  // ===== 拖拽入盒：从资源管理器 / 浏览器把文件拖到盒子 =====
  let dragHoverBoxId = null;

  function boxAtPoint(x, y) {
    for (let i = boxes.length - 1; i >= 0; i--) {
      const b = boxes[i];
      const w = b.w || 340;
      const h = b.collapsed ? 42 : (b.h || 300);
      if (x >= b.x && x <= b.x + w && y >= b.y && y <= b.y + h) return b;
    }
    return null;
  }

  function setDragHover(boxId) {
    if (dragHoverBoxId === boxId) return;
    dragHoverBoxId = boxId;
    document.querySelectorAll('.fence-box.drag-over').forEach(el => el.classList.remove('drag-over'));
    if (boxId) {
      const el = document.querySelector(`.fence-box[data-id="${boxId}"]`);
      if (el) el.classList.add('drag-over');
    }
  }

  async function handleDropToBox(box, paths) {
    if (!box || !Array.isArray(paths) || paths.length === 0) return;
    if (box.portalPath) {
      const dir = getActivePortalDir(box);
      const r = await movePathsWithConflict(paths, dir);
      await init();
      if (r.moved.length) {
        showToast(`已移动 ${r.moved.length}/${paths.length} 项到「${box.title}」`
          + (r.skipped.length ? `，${r.skipped.length} 项跳过` : ''));
      } else {
        showToast('移动失败：' + (r.error || '没有项目被移动'));
      }
      return;
    }
    const n = classifyPathsToBox(paths, box.id);
    saveState();
    renderDesktop(searchInput.value);
    showToast(`已收纳 ${n || paths.length} 项到「${box.title}」`);
  }

  if (window.__TAURI__?.webview?.getCurrentWebview) {
    try {
      window.__TAURI__.webview.getCurrentWebview().onDragDropEvent((ev) => {
        const p = ev.payload || {};
        const dpr = window.devicePixelRatio || 1;
        const x = (p.position?.x || 0) / dpr;
        const y = (p.position?.y || 0) / dpr;
        if (p.type === 'over' || p.type === 'enter') {
          const box = boxAtPoint(x, y);
          setDragHover(box ? box.id : null);
        } else if (p.type === 'drop') {
          const box = boxAtPoint(x, y) || boxes.find(b => b.id === dragHoverBoxId) || null;
          setDragHover(null);
          handleDropToBox(box, p.paths);
        } else {
          setDragHover(null);
        }
      });
    } catch (_) {}
  }

  // ===== 待办到点提醒 =====
  // 排期逻辑在 state.js（scheduleTodoReminder / fireDueTodos）：按最近一条到期时间挂单次定时器，
  // 待办一改就重排。这里只需要启动时排一次 —— 之后所有改动都会经 saveWidgetData 自动重排。
  scheduleTodoReminder();

  let lastNativeHidden = hideNativeDeskIcons;
  if (listen) {
    listen('clipboard-changed', (ev) => {
      // 后端 v2 起发送 JSON 字符串（文本带截断标记、图片带缓存路径）；旧的纯文本负载仍兼容
      let item = null;
      const rawPayload = ev.payload;
      if (typeof rawPayload === 'string') {
        if (rawPayload.startsWith('{')) {
          try { item = JSON.parse(rawPayload); } catch (_) {}
        }
        if (!item) item = { kind: 'text', text: rawPayload, truncated: false };
      } else if (rawPayload && typeof rawPayload === 'object') {
        item = rawPayload;
      }
      if (!item) return;
      const nowStr = new Date().toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit' });
      if (item.kind === 'image') {
        if (!item.path || clipboardHistory.some(x => x.kind === 'image' && x.path === item.path)) return;
        clipboardHistory.unshift({ id: Date.now() + Math.random(), kind: 'image', path: item.path, time: nowStr, pinned: false });
      } else {
        const text = String(item.text || '');
        if (!text.trim()) return;
        const existingIdx = clipboardHistory.findIndex(x => x.text === text);
        if (existingIdx >= 0) {
          const [existing] = clipboardHistory.splice(existingIdx, 1);
          existing.time = nowStr;
          if (existing.kind !== 'image') existing.truncated = !!item.truncated;
          clipboardHistory.unshift(existing);
        } else {
          clipboardHistory.unshift({ id: Date.now() + Math.random(), kind: 'text', text, time: nowStr, pinned: false, truncated: !!item.truncated });
        }
      }
      // 保留所有置顶项 + 最多 50 条普通记录
      const pinned = clipboardHistory.filter(x => x.pinned);
      const normal = clipboardHistory.filter(x => !x.pinned).slice(0, 50);
      clipboardHistory = [...pinned, ...normal];

      if (item.kind === 'text' && noteData.autoClip) {
        const clipText = String(item.text || '');
        if (clipText.trim()) {
          const note = activeNote();
          note.text = note.text ? `${note.text}\n${clipText}` : clipText;
        }
      }

      saveWidgetData();
      if (!stage.classList.contains('hidden-mode') && (boxes.some(b => b.widgetType === 'clipboard') || (noteData.autoClip && boxes.some(b => b.widgetType === 'note')))) {
        renderDesktop(searchInput.value);
      }
    });

    let fsDebounce = null;
    listen('fs-changed', () => {
      if (stage.classList.contains('hidden-mode')) return;
      clearTimeout(fsDebounce);
      fsDebounce = setTimeout(() => init(), 320);
    });
    listen('auto-organized', (ev) => {
      const p = typeof ev.payload === 'string' ? { name: ev.payload, path: '' } : (ev.payload || {});
      showToast(`已自动归类「${p.name || '新项目'}」到「新建文件」`, p.path
        ? { label: '打开', run: () => invoke('open_item', { path: p.path }) }
        : null);
      if (!stage.classList.contains('hidden-mode')) init();
    });
    listen('tray-action', (ev) => {
      const a = ev.payload;
      if (a === 'toggle_boxes') toggleVisibility();
      else if (a === 'arrange_boxes') arrangeAllBoxes();
      else if (a === 'new_file') createNewInBundle('file', true);
      else if (a === 'open_bundle') invoke('check_bundle_folder', { baseDir: '' }).then(f => { if (f) invoke('open_item', { path: f }); });
    });
    listen('desktop-icons-state', (ev) => {
      hideNativeDeskIcons = !!ev.payload;
      if (hideNativeDeskIcons !== lastNativeHidden) {
        saveState();
        lastNativeHidden = hideNativeDeskIcons;
        showToast(hideNativeDeskIcons ? '已隐藏系统原桌面图标' : '已恢复系统原桌面图标');
      }
      updateDeskIconsButtonUI();
    });
    // 快捷键改了之后，搜索框提示与按钮 tooltip 跟着变
    function applyHotkeyHints(cfg) {
      if (!cfg) return;
      const search = (cfg.search || '').trim();
      const boxes = (cfg.boxes || '').trim();
      const inp = document.getElementById('search-input');
      if (inp) {
        inp.placeholder = search
          ? `搜索应用或文件 (${search} 随时呼出 / Enter 打开)...`
          : '搜索应用或文件 (Enter 打开)...';
      }
      const bs = document.getElementById('btn-search');
      if (bs) bs.title = search || '全局搜索';
      const bt = document.getElementById('btn-toggle');
      if (bt) bt.title = boxes || '显示 / 隐藏盒子';
    }

    listen('peek-state', (ev) => setPeekUI(!!ev.payload));
    listen('global-search', () => { setPeekUI(true); stage.classList.remove('hidden-mode'); toggleSearch(); });
    listen('hotkeys-status', (ev) => {
      const s = ev.payload || {};
      const labels = { peek: '顶层呼出', search: '全局搜索', boxes: '显隐盒子' };
      if (s.config) applyHotkeyHints(s.config);
      const fb = Array.isArray(s.fallbacks) ? s.fallbacks : [];
      if (fb.length) {
        // 同一个避让结果只提示一次，避免每次启动都弹
        try {
          const stamp = JSON.stringify(fb);
          if (localStorage.getItem('deskaura_hk_fb') !== stamp) {
            localStorage.setItem('deskaura_hk_fb', stamp);
            showToast('⚠ ' + fb.map(([a, c]) => `${labels[a] || a} 被占用，已改用 ${c}`).join('；'));
          }
        } catch (_) {}
      }
      const failed = Array.isArray(s.failed) ? s.failed : [];
      if (failed.length) {
        showToast('⚠ 快捷键注册失败：' + failed.map(a => labels[a] || a).join(' / ') + '，可在设置中换一个');
      }
    });
    listen('settings-changed', (ev) => {
      const p = ev.payload || {};
      const key = p.key, value = p.value;
      if (key === 'glassPreset') { applyGlassPreset(value); saveState(); }
      else if (key === 'wallpaperTint') { applyLiquidOptions({ wallpaperTint: !!value }); }
      else if (key === 'liquidFlow') { applyLiquidOptions({ liquidFlow: !!value }); }
      else if (key === 'breathingChrome') { applyLiquidOptions({ breathingChrome: !!value }); }
      else if (key === 'privacyMode') { applyLiquidOptions({ privacyMode: !!value }); }
      else if (key === 'boxCollision') {
        boxCollisionEnabled = !!value;
        localStorage.setItem('deskaura_box_collision', boxCollisionEnabled ? '1' : '0');
        if (boxCollisionEnabled && deoverlapAllBoxes()) { saveState(); renderDesktop(searchInput.value); }
      }
      else if (key === 'uiDensity') { applyLiquidOptions({ uiDensity: value || 'normal' }); }
      else if (key === 'fxLevel') { applyLiquidOptions({ fxLevel: value || 'high' }); }
      else if (key === 'layoutPreset') {
        const names = { grid: '网格', cascade: '阶梯错位', stack: '单列堆叠', sides: '两侧留空' };
        if (applyLayoutPreset(value)) {
          showToast(`已套用「${names[value] || value}」布局`, { label: '撤销', run: () => { if (restoreLayoutUndo()) showToast('已恢复之前的布局'); } });
        }
      }
      else if (key === 'layoutUndo') {
        if (!restoreLayoutUndo()) showToast('没有可撤销的布局调整');
      }
      else if (key === 'layoutKeepSize') {
        setLayoutKeepSize(!!value);
      }
      else if (key === 'gridSnap') {
        setGridSnapEnabled(!!value);
      }
      else if (key === 'refreshWallpaperTint') { refreshWallpaperTint(true); }
      else if (key === 'autoCollapsePill') { autoCollapsePill = !!value; saveState(); applyPillAutoCollapseState(); }
      else if (key === 'hideNativeDeskIcons') {
        if (hideNativeDeskIcons !== !!value) {
          hideNativeDeskIcons = !!value;
          lastNativeHidden = hideNativeDeskIcons;
          saveState();
          updateDeskIconsButtonUI();
          const chk = document.getElementById('chk-hide-desk-icons');
          if (chk) chk.checked = !!value;
        }
      }
      else if (key === 'hotkeys') {
        applyHotkeyHints(value);
      }
      else if (key === 'reset_layout') {
        boxes = JSON.parse(JSON.stringify(DEFAULT_BOXES));
        manualMap = {};
        portalNavStack = {};
        saveState();
        init();
        showToast('已恢复默认布局');
      }
    });
    listen('config-imported', async (ev) => {
      try {
        await applyImportedConfig(JSON.parse(ev.payload));
        showToast('已从设置窗口恢复桌面布局与数据');
      } catch (_) { showToast('配置文件格式无效'); }
    });
    listen('clip-history-cleared', () => {
      clipboardHistory = [];
      saveWidgetData();
      renderDesktop(searchInput.value);
    });
    listen('weather-refresh', () => {
      weatherCache = null;
      localStorage.removeItem('deskaura_weather_cache');
      renderDesktop(document.getElementById('search-input').value);
    });
    listen('wallpaper-changed', (ev) => {
      if (liquidOpts.wallpaperTint && ev.payload) {
        applyWallpaperTintPayload(ev.payload, false);
      }
    });
  }

  window.addEventListener('contextmenu', (e) => {
    // 只有 DeskAura 自有元素保留自定义菜单；其余一律用 Windows 系统右键菜单。
    if (e.target.closest && e.target.closest('.icon-card, .fence-header, #ctx-menu, #control-pill, #search-bar, #modal-overlay, .w-input, .note-area')) return;
    e.preventDefault();
    hideContextMenu();
    if (invoke) invoke('show_native_desktop_menu_at_cursor').catch(() => {});
  });

  // ===== 交互状态看门狗：拖拽 / 缩放 / 框选如果漏掉收尾，4 秒内自动恢复穿透 =====
  // 只在按下鼠标之后才启用：拖拽必然从 mousedown 开始，空闲时没必要每 4 秒白跑一次 IPC。
  // 一旦确认不在拖拽就立刻收尾并停表，下一次按下鼠标再重新启用。
  let watchdogTimer = null;
  let watchdogSawBusy = false;
  function startInteractionWatchdog() {
    if (watchdogTimer) return;
    watchdogSawBusy = false;
    watchdogTimer = setInterval(() => {
      if (!invoke || modalOpen) return;
      const lasso = document.getElementById('lasso-box');
      const busy = document.querySelector('.fence-box.dragging, .icon-card.dragging-source')
        || (lasso && lasso.style.display === 'block');
      if (busy) {
        watchdogSawBusy = true;
        return;
      }
      clearInterval(watchdogTimer);
      watchdogTimer = null;
      if (watchdogSawBusy) invoke('set_interacting', { active: false }).catch(() => {});
      watchdogSawBusy = false;
    }, 4000);
  }
  window.addEventListener('mousedown', startInteractionWatchdog, true);

  // ===== Top-level Apple Liquid Glass 视觉选项、壁纸亮度自适应与隐私模式 =====
  let liquidOpts = {
    wallpaperTint: localStorage.getItem('deskaura_wallpaper_tint') !== '0',
    liquidFlow: localStorage.getItem('deskaura_liquid_flow') !== '0',
    breathingChrome: localStorage.getItem('deskaura_breathing_chrome') !== '0',
    privacyMode: localStorage.getItem('deskaura_privacy_mode') === '1',
    uiDensity: localStorage.getItem('deskaura_ui_density') || 'normal',
    // 特效等级：high 全量毛玻璃 / mid 模糊减半 / low 关掉 backdrop-filter 与流光动画
    fxLevel: localStorage.getItem('deskaura_fx_level') || 'high',
  };

  function updatePrivacyButtonUI() {
    const btn = document.getElementById('btn-privacy');
    if (btn) btn.classList.toggle('active', !!liquidOpts.privacyMode);
  }

  // 高刷检测只用于诊断日志：盒子上已不挂任何常驻动画（见 styles.css 说明），
  // 不需要再按帧率切换样式，这里仅记录一次，便于以后排查类似问题。
  function detectRefreshRate() {
    let frames = 0;
    const t0 = performance.now();
    const tick = () => {
      frames++;
      const dt = performance.now() - t0;
      if (dt < 500) { requestAnimationFrame(tick); return; }
      const hz = Math.round(frames / (dt / 1000));
      if (invoke) {
        invoke('log_perf', { msg: `渲染帧率约 ${hz}Hz` }).catch(() => {});
      }
    };
    requestAnimationFrame(tick);
  }
  detectRefreshRate();

  function applyLiquidOptions(patch = {}) {
    Object.assign(liquidOpts, patch);
    localStorage.setItem('deskaura_wallpaper_tint', liquidOpts.wallpaperTint ? '1' : '0');
    localStorage.setItem('deskaura_liquid_flow', liquidOpts.liquidFlow ? '1' : '0');
    localStorage.setItem('deskaura_breathing_chrome', liquidOpts.breathingChrome ? '1' : '0');
    localStorage.setItem('deskaura_privacy_mode', liquidOpts.privacyMode ? '1' : '0');
    localStorage.setItem('deskaura_ui_density', liquidOpts.uiDensity);
    localStorage.setItem('deskaura_fx_level', liquidOpts.fxLevel);

    document.body.classList.toggle('tint-off', !liquidOpts.wallpaperTint);
    document.body.classList.toggle('liquid-flow', !!liquidOpts.liquidFlow);
    document.body.classList.toggle('breathing-chrome', !!liquidOpts.breathingChrome);
    document.body.classList.toggle('privacy-mode', !!liquidOpts.privacyMode);
    document.body.classList.toggle('fx-mid', liquidOpts.fxLevel === 'mid');
    document.body.classList.toggle('fx-low', liquidOpts.fxLevel === 'low');
    document.body.classList.remove('ui-compact', 'ui-cozy');
    if (liquidOpts.uiDensity === 'compact') document.body.classList.add('ui-compact');
    else if (liquidOpts.uiDensity === 'cozy') document.body.classList.add('ui-cozy');
    updatePrivacyButtonUI();
    requestAnimationFrame(syncHitRects);
  }

  function applyWallpaperTintPayload(payload, notify = false) {
    if (!payload) return;
    let r, g, b, lum = 0.35;
    if (Array.isArray(payload) && payload.length === 3) {
      [r, g, b] = payload;
    } else if (typeof payload === 'object' && typeof payload.r === 'number') {
      r = payload.r; g = payload.g; b = payload.b;
      if (typeof payload.luminance === 'number') lum = payload.luminance;
    } else return;
    const val = `${r}, ${g}, ${b}`;
    document.documentElement.style.setProperty('--wallpaper-tint', val);
    document.body.classList.toggle('wallpaper-bright', lum > 0.62);
    localStorage.setItem('deskaura_wallpaper_rgb', val);
    localStorage.setItem('deskaura_wallpaper_lum', String(lum.toFixed(3)));
    if (notify) showToast('已从当前壁纸重新拾取环境光与亮度对比度');
  }

  async function refreshWallpaperTint(notify = false) {
    if (!invoke) return;
    try {
      const tint = await invoke('get_wallpaper_tint');
      if (tint) applyWallpaperTintPayload(tint, notify);
    } catch (_) {}
  }

  const btnPrivacy = document.getElementById('btn-privacy');
  if (btnPrivacy) {
    btnPrivacy.addEventListener('click', () => {
      applyLiquidOptions({ privacyMode: !liquidOpts.privacyMode });
      if (window.__TAURI__?.event) window.__TAURI__.event.emit('settings-changed', { key: 'privacyMode', value: liquidOpts.privacyMode });
      showToast(liquidOpts.privacyMode ? '已开启隐私遮罩（悬停单条可临时查看）' : '已关闭隐私遮罩');
    });
  }

  const cachedRgb = localStorage.getItem('deskaura_wallpaper_rgb');
  const cachedLum = parseFloat(localStorage.getItem('deskaura_wallpaper_lum') || '0.35');
  if (cachedRgb) {
    document.documentElement.style.setProperty('--wallpaper-tint', cachedRgb);
    document.body.classList.toggle('wallpaper-bright', cachedLum > 0.62);
  }

  // 若 localStorage 为空（如重装或 WebView2 目录重置），尝试从 Rust 原子备份 state.json 自动恢复
  async function bootHydrateFromAtomicIfEmpty() {
    if (!invoke || hadStoredBoxesAtBoot) return;
    try {
      const raw = await invoke('load_app_state_atomic');
      if (raw) {
        const parsed = JSON.parse(raw);
        if (parsed && Array.isArray(parsed.boxes) && parsed.boxes.length > 0) {
          await applyImportedConfig(parsed);
          showToast('已从本地原子备份自动恢复桌面布局');
        }
      }
    } catch (_) {}
  }

  applyLiquidOptions();
  applyGlassPreset(glassPreset);
  updateDeskIconsButtonUI();
  applyPillAutoCollapseState();
  syncClipboardBackendState();
  if (deoverlapAllBoxes()) saveState();
  if (invoke) {
    invoke('set_auto_organize', { enable: localStorage.getItem('deskaura_auto_organize') !== '0' }).catch(() => {});
    refreshWallpaperTint(false);
  }
  if (hideNativeDeskIcons && invoke) invoke('toggle_native_desktop_icons', { hide: true });
  // 静默检查更新：每 24 小时一次，启动 8 分钟后进行（避开启动瞬间），发现新版只提示不自动安装
  setTimeout(async () => {
    if (!invoke) return;
    try {
      const last = Number(localStorage.getItem('deskaura_update_check') || 0);
      if (Date.now() - last < 24 * 3600 * 1000) return;
      const info = await invoke('check_update');
      localStorage.setItem('deskaura_update_check', String(Date.now()));
      if (info && info.available && info.new_version) {
        showToast(`发现新版本 v${info.new_version}（当前 v${info.current_version}），可到设置里更新`, {
          label: '打开设置',
          run: () => invoke('open_settings_window').catch(() => {})
        });
      }
    } catch (_) {}
  }, 8 * 60 * 1000);
  bootHydrateFromAtomicIfEmpty().then(() => {
    init();
    emitWidgetState();
  });

  // 启动末尾统一校验模块依赖图：少加载一个文件 / 改名漏改 / 顺序错位时立刻抛错，
  // 而不是让某个功能点安静地失效。详见 js/modules.js。
  verifyModules();
