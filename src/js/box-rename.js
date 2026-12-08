// DeskAura 前端 格子重命名、配置导入
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

  declareModule('box-rename', ['state', 'layout', 'modals']);

  let renamingBoxId = null;

  function boxDiskDir(box) {
    return box && box.portalPath ? box.portalPath : '';
  }
  function baseNameOf(p) {
    return String(p || '').replace(/[\\/]+$/, '').split(/[\\/]/).pop() || '';
  }

  function openBoxRenameModal(box) {
    if (!box) return;
    renamingBoxId = box.id;
    const inp = document.getElementById('box-rename-input');
    const iconInp = document.getElementById('box-rename-icon');
    inp.value = box.title || '';
    iconInp.value = box.icon || '';
    const dir = boxDiskDir(box);
    const diskRow = document.getElementById('box-rename-disk-row');
    const diskChk = document.getElementById('box-rename-disk');
    const diskLabel = document.getElementById('box-rename-disk-label');
    const hint = document.getElementById('box-rename-hint');
    const stack = portalNavStack[box.id];
    const inSub = Array.isArray(stack) && stack.length > 1;
    diskChk.checked = false;
    if (dir) {
      diskRow.style.display = 'flex';
      diskLabel.textContent = `同时重命名磁盘文件夹「${baseNameOf(dir)}」`;
      hint.textContent = inSub
        ? '当前在子目录里，这里改的是格子根名称；确定后会回到根目录。'
        : '只改显示名不会动磁盘；勾选上面那项才会真正重命名磁盘文件夹。';
    } else {
      diskRow.style.display = 'none';
      hint.textContent = '只修改桌面上显示的名称，不会动到磁盘上的文件。';
    }
    showModalPanel('boxrename');
    setTimeout(() => { inp.focus(); inp.select(); }, 30);
  }

  function closeBoxRename() {
    renamingBoxId = null;
    closeModal();
  }

  function refreshPortalWatch() {
    if (!invoke) return;
    const dirs = boxes
      .filter(b => (!b.widgetType || b.widgetType === 'files') && b.portalPath)
      .map(b => getActivePortalDir(b));
    invoke('watch_directories', { extraDirs: dirs }).catch(() => {});
  }

  async function submitBoxRename() {
    const box = boxes.find(b => b.id === renamingBoxId);
    if (!box) { closeBoxRename(); return; }
    const inp = document.getElementById('box-rename-input');
    const iconInp = document.getElementById('box-rename-icon');
    const diskChk = document.getElementById('box-rename-disk');
    const btn = document.getElementById('btn-box-rename-confirm');
    const val = inp.value.replace(/\s+/g, ' ').trim();
    if (!val) { showToast('格子名称不能为空'); inp.focus(); return; }
    const icon = iconInp.value.trim();
    const oldDir = boxDiskDir(box);
    const syncDisk = !!(diskChk.checked && oldDir && invoke);
    const unchangedName = val === box.title;
    if (syncDisk && !unchangedName) btn.disabled = true;

    try {
      if (syncDisk) {
        const newDir = await invoke('rename_item', { srcPath: oldDir, newName: val });
        box.portalPath = newDir;
        portalNavStack[box.id] = [newDir];
        if (invoke) {
          try { portalCache[box.id] = await invoke('get_folder_items', { folderPath: newDir }); }
          catch (_) { portalCache[box.id] = []; }
        }
      }
    } catch (err) {
      btn.disabled = false;
      const msg = err && err.message ? err.message : String(err);
      showToast('重命名磁盘文件夹失败：' + msg);
      return;
    }
    btn.disabled = false;

    box.title = val;
    if (icon) box.icon = icon;

    // 改名后从子目录退回根目录：否则标题栏显示的还是子目录名，看起来像没改成功
    if (box.portalPath) {
      const stack = portalNavStack[box.id];
      if (Array.isArray(stack) && stack.length > 1) {
        portalNavStack[box.id] = [box.portalPath];
        if (invoke) {
          try { portalCache[box.id] = await invoke('get_folder_items', { folderPath: box.portalPath }); }
          catch (_) {}
        }
      }
    }

    // DIY 面板正开着这个格子时，把里面的名称 / 图标同步过去
    if (editingBoxId === box.id) {
      const dn = document.getElementById('diy-name');
      const di = document.getElementById('diy-icon');
      if (dn) dn.value = val;
      if (di && icon) di.value = icon;
      if (diyBackup) { diyBackup.title = val; if (icon) diyBackup.icon = icon; }
      renderPreviewCard();
    }

    renamingBoxId = null;
    saveState();
    closeModal();
    renderDesktop(document.getElementById('search-input').value);
    syncHitRects();
    refreshPortalWatch();
    showToast(syncDisk ? `已重命名为「${val}」，磁盘文件夹同步改名` : `已重命名为「${val}」`);
  }
  document.getElementById('btn-box-rename-cancel').addEventListener('click', closeBoxRename);
  document.getElementById('btn-box-rename-confirm').addEventListener('click', submitBoxRename);
  document.getElementById('box-rename-input').addEventListener('keydown', (e) => {
    if (e.key === 'Enter') { e.preventDefault(); submitBoxRename(); }
  });
  document.getElementById('box-rename-icon').addEventListener('keydown', (e) => {
    if (e.key === 'Enter') { e.preventDefault(); submitBoxRename(); }
  });

  document.getElementById('chk-autostart').addEventListener('change', async (e) => {
    if (!invoke) return;
    try {
      const ok = await invoke('set_autostart', { enable: e.target.checked });
      cachedAutostart = !!ok;
      localStorage.setItem('deskaura_autostart', cachedAutostart ? '1' : '0');
      showToast(ok ? '已开启开机自启动' : '已关闭开机自启动');
    } catch (err) {
      e.target.checked = !e.target.checked;
      showToast('设置自启动失败：' + err);
    }
  });
  document.getElementById('chk-hide-desk-icons').addEventListener('change', (e) => applyNativeDesktopIconsState(e.target.checked));
  document.getElementById('chk-auto-pill').addEventListener('change', (e) => { autoCollapsePill = e.target.checked; saveState(); applyPillAutoCollapseState(); });

  document.getElementById('btn-export-cfg').addEventListener('click', async () => {
    if (!invoke) return;
    try {
      const payload = { boxes, manualMap, hideNativeDeskIcons, autoCollapsePill, glassPreset, clipboardHistory, todoList, noteData };
      const savedPath = await invoke('export_config_json', { jsonStr: JSON.stringify(payload, null, 2) });
      showToast('已导出备份至：' + savedPath);
    } catch (e) { showToast('导出失败：' + e); }
  });

  async function applyImportedConfig(parsed) {
    if (Array.isArray(parsed.boxes)) boxes = parsed.boxes;
    if (parsed.manualMap) manualMap = parsed.manualMap;
    if (typeof parsed.hideNativeDeskIcons === 'boolean') applyNativeDesktopIconsState(parsed.hideNativeDeskIcons);
    if (typeof parsed.autoCollapsePill === 'boolean') { autoCollapsePill = parsed.autoCollapsePill; applyPillAutoCollapseState(); }
    if (parsed.glassPreset) applyGlassPreset(parsed.glassPreset);
    if (Array.isArray(parsed.clipboardHistory)) clipboardHistory = parsed.clipboardHistory;
    if (Array.isArray(parsed.todoList)) todoList = parsed.todoList;
    if (parsed.noteData) noteData = normalizeNoteData(parsed.noteData);
    portalNavStack = {};
    saveState();
    saveWidgetData();
    syncClipboardBackendState();
    closeModal();
    await init();
  }

  document.getElementById('btn-import-cfg').addEventListener('click', async () => {
    if (!invoke) return;
    const raw = await invoke('import_config_json');
    if (raw) {
      try {
        await applyImportedConfig(JSON.parse(raw));
        showToast('已成功导入并恢复桌面布局与数据');
      } catch (e) { showToast('配置文件格式无效'); }
    }
  });

  document.getElementById('btn-diy-delete').addEventListener('click', () => {
    if (!editingBoxId) return;
    boxes = boxes.filter(b => b.id !== editingBoxId);
    delete portalNavStack[editingBoxId];
    Object.keys(manualMap).forEach(k => { if (manualMap[k] === editingBoxId) delete manualMap[k]; });
    saveState();
    syncClipboardBackendState();
    closeModal();
    init();
  });

  document.getElementById('btn-diy-apply-all').addEventListener('click', () => {
    const opacity = parseInt(document.getElementById('diy-opacity').value) / 100;
    const radius = parseInt(document.getElementById('diy-radius').value);
    const hideLabels = document.getElementById('diy-hidelabels').checked;
    boxes.forEach(b => { b.color = selectedColor; b.opacity = opacity; b.radius = radius; b.iconSize = selectedIconSize; b.density = selectedDensity; b.gapX = selectedGapX; b.gapY = selectedGapY; b.hideLabels = hideLabels; });
    saveState(); closeModal(); renderDesktop(); showToast('已将外观（含图标间距）同步应用到全部盒子');
  });

  document.getElementById('btn-diy-save').addEventListener('click', async () => {
    const title = document.getElementById('diy-name').value.trim() || '自定义盒子';
    const icon = document.getElementById('diy-icon').value.trim() || '📦';
    const exts = document.getElementById('diy-exts').value.split(/[,，\s]+/).map(s => s.trim().toLowerCase()).filter(Boolean);
    const opacity = parseInt(document.getElementById('diy-opacity').value) / 100;
    const radius = parseInt(document.getElementById('diy-radius').value);
    const hideLabels = document.getElementById('diy-hidelabels').checked;
    const wantEdgeDock = document.getElementById('diy-edgedock').checked;
    if (editingBoxId) {
      const target = boxes.find(b => b.id === editingBoxId);
      if (target) {
        if (target.portalPath !== pickedPortalPath) delete portalNavStack[target.id];
        let nextDock = target.edgeDock || '';
        let nextX = target.x;
        if (wantEdgeDock && !nextDock) {
          const side = target.x > window.innerWidth / 2 ? 'right' : 'left';
          nextX = side === 'left' ? 0 : Math.max(0, window.innerWidth - (target.w || 340));
          // 长条盒子不自动收起，只贴靠边缘保持完整可见
          nextDock = isDockHidable(target.w) ? side : '';
          if (!nextDock) showToast('长条盒子不自动收起，已贴靠边缘');
        } else if (!wantEdgeDock && nextDock) {
          nextDock = '';
          nextX = nextX <= 6 ? 24 : Math.min(nextX, Math.max(24, window.innerWidth - (target.w || 340) - 24));
        }
        Object.assign(target, { title, icon, exts, color: selectedColor, opacity, radius, iconSize: selectedIconSize, density: selectedDensity, gapX: selectedGapX, gapY: selectedGapY, hideLabels, edgeDock: nextDock, x: nextX, portalPath: pickedPortalPath });
      }
    } else {
      const spot = wantEdgeDock
        ? { x: 0, y: 90 + (boxes.length % 4) * 36 }
        : findFreeSpotForBox(340, 300, 120 + (boxes.length % 4) * 36, 90 + (boxes.length % 4) * 36);
      boxes.push({ id: 'box_' + Date.now(), widgetType: 'files', title, icon, x: spot.x, y: spot.y, w: 340, h: 300, color: selectedColor, opacity, radius, iconSize: selectedIconSize, density: selectedDensity, gapX: selectedGapX, gapY: selectedGapY, hideLabels, locked: false, collapsed: false, edgeDock: wantEdgeDock ? 'left' : '', sortBy: 'manual', customOrder: [], exts, portalPath: pickedPortalPath });
      // 屏幕挤的时候 findFreeSpotForBox 只能给出「重叠最小」的位置，
      // 这里再统一解一次（必要时收缩尺寸），保证新建的格子不会压在别人身上
      if (!wantEdgeDock) {
        deoverlapAllBoxes();
        if (hasRealOverlap()) {
          showToast('屏幕已放不下更多格子：新格子已尽量错开，但仍与现有格子重叠，建议先缩小或贴边收起几个');
        }
      }
    }
    saveState(); gapBackup = null; diyBackup = null; closeModal(); await init();
  });
