// DeskAura 前端 常量、应用状态与持久化（localStorage + 原子备份）
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

  declareModule('state', ['modules']);

  const invoke = window.__TAURI__?.core?.invoke;
  const listen = window.__TAURI__?.event?.listen;

  const DEFAULT_GLASS_COLOR = '#181820';
  const DEFAULT_GLASS_OPACITY = 0.50;
  const PRESET_COLORS = [
    { hex: '#181820', label: '默认高级深灰玻璃' }, { hex: '#1e293b', label: '岩板灰蓝' },
    { hex: '#0f172a', label: '午夜深蓝' }, { hex: '#1e1b4b', label: '星夜靛紫' },
    { hex: '#134e4a', label: '翡翠墨绿' }, { hex: '#3f1d2e', label: '暗夜酒红' },
    { hex: '#27272a', label: '石墨炭黑' }, { hex: '#0c4a6e', label: '深海蔚蓝' }
  ];

  const DEFAULT_BOXES = [
    { id: 'apps',  widgetType: 'files', title: '常用应用', icon: '⚡', x: 40,  y: 64,  w: 340, h: 310, color: DEFAULT_GLASS_COLOR, opacity: DEFAULT_GLASS_OPACITY, radius: 18, iconSize: 44, density: 'normal', hideLabels: false, locked: false, collapsed: false, edgeDock: '', sortBy: 'manual', customOrder: [], exts: ['lnk', 'exe', 'url'], portalPath: '' },
    { id: 'docs',  widgetType: 'files', title: '文档资料', icon: '📄', x: 400, y: 64,  w: 340, h: 310, color: DEFAULT_GLASS_COLOR, opacity: DEFAULT_GLASS_OPACITY, radius: 18, iconSize: 44, density: 'normal', hideLabels: false, locked: false, collapsed: false, edgeDock: '', sortBy: 'manual', customOrder: [], exts: ['pdf', 'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'txt', 'md'], portalPath: '' },
    { id: 'media', widgetType: 'files', title: '媒体素材', icon: '🎨', x: 40,  y: 396, w: 340, h: 300, color: DEFAULT_GLASS_COLOR, opacity: DEFAULT_GLASS_OPACITY, radius: 18, iconSize: 44, density: 'normal', hideLabels: false, locked: false, collapsed: false, edgeDock: '', sortBy: 'manual', customOrder: [], exts: ['png', 'jpg', 'jpeg', 'webp', 'gif', 'mp4', 'mp3', 'svg', '截图*'], portalPath: '' },
    { id: 'other', widgetType: 'files', title: '文件夹与其他', icon: '📁', x: 400, y: 396, w: 340, h: 300, color: DEFAULT_GLASS_COLOR, opacity: DEFAULT_GLASS_OPACITY, radius: 18, iconSize: 44, density: 'normal', hideLabels: false, locked: false, collapsed: false, edgeDock: '', sortBy: 'manual', customOrder: [], exts: [], portalPath: '' }
  ];

  const WIDGET_PRESETS = {
    clipboard: { id: 'widget_clipboard', widgetType: 'clipboard', title: '剪贴板', icon: '📋', w: 320, h: 340 },
    todo:      { id: 'widget_todo',      widgetType: 'todo',      title: '待办清单', icon: '✅', w: 320, h: 320 },
    note:      { id: 'widget_note',      widgetType: 'note',      title: '桌面随记', icon: '📝', w: 320, h: 280 },
    weather:   { id: 'widget_weather',   widgetType: 'weather',   title: '实时天气', icon: '🌤️', w: 320, h: 225 }
  };

  // 启动读取 localStorage 的统一入口：条目损坏（配额写坏、WebView2 异常等）时
  // 按条目不存在处理，绝不能让裸 JSON.parse 抛错把整段脚本挂掉——
  // 那样连后面的 state.json 原子备份恢复流程都轮不到执行
  const readStoredJson = (key, fallback) => {
    try {
      const raw = localStorage.getItem(key);
      return raw === null ? fallback : JSON.parse(raw);
    } catch (_) {
      return fallback;
    }
  };

  // 启动瞬间是否已有可用的本地布局。原子备份恢复只应在此为空时介入：
  // 否则后面的 deoverlap 会自动 saveState 写入默认布局，把恢复时机抢掉。
  // boxes 条目损坏视为「没有存过」，让 state.json 接管恢复。
  let boxesStoredOk = false;
  try {
    JSON.parse(localStorage.getItem('deskaura_boxes_v2'));
    boxesStoredOk = true;
  } catch (_) {
    boxesStoredOk = localStorage.getItem('deskaura_boxes_v2') === null;
  }
  const hadStoredBoxesAtBoot = boxesStoredOk && localStorage.getItem('deskaura_boxes_v2') !== null;
  let boxes = readStoredJson('deskaura_boxes_v2', null) || DEFAULT_BOXES;

  // ===== 间距统一（v0.6.4）：用户指定左右 63px / 上下 19px 作为所有文件格子的默认间距。
  // 只在版本号变化时执行一次，之后用户在 DIY 面板里的手动调整不会被覆盖 =====
  const GAP_SCHEMA_VER = 3;
  const UNIFIED_GAP = { x: 63, y: 19 };
  (function unifyBoxGaps() {
    if (Number(localStorage.getItem('deskaura_gap_schema')) === GAP_SCHEMA_VER) return;
    let changed = 0;
    boxes.forEach(b => {
      if (!b || b.widgetType !== 'files') return;
      if (Number(b.gapX) !== UNIFIED_GAP.x || Number(b.gapY) !== UNIFIED_GAP.y) {
        b.gapX = UNIFIED_GAP.x;
        b.gapY = UNIFIED_GAP.y;
        changed++;
      }
    });
    try { localStorage.setItem('deskaura_gap_schema', String(GAP_SCHEMA_VER)); } catch (_) {}
    if (changed) { try { localStorage.setItem('deskaura_boxes_v2', JSON.stringify(boxes)); } catch (_) {} }
  })();

  // 渲染异常兜底：出错时把错误写进窗口标题（开发时占屏幕看不到界面也能查），
  // 同时给用户一条看得见的提示 —— 只写标题的话，真实用户永远不知道界面已经坏了。
  // 5 秒内只提示一次，避免一个出错循环把提示刷满屏。
  let lastUiErrorToastAt = 0;
  function reportUiError(kind, detail) {
    const text = String(detail || '').slice(0, 80);
    document.title = kind + ': ' + text;
    const now = Date.now();
    if (now - lastUiErrorToastAt < 5000) return;
    lastUiErrorToastAt = now;
    try { showToast('界面出现异常：' + (text || '未知错误')); } catch (_) {}
  }
  window.addEventListener('error', (ev) => {
    reportUiError('ERR', ev.message || ev.error);
  });
  window.addEventListener('unhandledrejection', (ev) => {
    reportUiError('REJ', ev.reason);
  });

  // 渲染自检：把首屏渲染结果写进窗口标题（只写一次），开发时窗口不占屏幕也能确认界面正常。
  // 只在调试开关（localStorage.deskaura_debug = '1'）打开时启用，且最多轮询 30 秒，
  // 避免渲染失败时永久空转、也避免生产环境改掉窗口标题。
  (function selfCheckTitle() {
    if (localStorage.getItem('deskaura_debug') !== '1') return;
    let done = false;
    let tries = 0;
    const timer = setInterval(() => {
      if (done) return;
      if (++tries > 60) { clearInterval(timer); return; }
      const boxesN = document.querySelectorAll('.fence-box').length;
      if (!boxesN) return;
      const iconsN = document.querySelectorAll('.icon-card').length;
      document.title = `DeskAura OK · ${boxesN} 格 / ${iconsN} 图标`;
      done = true;
      clearInterval(timer);
    }, 500);
  })();

  let manualMap = readStoredJson('deskaura_manual_map', {});
  let hideNativeDeskIcons = localStorage.getItem('deskaura_hide_desk_icons') === '1';
  let autoCollapsePill = localStorage.getItem('deskaura_auto_pill') === '1';
  let glassPreset = localStorage.getItem('deskaura_glass_preset') || 'liquid';

  // ===== 布局视口基准：分辨率 / 缩放比变化时按比例迁移盒子，防止整批跑出屏幕 =====
  let layoutViewport = { w: window.innerWidth, h: window.innerHeight };
  // 布局撤销快照的存储键：必须声明在启动迁移之前，否则启动时存快照会踩到 TDZ
  const LAYOUT_UNDO_KEY = 'deskaura_layout_undo';

  function clampBoxToViewport(b, vw, vh) {
    const minVisibleX = 120;
    b.x = Math.min(Math.max(b.x, -(b.w - minVisibleX)), Math.max(0, vw - minVisibleX));
    b.y = Math.min(Math.max(b.y, 0), Math.max(0, vh - 60));
  }

  function rescaleBoxes(from, to) {
    if (!from || !to || from.w <= 0 || from.h <= 0) return false;
    if (Math.abs(from.w - to.w) < 2 && Math.abs(from.h - to.h) < 2) return false;
    const sx = to.w / from.w;
    const sy = to.h / from.h;
    boxes.forEach(b => {
      // 先夹宽度再定坐标：否则宽盒子在右侧贴边时 x = vw - 旧宽，会直接跑到屏幕外
      if (b.w > to.w - 40) b.w = Math.max(240, to.w - 80);
      if (b.edgeDock === 'right') { b.x = Math.max(0, to.w - (b.w || 340)); }
      else { b.x = Math.round(b.x * sx); }
      if (b.edgeDock !== 'left' && b.edgeDock !== 'right') b.y = Math.round(b.y * sy);
      if (b.y > to.h - 60) b.y = Math.max(0, to.h - 60);
      clampBoxToViewport(b, to.w, to.h);
    });
    return true;
  }

  // 启动时：读取上次记录的视口，按比例迁移并兜底 clamp
  (function restoreLayoutForViewport() {
    const cur = { w: window.innerWidth, h: window.innerHeight };
    let saved = null;
    try { saved = JSON.parse(localStorage.getItem('deskaura_layout_viewport') || 'null'); } catch (_) {}
    if (saved && saved.w > 0 && saved.h > 0) {
      // 迁移前先存快照：比例迁移在多屏 / 缩放比变化时不一定符合预期，要能一键退回
      if (Math.abs(saved.w - cur.w) >= 2 || Math.abs(saved.h - cur.h) >= 2) saveLayoutUndoSnapshot('viewport');
      rescaleBoxes(saved, cur);
    }
    boxes.forEach(b => clampBoxToViewport(b, cur.w, cur.h));
    layoutViewport = cur;
  })();

  // 功能格子持久化数据
  let clipboardHistory = readStoredJson('deskaura_clip_history', []);
  let todoList = readStoredJson('deskaura_todo_list', [{ id: 1, text: '体验 DeskAura 液态玻璃功能格子', done: false }]);
  // 随记数据：v1 单条 {text,autoClip}，v2 多条 {notes:[{id,text,ts}],activeId,autoClip}；读取与导入统一走归一化
  const normalizeNoteData = (raw) => {
    let d = null;
    try { d = typeof raw === 'string' ? JSON.parse(raw) : raw; } catch (_) {}
    if (!d || typeof d !== 'object') d = {};
    if (Array.isArray(d.notes) && d.notes.length) {
      const notes = d.notes.map(n => ({ id: n.id, text: String(n.text || ''), ts: n.ts || Date.now() }));
      const activeId = notes.some(n => n.id === d.activeId) ? d.activeId : notes[0].id;
      return { autoClip: !!d.autoClip, activeId, notes };
    }
    return { autoClip: !!d.autoClip, activeId: 1, notes: [{ id: 1, text: String(d.text || ''), ts: Date.now() }] };
  };
  let noteData = normalizeNoteData(localStorage.getItem('deskaura_note_data'));
  const activeNote = () => noteData.notes.find(n => n.id === noteData.activeId) || noteData.notes[0];
  let weatherCache = readStoredJson('deskaura_weather_cache', null);

  // 天气家乡基准点。IP 定位只能到市级，宽带出口登记在广州/中山，命中以下任一条件视为在家（古镇镇）：
  // 1) 城市名在 HOME_IP_CITIES 里（覆盖从化等离古镇超过 60km 的广州远郊）；
  // 2) 定位坐标离古镇 <60km（城市名对不上时兜底；深圳约 91km、广州城区约 53km，阈值取中间）
  const WEATHER_HOME = { city: '中山市古镇镇', lat: 22.654, lon: 113.181 };
  const HOME_IP_CITIES = ['广州市', '中山市', 'Guangzhou', 'Zhongshan'];
  const haversineKm = (la1, lo1, la2, lo2) => {
    const rad = Math.PI / 180, R = 6371;
    const a = Math.sin((la2 - la1) * rad / 2) ** 2 + Math.cos(la1 * rad) * Math.cos(la2 * rad) * Math.sin((lo2 - lo1) * rad / 2) ** 2;
    return 2 * R * Math.asin(Math.sqrt(a));
  };
  const isHomeLocation = (cityName, la, lo) =>
    HOME_IP_CITIES.includes(cityName) || haversineKm(la, lo, WEATHER_HOME.lat, WEATHER_HOME.lon) < 60;
  // 自动刷新的状态放全局：格子内容重渲染会换一套闭包，靠代号让旧定时器自动失效
  let weatherAutoTimer = null;
  let weatherRenderGen = 0;

  let desktopItems = [];
  let portalCache = {};
  let portalNavStack = {};
  // 最近一次交互过的格子：没有选中文件时按 F2 就重命名它，和资源管理器习惯一致
  let lastActiveBoxId = null;
  let selectedPaths = new Set();
  let lastSelectedAnchor = { boxId: null, path: null };

  let modalOpen = false;
  let isPeeking = false;
  let editingBoxId = null;
  let pickedPortalPath = '';
  let renamingTarget = null;

  function resolveGlassPreset(preset) {
    if (preset !== 'auto') return preset || 'liquid';
    return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'obsidian' : 'crystal';
  }

  function applyGlassPreset(preset) {
    glassPreset = preset || 'liquid';
    const applied = resolveGlassPreset(glassPreset);
    document.body.classList.remove('theme-crystal', 'theme-obsidian');
    if (applied === 'crystal') document.body.classList.add('theme-crystal');
    else if (applied === 'obsidian') document.body.classList.add('theme-obsidian');
    document.querySelectorAll('#glass-preset-group .seg-btn').forEach(btn => {
      btn.classList.toggle('active', btn.dataset.glass === glassPreset);
    });
  }

  // 跟随系统深浅色：系统主题变化时自动重算
  if (window.matchMedia) {
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onSchemeChange = () => { if (glassPreset === 'auto') applyGlassPreset('auto'); };
    if (mq.addEventListener) mq.addEventListener('change', onSchemeChange);
    else if (mq.addListener) mq.addListener(onSchemeChange);
  }

  function showToast(msg, action) {
    const t = document.getElementById('toast');
    t.innerHTML = '';
    const label = document.createElement('span');
    label.textContent = msg;
    t.appendChild(label);
    if (action && invoke) {
      const btn = document.createElement('button');
      btn.textContent = action.label;
      btn.style.cssText = 'margin-left:10px;background:rgba(255,255,255,0.16);border:1px solid rgba(255,255,255,0.3);color:inherit;border-radius:99px;padding:2px 9px;cursor:pointer;pointer-events:auto;';
      btn.addEventListener('click', (e) => { e.stopPropagation(); action.run(); });
      t.appendChild(btn);
    }
    t.classList.add('show');
    clearTimeout(t._timer);
    t._timer = setTimeout(() => t.classList.remove('show'), action ? 5200 : 2600);
  }

  // ===== 多屏拓扑签名 & 原子文件备份 =====
  function getTopologyKey() {
    const dpr = Math.round((window.devicePixelRatio || 1) * 100);
    return `${window.innerWidth}x${window.innerHeight}@${dpr}`;
  }

  function saveTopologySnapshot() {
    try {
      const all = JSON.parse(localStorage.getItem('deskaura_topology_layouts') || '{}');
      const snap = {};
      boxes.forEach(b => {
        snap[b.id] = { x: b.x, y: b.y, w: b.w, h: b.h, edgeDock: b.edgeDock || '' };
      });
      all[getTopologyKey()] = snap;
      const keys = Object.keys(all);
      if (keys.length > 8) delete all[keys[0]];
      localStorage.setItem('deskaura_topology_layouts', JSON.stringify(all));
    } catch (_) {}
  }

  let topologySaveTimer = null;
  // 拓扑快照要遍历全部盒子并序列化，挪出 saveState 的热路径：200ms 内多次调用合并成一次
  function scheduleTopologySnapshot() {
    clearTimeout(topologySaveTimer);
    topologySaveTimer = setTimeout(() => {
      topologySaveTimer = null;
      saveTopologySnapshot();
    }, 200);
  }
  function flushTopologySnapshot() {
    if (!topologySaveTimer) return;
    clearTimeout(topologySaveTimer);
    topologySaveTimer = null;
    saveTopologySnapshot();
  }

  function tryRestoreTopologySnapshot() {
    // 读之前先把挂起的写入落盘，否则可能读到上一版快照
    flushTopologySnapshot();
    try {
      const all = JSON.parse(localStorage.getItem('deskaura_topology_layouts') || '{}');
      const snap = all[getTopologyKey()];
      if (!snap) return false;
      let restored = false;
      boxes.forEach(b => {
        if (snap[b.id]) {
          b.x = snap[b.id].x;
          b.y = snap[b.id].y;
          if (snap[b.id].w) b.w = snap[b.id].w;
          if (snap[b.id].h) b.h = snap[b.id].h;
          b.edgeDock = snap[b.id].edgeDock || '';
          clampBoxToViewport(b, window.innerWidth, window.innerHeight);
          restored = true;
        }
      });
      return restored;
    } catch (_) { return false; }
  }

  // ===== 布局撤销快照 =====
  // 分辨率迁移 / 一键布局预设都会整批挪动盒子，以前没有任何回退手段：
  // 迁移结果不理想只能手工一个个拖回去。这里在改动前存一份快照，改完可一键撤销。
  function saveLayoutUndoSnapshot(reason) {
    try {
      const snap = {
        at: Date.now(),
        reason: reason || '',
        boxes: boxes.map(b => ({
          id: b.id, x: b.x, y: b.y, w: b.w, h: b.h,
          collapsed: !!b.collapsed, edgeDock: b.edgeDock || '', preCollapse: b.preCollapse || null
        }))
      };
      localStorage.setItem(LAYOUT_UNDO_KEY, JSON.stringify(snap));
      return true;
    } catch (_) { return false; }
  }

  function restoreLayoutUndo() {
    let snap = null;
    try { snap = JSON.parse(localStorage.getItem(LAYOUT_UNDO_KEY) || 'null'); } catch (_) {}
    if (!snap || !Array.isArray(snap.boxes) || !snap.boxes.length) return false;
    const byId = new Map(snap.boxes.map(s => [s.id, s]));
    let changed = 0;
    boxes.forEach(b => {
      const s = byId.get(b.id);
      if (!s) return;
      if (b.x !== s.x || b.y !== s.y || b.w !== s.w || b.h !== s.h
          || !!b.collapsed !== !!s.collapsed || (b.edgeDock || '') !== (s.edgeDock || '')) changed++;
      b.x = s.x;
      b.y = s.y;
      if (s.w) b.w = s.w;
      if (s.h) b.h = s.h;
      b.collapsed = !!s.collapsed;
      b.edgeDock = s.edgeDock || '';
      b.preCollapse = s.preCollapse || null;
    });
    if (!changed) return false;
    try { localStorage.removeItem(LAYOUT_UNDO_KEY); } catch (_) {}
    saveState();
    renderDesktop(document.getElementById('search-input').value);
    if (typeof invalidateBoxRects === 'function') invalidateBoxRects();
    syncHitRects();
    return true;
  }

  // 状态拆两份落盘：布局外观（state.json，小而常改）与功能格子数据（widgets.json，最大且少改）。
  // 拖个盒子不必把几 MB 的剪贴板历史重写一遍，反之亦然；读取时后端会合并成一份给恢复流程用
  let atomicSaveTimer = null;
  function scheduleAtomicSave() {
    if (!invoke) return;
    clearTimeout(atomicSaveTimer);
    atomicSaveTimer = setTimeout(() => {
      atomicSaveTimer = null;
      if (!invoke) return;
      try {
        const payload = {
          boxes, manualMap, hideNativeDeskIcons, autoCollapsePill, glassPreset, layoutViewport,
          liquidOpts: typeof liquidOpts === 'object' ? liquidOpts : undefined
        };
        invoke('save_app_state_atomic', { jsonStr: JSON.stringify(payload) }).catch(() => {});
      } catch (_) {}
    }, 600);
  }

  let widgetsSaveTimer = null;
  function writeWidgetsStateNow() {
    if (!invoke) return;
    try {
      const payload = { clipboardHistory, todoList, noteData };
      invoke('save_widgets_state_atomic', { jsonStr: JSON.stringify(payload) }).catch(() => {});
    } catch (_) {}
  }
  function scheduleWidgetsAtomicSave() {
    if (!invoke) return;
    clearTimeout(widgetsSaveTimer);
    widgetsSaveTimer = setTimeout(() => {
      widgetsSaveTimer = null;
      writeWidgetsStateNow();
    }, 600);
  }

  function writeStateNow() {
    // 逐项容错：任何一项 localStorage 写入失败（如配额超限）都不能中断后面的保存和原子备份
    const safeSet = (key, val) => { try { localStorage.setItem(key, val); } catch (_) {} };
    safeSet('deskaura_boxes_v2', JSON.stringify(boxes));
    safeSet('deskaura_manual_map', JSON.stringify(manualMap));
    safeSet('deskaura_hide_desk_icons', hideNativeDeskIcons ? '1' : '0');
    safeSet('deskaura_auto_pill', autoCollapsePill ? '1' : '0');
    safeSet('deskaura_glass_preset', glassPreset);
    safeSet('deskaura_layout_viewport', JSON.stringify(layoutViewport));
    scheduleTopologySnapshot();
    scheduleAtomicSave();
  }

  // 首次调用立刻落盘（不丢数据），200ms 内的后续调用合并成一次尾随写入：
  // 拖拽结束、连续改设置这类操作不必每次都同步序列化 + 写盘。
  let saveStateTimer = null;
  let saveStateDirty = false;
  function saveState() {
    if (saveStateTimer) { saveStateDirty = true; return; }
    writeStateNow();
    saveStateTimer = setTimeout(() => {
      saveStateTimer = null;
      if (saveStateDirty) { saveStateDirty = false; writeStateNow(); }
    }, 200);
  }
  // 页面卸载 / 窗口关闭前把挂起的写入补齐，避免最后 200ms 的改动丢失
  window.addEventListener('pagehide', () => {
    if (widgetsSaveTimer) {
      clearTimeout(widgetsSaveTimer);
      widgetsSaveTimer = null;
      writeWidgetsStateNow();
    }
    if (!saveStateDirty && !saveStateTimer) return;
    saveStateDirty = false;
    if (saveStateTimer) { clearTimeout(saveStateTimer); saveStateTimer = null; }
    writeStateNow();
  });

  function saveWidgetData() {
    // 剪贴板历史体量最大：配额超限时从未置顶记录的尾部逐段裁剪重试，实在不行才清空文本历史
    let clipsSaved = false;
    for (let attempt = 0; attempt < 6 && !clipsSaved; attempt++) {
      try {
        localStorage.setItem('deskaura_clip_history', JSON.stringify(clipboardHistory));
        clipsSaved = true;
      } catch (_) {
        const pinned = clipboardHistory.filter(x => x.pinned);
        const normal = clipboardHistory.filter(x => !x.pinned);
        if (normal.length <= 10) break;
        clipboardHistory = [...pinned, ...normal.slice(0, normal.length - 10)];
      }
    }
    if (!clipsSaved) {
      try { localStorage.setItem('deskaura_clip_history', '[]'); } catch (_) {}
      clipboardHistory = [];
    }
    try { localStorage.setItem('deskaura_todo_list', JSON.stringify(todoList)); } catch (_) {}
    try { localStorage.setItem('deskaura_note_data', JSON.stringify(noteData)); } catch (_) {}
    if (weatherCache) { try { localStorage.setItem('deskaura_weather_cache', JSON.stringify(weatherCache)); } catch (_) {} }
    scheduleWidgetsAtomicSave();
    // 待办是唯一带「到点」语义的数据：任何改动都要重排提醒定时器
    scheduleTodoReminder();
  }

  // ===== 待办到点提醒 =====
  // 以前是 6 秒轮询 + 18 秒节流：不管有没有待办都一直在空转。
  // 现在按「最近一条未提醒的到期时间」挂单次定时器，待办一改（saveWidgetData）就重排。
  // 单次等待上限 10 分钟：防止用户改系统时间或休眠唤醒后错过。
  let todoReminderTimer = null;
  function scheduleTodoReminder() {
    if (todoReminderTimer) { clearTimeout(todoReminderTimer); todoReminderTimer = null; }
    // 存量数据可能是被写坏的非数组：排期只是附加动作，绝不能因此把 saveWidgetData 抛挂
    if (!Array.isArray(todoList)) return;
    const now = Date.now();
    let next = Infinity;
    todoList.forEach(t => {
      if (!t || t.done || t.reminded || !t.due) return;
      const ts = new Date(t.due).getTime();
      if (ts && ts < next) next = ts;
    });
    if (next === Infinity) return;
    const wait = Math.max(0, Math.min(next - now, 10 * 60 * 1000));
    todoReminderTimer = setTimeout(fireDueTodos, wait);
  }

  function fireDueTodos() {
    todoReminderTimer = null;
    if (!Array.isArray(todoList)) return;
    const now = Date.now();
    let fired = false;
    todoList.forEach(t => {
      if (!t || t.done || t.reminded || !t.due) return;
      const ts = new Date(t.due).getTime();
      if (ts && ts <= now) {
        t.reminded = true;
        fired = true;
        if (invoke) invoke('notify_todo', { title: '⏰ DeskAura 待办提醒', body: t.text }).catch(() => {});
      }
    });
    if (fired) {
      saveWidgetData();
      if (typeof renderDesktop === 'function') renderDesktop(searchInput.value);
    }
    scheduleTodoReminder();
  }
