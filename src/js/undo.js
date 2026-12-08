// DeskAura 前端 撤销栈与文件移动冲突处理
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

  declareModule('undo', ['state', 'layout', 'render', 'modals']);

  // 撤销栈只保留会改动磁盘或归类的操作：归类、移动、重命名、新建。
  // 元素结构：
  //   { type: 'classify', changes: [{ path, from }] }
  //   { type: 'move', pairs: [{ from, to }] }
  //   { type: 'rename', from, to }
  //   { type: 'create', path }
  const undoStack = [];
  const UNDO_LIMIT = 50;

  function pushUndo(entry) {
    if (!entry) return;
    undoStack.push(entry);
    if (undoStack.length > UNDO_LIMIT) undoStack.shift();
  }

  function undoBaseName(p) {
    return String(p || '').replace(/[\\/]+$/, '').split(/[\\/]/).pop() || '';
  }
  function undoParentDir(p) {
    const s = String(p || '');
    const i = Math.max(s.lastIndexOf('\\'), s.lastIndexOf('/'));
    return i > 0 ? s.slice(0, i) : '';
  }

  function recordRename(from, to) {
    if (!from || !to || from === to) return;
    pushUndo({ type: 'rename', from, to });
  }

  function recordCreate(path) {
    if (path) pushUndo({ type: 'create', path });
  }

  // 归类到分类盒子：只改 manualMap，不动磁盘。
  // 返回真正发生变化的条目数，调用方据此决定是否保存 / 提示。
  function classifyPathsToBox(paths, boxId) {
    const changes = [];
    (paths || []).forEach(p => {
      const from = manualMap[p] || '';
      if (from === boxId) return;
      manualMap[p] = boxId;
      changes.push({ path: p, from });
    });
    if (changes.length) pushUndo({ type: 'classify', changes });
    return changes.length;
  }

  let lastMoveError = '';

  // 统一入口：把文件移动到真实目录，遇到同名冲突时弹「重命名 / 跳过 / 覆盖 / 全部覆盖」。
  // 返回 { moved: [{from,to}], skipped: [path], error: string }。
  async function movePathsWithConflict(paths, destDir, opts = {}) {
    const moved = [];
    const skipped = [];
    lastMoveError = '';
    if (!invoke) return { moved, skipped, error: '当前环境不支持文件操作' };
    if (!destDir) return { moved, skipped, error: '目标目录无效' };
    let policy = opts.policy || '';
    for (const p of (paths || [])) {
      let effective = policy;
      if (!effective) {
        let conflict = null;
        try {
          conflict = await invoke('find_move_conflict', { srcPath: p, targetDir: destDir });
        } catch (_) { /* 旧后端没有这个命令时按无冲突处理，移动失败会再报 */ }
        if (conflict) {
          const choice = await openConflictDialog(undoBaseName(p));
          if (choice === 'overwrite-all') { policy = 'overwrite'; effective = 'overwrite'; }
          else if (choice === 'overwrite') { effective = 'overwrite'; }
          else if (choice === 'rename') { effective = 'rename'; }
          else { skipped.push(p); continue; }
        }
      }
      try {
        const dest = await invoke('move_item_to_folder', {
          srcPath: p,
          targetDir: destDir,
          policy: effective || 'error'
        });
        if (dest) moved.push({ from: p, to: dest });
        else skipped.push(p);
      } catch (e) {
        lastMoveError = (e && e.message) ? e.message : String(e);
        skipped.push(p);
      }
    }
    if (moved.length) pushUndo({ type: 'move', pairs: moved });
    return { moved, skipped, error: lastMoveError };
  }

  // Ctrl+Z：撤销最近一次可逆操作。失败时保留该条目，方便用户修正后重试。
  async function undoLast() {
    if (!invoke) return;
    const entry = undoStack.pop();
    if (!entry) { showToast('没有可撤销的操作'); return; }
    try {
      if (entry.type === 'classify') {
        entry.changes.forEach(c => {
          if (c.from) manualMap[c.path] = c.from;
          else delete manualMap[c.path];
        });
        saveState();
        renderDesktop(document.getElementById('search-input').value);
        showToast('已撤销归类');
      } else if (entry.type === 'move') {
        let n = 0;
        for (const pair of entry.pairs) {
          const backDir = undoParentDir(pair.from);
          if (!backDir) continue;
          try {
            await invoke('move_item_to_folder', { srcPath: pair.to, targetDir: backDir, policy: 'rename' });
            n++;
          } catch (_) {}
        }
        await init();
        if (n) showToast(`已撤销 ${n} 项移动`);
        else showToast('撤销移动失败：原位置可能已不可用');
      } else if (entry.type === 'rename') {
        const restored = await invoke('rename_item', { srcPath: entry.to, newName: undoBaseName(entry.from) });
        if (manualMap[entry.to] !== undefined) {
          manualMap[restored] = manualMap[entry.to];
          delete manualMap[entry.to];
          saveState();
        }
        await init();
        showToast('已撤销重命名');
      } else if (entry.type === 'create') {
        await invoke('trash_item', { path: entry.path });
        await init();
        showToast('已撤销新建（文件已移入回收站）');
      }
    } catch (e) {
      undoStack.push(entry);
      showToast('撤销失败：' + ((e && e.message) ? e.message : e));
    }
  }
