// DeskAura 前端 工具条、搜索栏、显隐切换、窗口尺寸变化
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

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
    if (!active) requestAnimationFrame(syncHitRects);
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
    saveState();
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

  function showSearch(focusNow = true) {
    searchBar.classList.add('active'); syncHitRects();
    if (focusNow) { if (invoke) invoke('focus_window'); setTimeout(() => searchInput.focus(), 20); }
  }
  function hideSearch() {
    searchBar.classList.remove('active');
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
  searchInput.addEventListener('compositionend', (e) => { isComposing = false; renderDesktop(e.target.value); });
  searchInput.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !isComposing) {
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
    searchDebounce = setTimeout(() => renderDesktop(q), 65);
  });

  function toggleVisibility() {
    stage.classList.toggle('hidden-mode');
    clearSelection();
    syncHitRects();
  }

  document.getElementById('btn-search').addEventListener('click', toggleSearch);
  document.getElementById('btn-toggle').addEventListener('click', toggleVisibility);
  document.getElementById('btn-refresh').addEventListener('click', async () => { if (invoke) await invoke('clear_icon_cache'); await init(); showToast('已清理缓存并刷新全部图标'); });
  document.getElementById('btn-quit').addEventListener('click', () => invoke && invoke('quit_app'));

  // 注意：Alt+F / Alt+H 这类全局热键只在 Rust 侧注册一次，
  // 这里绝不能再处理一遍，否则按一下会触发两次（开→关），表现为「按了没反应」
  window.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      if (modalOpen) { if (diyModal.style.display === 'flex') cancelDiy(); else closeModal(); }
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
      const restored = tryRestoreTopologySnapshot();
      const moved = restored || rescaleBoxes(layoutViewport, now);
      const separated = deoverlapAllBoxes();
      layoutViewport = now;
      if (moved || separated) {
        saveState();
        renderDesktop(searchInput.value);
      }
      syncHitRects();
    }, 260);
  });
