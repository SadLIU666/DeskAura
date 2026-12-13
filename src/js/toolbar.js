// DeskAura 前端 工具条、搜索栏、显隐切换、窗口尺寸变化
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

  declareModule('toolbar', ['state', 'layout', 'render', 'widgets', 'modals', 'box-rename', 'context-menu', 'undo']);

  const controlPill = document.getElementById('control-pill');
  const pillGlider = document.getElementById('pill-glider');
  controlPill.querySelectorAll('.pill-btn').forEach(btn => {
    btn.addEventListener('mouseenter', () => {
      if (controlPill.classList.contains('auto-collapsed')) return;
      const pr = controlPill.getBoundingClientRect();
      const br = btn.getBoundingClientRect();
      pillGlider.style.width = br.width + 'px';
      pillGlider.style.transform = `translate3d(${br.left - pr.left}px, 0, 0)`;
      pillGlider.style.opacity = '1';
    });
  });
  controlPill.addEventListener('mouseleave', () => {
    pillGlider.style.opacity = '0';
    if (autoCollapsePill) { controlPill.classList.add('auto-collapsed'); requestAnimationFrame(syncHitRects); }
  });
  controlPill.addEventListener('mouseenter', () => {
    if (autoCollapsePill) { controlPill.classList.remove('auto-collapsed'); requestAnimationFrame(syncHitRects); }
  });

  function applyPillAutoCollapseState() {
    controlPill.classList.toggle('auto-collapsed', autoCollapsePill);
    pillGlider.style.opacity = '0';
    requestAnimationFrame(syncHitRects);
  }

  function setPeekUI(active) {
    isPeeking = active;
    document.body.classList.toggle('peek-active', active);
    // 进入顶层呼出时后端会清空命中区，前端必须同步把快照换成空，
    // 否则退出时内容相同会被去重，命中区永远停在空状态
    syncHitRects();
  }
  document.getElementById('peek-backdrop').addEventListener('click', () => {
    if (isPeeking && invoke) { invoke('set_peek_mode', { peek: false }); setPeekUI(false); }
  });

  function updateDeskIconsButtonUI() {
    const btn = document.getElementById('btn-desk-icons');
    btn.classList.toggle('active', hideNativeDeskIcons);
    btn.textContent = hideNativeDeskIcons ? '🖥️ 恢复原图标' : '🖥️ 隐藏原图标';
    // 「⋯」上有状态点，隐藏了系统图标时一眼能看出来
    const more = document.getElementById('btn-pill-more');
    if (more) more.classList.toggle('has-active', hideNativeDeskIcons);
  }
  function applyNativeDesktopIconsState(hide) {
    hideNativeDeskIcons = hide;
    saveState();
    updateDeskIconsButtonUI();
    if (invoke) invoke('toggle_native_desktop_icons', { hide });
  }
  document.getElementById('btn-desk-icons').addEventListener('click', () => {
    applyNativeDesktopIconsState(!hideNativeDeskIcons);
    showToast(hideNativeDeskIcons ? '已隐藏系统原桌面图标' : '已恢复系统原桌面图标');
  });
  function setNativeDeskIconsHidden(hide) {
    applyNativeDesktopIconsState(hide);
    showToast(hide ? '已隐藏系统原桌面图标' : '已恢复系统原桌面图标');
  }

  function arrangeAllBoxes() {
    // 「整理」同时也是贴边盒子的兜底出口：万一抓取条没抓住，
    // 点一下整理就能把所有贴边盒子拉回桌面并排好。
    const undocked = boxes.filter(b => b.edgeDock).length;
    boxes.forEach(b => {
      if (b.edgeDock) {
        b.edgeDock = '';
        b.x = Math.round(Math.max(24, Math.min(b.x, Math.max(24, window.innerWidth - (b.w || 340) - 24))));
      }
    });

    const startX = 36, startY = 64, gap = Math.max(20, BOX_MARGIN + 6), colW = 340;
    let curX = startX, curY = startY;
    const hdrH = document.body.classList.contains('ui-compact') ? 36 : (document.body.classList.contains('ui-cozy') ? 46 : 42);
    if (layoutKeepSize) {
      // 只挪位置、不改尺寸：按每个盒子当前宽高从左到右排，超出屏幕宽度就换行
      let rowH = 0;
      boxes.forEach(b => {
        if (b.locked) return;
        const r = getBoxBounds(b);
        if (curX > startX && curX + r.w > window.innerWidth - 24) { curX = startX; curY += rowH + gap; rowH = 0; }
        b.x = Math.round(curX);
        b.y = Math.round(curY);
        curX += r.w + gap;
        rowH = Math.max(rowH, r.h);
        const node = document.querySelector(`.fence-box[data-id="${b.id}"]`);
        if (node) {
          node.style.transform = `translate3d(${b.x}px, ${b.y}px, 0)`;
          if (typeof node.__applyColumns === 'function') node.__applyColumns();
        }
      });
    } else {
      boxes.forEach(b => {
        if (b.locked) return;
        const h = b.collapsed ? hdrH : (b.h || 300);
        if (curY + h > window.innerHeight - 24) { curY = startY; curX += colW + gap; }
        b.x = curX; b.y = curY; b.w = colW;
        curY += h + gap;
        const node = document.querySelector(`.fence-box[data-id="${b.id}"]`);
        if (node) {
          node.style.transform = `translate3d(${b.x}px, ${b.y}px, 0)`;
          node.style.width = b.w + 'px';
          if (typeof node.__applyColumns === 'function') node.__applyColumns();
        }
      });
    }
    saveState();
    invalidateBoxRects();
    if (undocked > 0) {
      renderDesktop(document.getElementById('search-input').value);
      showToast(`已取消 ${undocked} 个盒子的贴边并重新排列`);
    } else {
      setTimeout(syncHitRects, 380);
    }
  }

  // 顶部胶囊只留高频操作，其余全部收进「⋯」下拉，短一半且分组清晰
  function openPillMoreMenu(anchor) {
    const r = anchor.getBoundingClientRect();
    const click = (id) => { const b = document.getElementById(id); if (b) b.click(); };
    ctxMenu.innerHTML = '';
    menuAction('📝 新建文本文档', () => click('btn-new-file'));
    menuAction('📁 新建文件夹', () => click('btn-new-folder'));
    menuSep();
    menuAction(hideNativeDeskIcons ? '🖥️ 恢复 Windows 原桌面图标' : '🖥️ 隐藏 Windows 原桌面图标', () => click('btn-desk-icons'));
    menuAction('🔄 清理图标缓存并刷新', () => click('btn-refresh'));
    menuSep();
    menuAction('✕ 退出 DeskAura', () => click('btn-quit'), true);
    openMenuAt(r.right - 220, r.bottom + 8, 'pill-more');
  }
  document.getElementById('btn-pill-more').addEventListener('click', (e) => {
    e.stopPropagation();
    if (ctxMenu.style.display === 'flex' && ctxMenu.dataset.owner === 'pill-more') { hideContextMenu(); return; }
    openPillMoreMenu(e.currentTarget);
  });

  document.getElementById('btn-add-box').addEventListener('click', () => openDiyModal(null));
  document.getElementById('btn-new-file').addEventListener('click', () => createNewInBundle('file'));
  document.getElementById('btn-new-folder').addEventListener('click', () => createNewInBundle('folder'));
  document.getElementById('btn-arrange').addEventListener('click', arrangeAllBoxes);
  document.getElementById('btn-settings').addEventListener('click', async () => {
    // 打开独立设置窗口（仿 DeskBox 布局）；不可用时回退到内置弹窗
    if (invoke) {
      try { await invoke('open_settings_window'); return; } catch (_) {}
    }
    openSysModal();
  });

  const searchBar = document.getElementById('search-bar');
  const searchInput = document.getElementById('search-input');
  const stage = document.getElementById('desktop-stage');

  // ===== 命令面板：搜索框下方的分组结果（开始菜单应用 / 桌面文件 / 传送门 / 最近使用 / > 命令） =====
  const palettePanel = document.createElement('div');
  palettePanel.id = 'palette-panel';
  document.body.appendChild(palettePanel);
  let paletteItems = [];
  let paletteActive = -1;
  let paletteSeq = 0;
  let paletteTimer = null;

  const PALETTE_COMMANDS = [
    { label: '打开设置', hint: '设置', run: () => { const b = document.getElementById('btn-settings'); if (b) b.click(); } },
    { label: '一键整理所有盒子', hint: '整理', run: () => { const b = document.getElementById('btn-arrange'); if (b) b.click(); } },
    { label: '新建文本文档', hint: '文件', run: () => createNewInBundle('file') },
    { label: '新建文件夹', hint: '文件', run: () => createNewInBundle('folder') },
    { label: '隐藏 / 恢复 Windows 原桌面图标', hint: '桌面', run: () => { const b = document.getElementById('btn-desk-icons'); if (b) b.click(); } },
    { label: '清理图标缓存并刷新', hint: '刷新', run: () => { const b = document.getElementById('btn-refresh'); if (b) b.click(); } },
    { label: '退出 DeskAura', hint: '退出', run: () => { if (invoke) invoke('quit_app'); } }
  ];
  const PALETTE_GROUP_NAMES = { command: '命令', app: '开始菜单应用', file: '桌面文件', portal: '传送门文件', recent: '最近使用' };
  const PALETTE_GROUP_ORDER = ['command', 'app', 'file', 'portal', 'recent'];

  function portalSearchDirs() {
    const dirs = [];
    boxes.forEach(b => {
      if ((!b.widgetType || b.widgetType === 'files') && b.portalPath) {
        try { dirs.push(getActivePortalDir(b)); } catch (_) {}
      }
    });
    return dirs;
  }

  function hidePalette() {
    palettePanel.classList.remove('open');
    palettePanel.innerHTML = '';
    paletteItems = [];
    paletteActive = -1;
  }

  function renderPalette(groups) {
    palettePanel.innerHTML = '';
    paletteItems = [];
    paletteActive = -1;
    let any = false;
    PALETTE_GROUP_ORDER.forEach(kind => {
      const list = groups[kind] || [];
      if (!list.length) return;
      any = true;
      const head = document.createElement('div');
      head.className = 'palette-group';
      head.textContent = PALETTE_GROUP_NAMES[kind] || kind;
      palettePanel.appendChild(head);
      list.slice(0, 8).forEach(item => {
        const row = document.createElement('div');
        row.className = 'palette-item';
        const idx = paletteItems.length;
        if (idx === 0) { row.classList.add('active'); paletteActive = 0; }
        const ico = document.createElement('span');
        ico.className = 'palette-ico';
        const glyph = kind === 'command' ? '⌘' : kind === 'app' ? '🚀' : kind === 'recent' ? '🕘' : (item.is_dir ? '📁' : '📄');
        if (item.icon_data) {
          // 和盒子里同一套图标（icon 协议按需抽取），抽不出来才退回 emoji
          const img = document.createElement('img');
          img.className = 'palette-ico-img';
          img.alt = '';
          img.decoding = 'async';
          img.addEventListener('error', () => { ico.textContent = glyph; }, { once: true });
          img.src = item.icon_data;
          ico.appendChild(img);
        } else {
          ico.textContent = glyph;
        }
        const main = document.createElement('span');
        main.className = 'palette-main';
        main.textContent = item.name;
        const hint = document.createElement('span');
        hint.className = 'palette-hint';
        hint.textContent = item.sub || '';
        row.appendChild(ico); row.appendChild(main); row.appendChild(hint);
        row.addEventListener('mousedown', (e) => { e.preventDefault(); runPaletteItem(idx); });
        palettePanel.appendChild(row);
        paletteItems.push(item);
      });
    });
    if (!any) {
      const empty = document.createElement('div');
      empty.className = 'palette-empty';
      empty.textContent = '没有匹配结果';
      palettePanel.appendChild(empty);
    }
    palettePanel.classList.add('open');
    syncHitRects();
  }

  function clearSearchQuery() {
    // 点结果 / 回车打开之后，这次输入已经用完：字清掉，结果列表跟着收起。
    // 搜索框本身留着，方便接着打下一个词。进行中的搜索结果作废，免得晚到的响应把字又填回来。
    paletteSeq++;
    clearTimeout(paletteTimer);
    clearTimeout(searchDebounce);
    searchInput.value = '';
    syncSearchTextState();
    hidePalette();
    renderDesktop('');
  }

  function runPaletteItem(idx) {
    const item = paletteItems[idx];
    if (!item) { hidePalette(); return; }
    clearSearchQuery();
    if (item.kind === 'command') { item.run(); return; }
    // 顶层呼出时仍要退回桌面层，否则打开的窗口会被我们的浮层盖住。
    if (isPeeking && !modalOpen) {
      isPeeking = false;
      document.body.classList.remove('peek-active');
      if (invoke) invoke('set_peek_mode', { peek: false }).catch(() => {});
      syncHitRects();
    }
    if (invoke) invoke('open_item', { path: item.path }).catch(err => showToast('打开失败：' + (err && err.message ? err.message : err)));
  }

  function updatePalette(raw) {
    const q = String(raw || '').trim();
    if (!q) { hidePalette(); return; }
    if (q.startsWith('>')) {
      const kw = q.replace(/^>\s*/, '').toLowerCase();
      const items = PALETTE_COMMANDS
        .filter(c => !kw || c.label.toLowerCase().includes(kw))
        .map(c => ({ kind: 'command', name: c.label, sub: c.hint, run: c.run }));
      paletteSeq++;
      renderPalette({ command: items });
      return;
    }
    clearTimeout(paletteTimer);
    const seq = ++paletteSeq;
    paletteTimer = setTimeout(async () => {
      if (!invoke) return;
      let hits = [];
      try {
        hits = await invoke('search_all', { query: q, extraDirs: portalSearchDirs() }) || [];
      } catch (_) { hits = []; }
      if (seq !== paletteSeq) return; // 输入已变化，丢弃过期结果
      const ql = q.toLowerCase();
      // 桌面条目直接复用内存数据，避免再扫一遍磁盘
      const desktopHits = (typeof desktopItems !== 'undefined' ? desktopItems : [])
        .filter(it => textMatches(it.name, ql))
        .slice(0, 12)
        .map(it => ({ kind: 'file', name: it.name, path: it.path, is_dir: it.is_dir, icon_data: it.icon_data, sub: '桌面' }));
      const groups = { app: [], file: desktopHits, portal: [], recent: [] };
      hits.forEach(h => {
        const kind = groups[h.kind] ? h.kind : 'file';
        groups[kind].push({ kind, name: h.name, path: h.path, is_dir: h.is_dir, icon_data: h.icon_data, sub: PALETTE_GROUP_NAMES[kind] || '' });
      });
      renderPalette(groups);
    }, 90);
  }

  function movePalette(delta) {
    if (!paletteItems.length) return;
    paletteActive = (paletteActive + delta + paletteItems.length) % paletteItems.length;
    palettePanel.querySelectorAll('.palette-item').forEach((n, i) => n.classList.toggle('active', i === paletteActive));
    const active = palettePanel.querySelectorAll('.palette-item')[paletteActive];
    if (active) active.scrollIntoView({ block: 'nearest' });
  }


  function showSearch(focusNow = true) {
    searchBar.classList.add('active'); syncHitRects();
    if (focusNow) { if (invoke) invoke('focus_window'); setTimeout(() => searchInput.focus(), 20); }
  }
  function hideSearch() {
    searchBar.classList.remove('active');
    hidePalette();
    paletteSeq++;
    clearTimeout(paletteTimer);
    if (searchInput.value) { searchInput.value = ''; renderDesktop(''); }
    syncSearchTextState();
    syncHitRects();
    // 通过热键呼出搜索时会临时升到顶层，收起搜索后要退回桌面层，
    // 否则窗口一直停在前台挡住其它程序
    if (isPeeking && !modalOpen) {
      isPeeking = false;
      document.body.classList.remove('peek-active');
      if (invoke) invoke('set_peek_mode', { peek: false }).catch(() => {});
    }
  }
  // 有内容时才显示「清空」按钮，空的时候让输入框显得更干净
  function syncSearchTextState() {
    searchBar.classList.toggle('has-text', searchInput.value.length > 0);
  }
  // 搜索热键：已显示且已聚焦时再按一次就收起，否则呼出并聚焦
  function toggleSearch() {
    const visible = searchBar.classList.contains('active');
    const focused = document.activeElement === searchInput;
    if (visible && focused) { hideSearch(); return; }
    showSearch(true);
  }
  searchBar.addEventListener('mousedown', () => { if (invoke) invoke('focus_window'); setTimeout(() => searchInput.focus(), 10); });
  document.getElementById('btn-close-search').addEventListener('click', (e) => { e.stopPropagation(); hideSearch(); });

  let isComposing = false;
  searchInput.addEventListener('compositionstart', () => { isComposing = true; });
  searchInput.addEventListener('compositionend', (e) => { isComposing = false; updatePalette(e.target.value); renderDesktop(e.target.value); });
  searchInput.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown' && paletteItems.length) { e.preventDefault(); movePalette(1); return; }
    if (e.key === 'ArrowUp' && paletteItems.length) { e.preventDefault(); movePalette(-1); return; }
    if (e.key === 'Escape' && palettePanel.classList.contains('open')) { e.preventDefault(); hidePalette(); return; }
    if (e.key === 'Enter' && !isComposing) {
      // 面板有结果时优先打开当前高亮项（命令 / 应用 / 文件），否则沿用「打开第一张卡片」
      if (paletteItems.length && palettePanel.classList.contains('open')) {
        e.preventDefault();
        runPaletteItem(paletteActive >= 0 ? paletteActive : 0);
        return;
      }
      const firstCard = document.querySelector('.icon-card');
      if (firstCard) firstCard.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    }
  });
  let searchDebounce = null;
  searchInput.addEventListener('input', (e) => {
    if (isComposing) return;
    syncSearchTextState();
    clearTimeout(searchDebounce);
    const q = e.target.value;
    updatePalette(q);
    searchDebounce = setTimeout(() => renderDesktop(q), 65);
  });

  function toggleVisibility() {
    stage.classList.toggle('hidden-mode');
    clearSelection();
    syncHitRects();
  }

  document.getElementById('btn-search').addEventListener('click', toggleSearch);
  document.getElementById('btn-toggle').addEventListener('click', toggleVisibility);
  document.getElementById('btn-refresh').addEventListener('click', async () => { if (invoke) await invoke('clear_icon_cache'); resetDesktopScanCache(); await init(); showToast('已清理缓存并刷新全部图标'); });
  document.getElementById('btn-quit').addEventListener('click', () => invoke && invoke('quit_app'));

  // 注意：Alt+F / Alt+H 这类全局热键只在 Rust 侧注册一次，
  // 这里绝不能再处理一遍，否则按一下会触发两次（开→关），表现为「按了没反应」
  window.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      if (modalOpen) { if (diyModal.style.display === 'flex') cancelDiy(); else closeModal(); }
      else if (palettePanel.classList.contains('open')) hidePalette();
      else if (selectedPaths.size > 0) clearSelection();
      else if (isPeeking) { if (invoke) invoke('set_peek_mode', { peek: false }); setPeekUI(false); }
      else if (searchBar.classList.contains('active')) { if (searchInput.value) { searchInput.value = ''; renderDesktop(''); syncSearchTextState(); } else hideSearch(); }
      return;
    }
    // 选中图标后的标准文件快捷键；输入框 / 弹窗内不接管，避免抢走文本复制
    const el = e.target;
    const typing = el && ((el.matches && el.matches('input, textarea, [contenteditable="true"]'))
      || (el.closest && el.closest('.w-input, .note-area, #search-bar')));
    if (typing || modalOpen || !invoke) return;
    const paths = Array.from(selectedPaths);
    const ctrl = e.ctrlKey || e.metaKey;
    const key = String(e.key).toLowerCase();
    if (ctrl && key === 'c' && paths.length) { e.preventDefault(); copyFiles(paths, false); }
    else if (ctrl && key === 'x' && paths.length) { e.preventDefault(); copyFiles(paths, true); }
    else if (ctrl && key === 'v') { e.preventDefault(); pasteFiles(''); }
    else if (ctrl && key === 'z' && !e.shiftKey) { e.preventDefault(); undoLast(); }
    else if (e.altKey && e.key === 'Enter' && paths.length === 1) { e.preventDefault(); runBackend('show_item_properties', { path: paths[0] }); }
    else if (e.key === 'F2' && paths.length === 1) { e.preventDefault(); openRenameModal(findItemByPath(paths[0])); }
    else if (e.key === 'F2' && paths.length === 0 && lastActiveBoxId) {
      // 没选中文件时，F2 重命名最近点过的格子
      const b = boxes.find(x => x.id === lastActiveBoxId);
      if (b) { e.preventDefault(); openBoxRenameModal(b); }
    }
    else if (e.key === 'Delete' && e.shiftKey && paths.length) { e.preventDefault(); deletePathsPermanently(paths); }
    else if (e.key === 'Delete' && paths.length) { e.preventDefault(); trashPaths(paths, `已将 ${paths.length} 项移入回收站`); }
    else if (e.key === 'Enter' && paths.length === 1) { e.preventDefault(); invoke('open_item', { path: paths[0] }).catch(() => {}); }
  });

  let resizeTimer = null;
  window.addEventListener('resize', () => {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(() => {
      const now = { w: window.innerWidth, h: window.innerHeight };
      if (now.w === layoutViewport.w && now.h === layoutViewport.h) return;
      // 迁移前先存快照：比例迁移不一定符合预期，提示里直接给「撤销」
      saveLayoutUndoSnapshot('viewport');
      const restored = tryRestoreTopologySnapshot();
      const moved = restored || rescaleBoxes(layoutViewport, now);
      const separated = deoverlapAllBoxes();
      layoutViewport = now;
      invalidateBoxRects();
      if (moved || separated) {
        saveState();
        renderDesktop(searchInput.value);
        showToast('已按当前分辨率调整布局', { label: '撤销', run: () => { if (restoreLayoutUndo()) showToast('已恢复调整前的布局'); } });
      }
      syncHitRects();
    }, 260);
  });
