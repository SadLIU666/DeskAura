// DeskAura 前端 右键菜单、盒内文件动作（复制 / 剪切 / 粘贴 / 回收站等）
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

  declareModule('context-menu', ['state', 'layout', 'render', 'modals', 'undo']);

  const ctxMenu = document.getElementById('ctx-menu');
  let menuFireAt = 0;
  // opts 可以传 true（兼容旧的危险项写法）或 { danger, hint, disabled }
  function menuAction(label, fn, opts = false) {
    const o = (opts && typeof opts === 'object') ? opts : { danger: !!opts };
    const div = document.createElement('div');
    div.className = 'ctx-item' + (o.danger ? ' danger' : '') + (o.disabled ? ' disabled' : '');
    // 菜单项是 div，补上 menuitem 语义与可聚焦性，键盘才能操作（见文件末尾的键盘导航）
    div.setAttribute('role', 'menuitem');
    div.tabIndex = -1;
    const labelEl = document.createElement('span');
    labelEl.className = 'ctx-label';
    labelEl.textContent = label;
    div.appendChild(labelEl);
    if (o.hint) {
      const hintEl = document.createElement('span');
      hintEl.className = 'ctx-hint';
      hintEl.textContent = o.hint;
      div.appendChild(hintEl);
    }
    let fired = false;
    // 关键：菜单项必须在 pointerdown 就执行动作。窗口是按命中矩形做鼠标穿透的，
    // 一旦菜单被收起 / 窗口切成穿透，mouseup 会落空，click 事件根本不会生成 ——
    // 这正是「菜单能展开、但每一项点了都没反应」的根因。
    const fire = (e) => {
      e.preventDefault();
      e.stopPropagation();
      if (div.classList.contains('disabled')) return; // 状态可变，动态判断
      if (fired) return;
      fired = true;
      menuFireAt = Date.now();
      hideContextMenu();
      // 必须同时接住同步异常和 Promise rejection：菜单动作大多是 async 的，
      // 只写 try/catch 的话 reject 会被静默丢掉，表现成「点了完全没反应」。
      try {
        const r = fn();
        if (r && typeof r.catch === 'function') {
          r.catch(err => showToast('操作失败：' + ((err && err.message) ? err.message : err)));
        }
      } catch (err) { showToast('操作失败：' + err); }
    };
    div.addEventListener('pointerdown', fire);
    div.addEventListener('click', fire);
    ctxMenu.appendChild(div);
    return div;
  }
  function menuSep() {
    const sep = document.createElement('div'); sep.className = 'ctx-sep'; ctxMenu.appendChild(sep);
  }
  function openMenuAt(x, y, owner = 'menu') {
    // 先显示到原点量真实尺寸，再按视口夹取，长菜单也不会被顶出屏幕
    ctxMenu.dataset.owner = owner;
    ctxMenu.setAttribute('role', 'menu');
    ctxMenu.querySelectorAll('.ctx-focus').forEach(i => i.classList.remove('ctx-focus'));
    ctxMenu.style.left = '0px';
    ctxMenu.style.top = '0px';
    ctxMenu.style.display = 'flex';
    const mw = ctxMenu.offsetWidth || 210;
    const mh = ctxMenu.offsetHeight || 300;
    const left = Math.max(6, Math.min(window.innerWidth - mw - 8, x));
    const top = Math.max(6, Math.min(window.innerHeight - mh - 8, y));
    ctxMenu.style.left = left + 'px';
    ctxMenu.style.top = top + 'px';
    syncHitRects();
    // 把菜单矩形同步给鼠标钩子：点在菜单内时钩子必须放行，
    // 否则它广播的 close-context-menu 会在 mouseup 之前把菜单藏掉。
    if (invoke) invoke('set_context_menu_open', { open: true, rect: [left, top, mw, mh] }).catch(() => {});
  }

  // 格子自己的一套菜单：「⋯」按钮与标题栏右键共用，保证两处入口一致
  function openBoxMenu(box, left, top) {
    if (!box) return;
    const isFileBox = !box.widgetType || box.widgetType === 'files';
    ctxMenu.innerHTML = '';
    menuAction('✏️ 重命名此格子', () => openBoxRenameModal(box), { hint: 'F2' });
    if (isFileBox) {
      const cycle = ['manual', 'name', 'ext', 'time'];
      const names = { manual: '手动排序', name: '按名称排序', ext: '按类型排序', time: '按修改时间排序' };
      const next = cycle[(cycle.indexOf(box.sortBy || 'manual') + 1) % cycle.length];
      menuAction(`⇅ 排序：${names[box.sortBy || 'manual']}（点击切换）`, () => {
        box.sortBy = next;
        saveState();
        showToast(`「${box.title}」已切换为${names[next]}`);
        renderDesktop(document.getElementById('search-input').value);
      });
    }
    menuAction(box.locked ? '🔓 解锁位置' : '🔒 锁定位置', () => {
      box.locked = !box.locked;
      saveState();
      renderDesktop(document.getElementById('search-input').value);
    });
    if (box.edgeDock) menuAction('📌 取消贴边（拉回桌面）', () => undockBox(box));
    menuAction('🎨 外观设置', () => openDiyModal(box));
    menuSep();
    menuAction('✕ 关闭此格子', () => {
      boxes = boxes.filter(b => b.id !== box.id);
      saveState();
      syncClipboardBackendState();
      renderDesktop(document.getElementById('search-input').value);
      showToast(`已关闭「${box.title}」，可在设置中随时重新开启`);
    }, true);
    openMenuAt(left, top);
  }

  async function createNewInBundle(kind, quiet = false) {
    if (!invoke) return;
    try {
      const created = await invoke('create_new_file_folder', { baseDir: '', kind });
      if (typeof recordCreate === 'function') recordCreate(created);
      if (!quiet) showToast(kind === 'file' ? '已在「新建文件」中创建文本文档' : '已在「新建文件」中创建文件夹');
      await init();
    } catch (e) { showToast('新建失败：' + e); }
  }

  async function createBlankItem(kind) {
    hideContextMenu();
    if (!invoke) return;
    // 开了自动收纳就建在「新建文件」里（避免刚建好又被搬走），否则建在桌面根目录
    let inBundle = true;
    try { inBundle = localStorage.getItem('deskaura_auto_organize') !== '0'; } catch (_) {}
    try {
      const p = await invoke('create_desktop_item', { kind, inBundle });
      const name = String(p).split(/[\\/]/).pop();
      if (typeof recordCreate === 'function') recordCreate(p);
      showToast('已新建：' + name + (inBundle ? '（在「新建文件」中）' : ''));
      await init();
    } catch (e) { showToast('新建失败：' + e); }
  }

  // 托盘 / 事件触发的「新建」
  listen('create-desktop-item', (ev) => { createBlankItem(ev.payload || 'text'); });
  // 桌面空白处与 Windows 原生图标的右键一律交还 Explorer（系统自带菜单）。
  // 钩子层不再吞右键，普通桌面模式下鼠标本就穿透；顶层呼出模式下由
  // window 的 contextmenu 事件调用后端把消息转给 Explorer 桌面视图。
  // 自定义菜单只保留给 DeskAura 盒子内的图标 / 标题栏元素。
  // 钩子层只在「菜单矩形之外」的左键按下时通知收菜单（空白桌面是穿透的，WebView 收不到点击）
  listen('close-context-menu', () => {
    // 刚在菜单项上按下过就不再响应广播，避免动作重复执行
    if (Date.now() - menuFireAt < 500) return;
    hideContextMenu();
  });

  // ================= 盒内文件动作（对齐主流文件管理器） =================
  const FILE_KINDS = {
    image:  ['png', 'jpg', 'jpeg', 'bmp', 'gif', 'webp', 'tif', 'tiff', 'ico', 'avif', 'svg', 'heic'],
    zip:    ['zip'],
    text:   ['txt', 'md', 'log', 'json', 'csv', 'ini', 'xml', 'yml', 'yaml', 'js', 'ts', 'jsx', 'tsx', 'py', 'html', 'htm', 'css', 'scss', 'bat', 'cmd', 'ps1', 'sh', 'toml', 'sql', 'conf', 'rs', 'java', 'c', 'cpp', 'h'],
    doc:    ['pdf', 'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'rtf', 'odt'],
    media:  ['mp4', 'mkv', 'avi', 'mov', 'wmv', 'flv', 'webm', 'mp3', 'wav', 'flac', 'm4a', 'aac', 'ogg'],
    exec:   ['exe', 'lnk', 'bat', 'cmd', 'msi', 'url', 'scr'],
  };
  // 一个文件可以属于多类：.bat / .cmd 既是脚本文本，也是可执行程序
  function kindOf(item) {
    if (item.is_dir) return ['dir'];
    const ext = String(item.ext || '').toLowerCase().replace(/^\./, '')
      || String(item.name || '').split('.').pop().toLowerCase();
    const kinds = [];
    for (const k of ['image', 'zip', 'text', 'doc', 'media', 'exec']) {
      if (FILE_KINDS[k].includes(ext)) kinds.push(k);
    }
    return kinds.length ? kinds : ['other'];
  }
  let fileClipboard = { paths: [], cut: false };

  async function runBackend(cmd, args, okMsg) {
    if (!invoke) { showToast('当前环境不支持该操作'); return null; }
    try {
      const r = await invoke(cmd, args);
      if (okMsg) showToast(typeof okMsg === 'function' ? okMsg(r) : okMsg);
      return r;
    } catch (e) {
      showToast('操作失败：' + (e && e.message ? e.message : e));
      return undefined;
    }
  }
  async function copyFiles(paths, cut) {
    const n = await runBackend('copy_files_to_clipboard', { paths, cut });
    if (n === undefined) return;
    fileClipboard = { paths: [...paths], cut };
    syncPasteMenuItem();
    showToast(cut ? `已剪切 ${n} 项 · 粘贴后原文件会移动` : `已复制 ${n} 项 · 可直接到资源管理器粘贴`);
  }
  async function pasteFiles(targetDir) {
    const n = await runBackend('paste_clipboard_files', { targetDir: targetDir || null });
    if (n === undefined) return;
    fileClipboard = { paths: [], cut: false };
    showToast(`已粘贴 ${n} 项到${targetDir ? '当前文件夹' : '桌面'}`);
    await init();
  }
  // 剪贴板状态异步到达时，只更新「粘贴」这一项，不重建整个菜单
  function syncPasteMenuItem() {
    const el = ctxMenu.querySelector('.ctx-item[data-act="paste"]');
    if (!el) return;
    const has = fileClipboard.paths.length > 0;
    el.classList.toggle('disabled', !has);
    const lbl = el.querySelector('.ctx-label');
    if (lbl) lbl.textContent = lbl.textContent.replace(/（移动）$/, '') + (fileClipboard.cut ? '（移动）' : '');
  }
  async function copyTextToClipboard(text, okMsg) {
    await runBackend('write_clipboard_text', { text }, okMsg);
  }
  async function refreshClipboardFiles() {
    if (!invoke) return;
    try {
      const r = await invoke('get_clipboard_files');
      // 读到空列表时保留前端缓存：可能是别的程序短暂占用了剪贴板，
      // 也可能是刚在 DeskAura 里复制完；误清缓存会让「粘贴」被置灰
      if (r && Array.isArray(r.paths) && (r.paths.length > 0 || fileClipboard.paths.length === 0)) {
        fileClipboard = { paths: r.paths, cut: !!r.cut };
        syncPasteMenuItem();
      }
    } catch (_) {} // 剪贴板被别的程序短暂占用时沿用上次缓存
  }
  function baseName(p) { return String(p || '').split(/[\\/]/).pop() || ''; }
  async function trashPaths(paths, okMsg) {
    if (!invoke) { showToast('后端未就绪，暂时无法移入回收站'); return; }
    if (!paths || !paths.length) { showToast('没有选中要移入回收站的项目'); return; }
    let n = 0, lastErr = '';
    for (const p of paths) {
      try { await invoke('trash_item', { path: p }); n++; }
      catch (e) { lastErr = (e && e.message) ? e.message : String(e); }
    }
    if (n > 0) {
      showToast(okMsg);
      clearSelection();
      await init();
      // 批量时部分成功必须说清楚，否则以为全删了
      if (n < paths.length) showToast(`只有 ${n}/${paths.length} 项进入回收站：` + lastErr);
    }
    // 带出后端真实原因：权限不足 / 被占用 / 路径已失效，处理方式完全不同
    else showToast('移入回收站失败：' + (lastErr || '未知错误'));
  }
  // 彻底删除：不进回收站，删前必须过一遍应用内确认框（默认焦点在「取消」）
  async function deletePathsPermanently(paths) {
    // 这两条以前是直接 return 的：什么都不做也什么都不说，用户看到的正是「点彻底删除没反应」
    if (!invoke) { showToast('后端未就绪，暂时无法删除'); return; }
    if (!paths || !paths.length) { showToast('没有选中要删除的项目'); return; }
    const label = paths.length === 1 ? `「${baseName(paths[0])}」` : `这 ${paths.length} 个项目`;
    const ok = await openConfirm({
      title: '❌ 彻底删除',
      body: `将永久删除${label}，不进回收站、无法恢复。确定继续吗？`,
      okLabel: '彻底删除',
    });
    if (!ok) return;
    let n = 0, lastErr = '';
    for (const p of paths) {
      try { await invoke('delete_item_permanent', { path: p }); n++; }
      catch (e) { lastErr = (e && e.message) ? e.message : String(e); }
    }
    if (n > 0) {
      showToast(`已彻底删除 ${n} 项`);
      clearSelection();
      await init();
      if (n < paths.length) showToast(`只有 ${n}/${paths.length} 项删除成功：` + lastErr);
    } else showToast('删除失败：' + (lastErr || '未知错误'));
  }
  function findItemByPath(p) {
    const all = [...desktopItems];
    Object.keys(portalCache).forEach(k => {
      const list = portalCache[k];
      if (Array.isArray(list)) all.push(...list);
    });
    return all.find(i => i && i.path === p) || { path: p, name: baseName(p) };
  }

  function showContextMenu(x, y, item, currentBox) {
    try {
      ctxMenu.innerHTML = '';
      const batchPaths = selectedPaths.has(item.path) && selectedPaths.size > 1
        ? Array.from(selectedPaths)
        : [item.path];
      const isBatch = batchPaths.length > 1;
      const kinds = kindOf(item);
      const is = (k) => kinds.includes(k);
      const name = item.name || baseName(item.path);
      const count = isBatch ? ` (${batchPaths.length} 项)` : '';
      // 传送门盒子有真实目录，普通分类盒子粘贴到桌面
      const targetDir = currentBox.portalPath ? getActivePortalDir(currentBox) : '';

      // ---- 打开 / 文件类型专属 ----
      if (isBatch) {
        menuAction(`🚀 批量打开${count}`, async () => {
          let failed = 0;
          for (const p of batchPaths) {
            try { await invoke('open_item', { path: p }); } catch (_) { failed++; }
          }
          if (failed) showToast(`${failed} 个项目无法打开（可能已被移动或没有关联程序）`);
        }, { hint: 'Enter' });
      } else {
        if (is('dir')) {
          menuAction('📂 打开文件夹', () => runBackend('open_item', { path: item.path }), { hint: 'Enter' });
        } else {
          menuAction(is('media') ? '▶️ 播放 / 打开' : '🚀 打开', () => runBackend('open_item', { path: item.path }), { hint: 'Enter' });
        }
        if (is('exec')) menuAction('🛡️ 以管理员身份运行', () => runBackend('open_as_admin', { path: item.path }));
        if (is('text')) menuAction('📝 用记事本打开', () => runBackend('open_with_notepad', { path: item.path }));
        if (is('image') || is('doc') || is('text')) menuAction('🖨️ 打印', () => runBackend('print_item', { path: item.path }));
        if (is('image')) menuAction('🖼️ 设为桌面壁纸', () => runBackend('set_desktop_wallpaper', { path: item.path }, '已设为桌面壁纸'));
        if (is('zip')) {
          menuAction(`📦 解压到「${name.replace(/\.zip$/i, '')}」`, async () => {
            const d = await runBackend('extract_archive', { path: item.path });
            if (d) { showToast('已解压到：' + baseName(d)); await init(); }
          });
        }
      }

      // ---- 定位 / 剪贴板 ----
      menuSep();
      menuAction('📍 定位所在文件夹', () => runBackend('reveal_in_explorer', { path: item.path }));
      menuAction(`📋 复制${count}`, () => copyFiles(batchPaths, false), { hint: 'Ctrl+C' });
      menuAction(`✂️ 剪切${count}`, () => copyFiles(batchPaths, true), { hint: 'Ctrl+X' });
      const pasteItem = menuAction(`📄 粘贴到${targetDir ? '当前文件夹' : '桌面'}${fileClipboard.cut ? '（移动）' : ''}`,
        () => pasteFiles(targetDir),
        { hint: 'Ctrl+V', disabled: fileClipboard.paths.length === 0 });
      pasteItem.dataset.act = 'paste';
      if (isBatch) {
        menuAction(`🔗 复制 ${batchPaths.length} 个路径`, () => copyTextToClipboard(batchPaths.join('\n'), '已复制全部路径'));
      } else {
        menuAction('🔗 复制文件路径', () => copyTextToClipboard(item.path, '已复制文件路径'));
        if (is('text')) menuAction('📃 复制文件内容', () => runBackend('copy_text_file_content', { path: item.path }, n => `已复制 ${n} 个字符`));
      }

      // ---- 组织 ----
      menuSep();
      if (!isBatch) menuAction('✏️ 重命名', () => openRenameModal(item), { hint: 'F2' });
      else menuAction(`🏷️ 批量重命名 (${batchPaths.length} 项)`, () => openBatchRenameModal(batchPaths.map(p => findItemByPath(p))));
      if (!currentBox.portalPath) {
        boxes.filter(b => (!b.widgetType || b.widgetType === 'files') && !b.portalPath && b.id !== currentBox.id).forEach(targetBox => {
          menuAction(`➡️ 移至「${targetBox.title}」${count}`, () => {
            const n = classifyPathsToBox(batchPaths, targetBox.id);
            saveState();
            renderDesktop(document.getElementById('search-input').value);
            if (n) showToast(`已将 ${n} 项移至「${targetBox.title}」`);
          });
        });
        boxes.filter(b => (!b.widgetType || b.widgetType === 'files') && b.portalPath).forEach(portalBox => {
          menuAction(`📦 移入传送门「${portalBox.title}」${count}`, async () => {
            const destDir = getActivePortalDir(portalBox);
            const r = await movePathsWithConflict(batchPaths, destDir);
            if (r.moved.length) {
              showToast(`已将 ${r.moved.length} 个项目移入「${portalBox.title}」`
                + (r.skipped.length ? `，${r.skipped.length} 项跳过` : ''));
              clearSelection();
              await init();
            } else {
              showToast('移动失败：' + (r.error || '没有项目被移动'));
            }
          });
        });
      }

      // ---- 属性 / 删除 ----
      menuSep();
      if (!isBatch) menuAction('ℹ️ 属性', () => runBackend('show_item_properties', { path: item.path }), { hint: 'Alt+Enter' });
      menuAction(`🗑️ 移入回收站${count}`,
        () => trashPaths(batchPaths, isBatch ? `已将 ${batchPaths.length} 项移入回收站` : `已将「${name}」移入回收站`),
        { danger: true, hint: 'Delete' });
      menuAction(`❌ 彻底删除${count}`, () => deletePathsPermanently(batchPaths),
        { danger: true, hint: 'Shift+Del' });

      openMenuAt(x, y);
    } catch (e) {
      showToast('菜单加载失败：' + e);
    }
  }

  function hideContextMenu() {
    if (ctxMenu.style.display === 'none') return;
    ctxMenu.style.display = 'none';
    delete ctxMenu.dataset.owner;
    if (invoke) invoke('set_context_menu_open', { open: false, rect: null }).catch(() => {});
    syncHitRects();
  }
  window.addEventListener('click', (e) => {
    hideContextMenu();
    if (!e.target.closest('.icon-card, #ctx-menu')) clearSelection();
  });
  // 捕获阶段先收菜单，避免某些控件吞掉 click 导致菜单残留
  window.addEventListener('pointerdown', (e) => {
    if (ctxMenu.style.display === 'flex' && !e.target.closest('#ctx-menu, #btn-pill-more')) hideContextMenu();
  }, true);
  window.addEventListener('blur', () => hideContextMenu());

  // ===== 菜单键盘导航 =====
  // 菜单项是 div，以前只能靠鼠标点；这里补方向键 / Home / End / Enter / 空格 / Esc。
  const menuItems = () => Array.from(ctxMenu.querySelectorAll('.ctx-item:not(.disabled)'));
  function focusMenuItem(el) {
    menuItems().forEach(i => i.classList.remove('ctx-focus'));
    if (!el) return;
    el.classList.add('ctx-focus');
    if (typeof el.focus === 'function') {
      try { el.focus({ preventScroll: true }); } catch (_) {}
    }
  }
  window.addEventListener('keydown', (e) => {
    if (ctxMenu.style.display !== 'flex') return;
    const items = menuItems();
    if (!items.length) return;
    const cur = items.findIndex(i => i.classList.contains('ctx-focus'));
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const next = e.key === 'ArrowDown'
        ? (cur + 1) % items.length
        : (cur <= 0 ? items.length - 1 : cur - 1);
      focusMenuItem(items[next]);
    } else if (e.key === 'Home') {
      e.preventDefault();
      focusMenuItem(items[0]);
    } else if (e.key === 'End') {
      e.preventDefault();
      focusMenuItem(items[items.length - 1]);
    } else if (e.key === 'Enter' || e.key === ' ') {
      const el = items[cur];
      if (el) { e.preventDefault(); el.click(); }
    } else if (e.key === 'Escape') {
      e.preventDefault();
      hideContextMenu();
    }
  });
