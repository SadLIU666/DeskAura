// DeskAura 前端 盒内框选与图标拖拽
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

  declareModule('drag-select', ['state', 'layout', 'undo']);

  // ================= 盒内框选多选（Lasso） =================
  function startBoxLassoSelect(e, box, bodyEl) {
    if (e.button !== 0 || e.target.closest('.icon-card')) return;
    e.preventDefault();
    e.stopPropagation();

    const startX = e.clientX;
    const startY = e.clientY;
    const additive = e.ctrlKey || e.metaKey || e.shiftKey;
    const baseSelection = additive ? new Set(selectedPaths) : new Set();
    if (!additive) clearSelection();

    const lasso = document.getElementById('lasso-box');
    let active = false;
    if (invoke) invoke('set_interacting', { active: true });

    const cards = Array.from(bodyEl.querySelectorAll('.icon-card'));

    const onMove = (ev) => {
      const dx = ev.clientX - startX;
      const dy = ev.clientY - startY;
      if (!active) {
        if (Math.hypot(dx, dy) < 5) return;
        active = true;
        lasso.style.display = 'block';
      }
      const left = Math.min(startX, ev.clientX);
      const top = Math.min(startY, ev.clientY);
      const width = Math.abs(dx);
      const height = Math.abs(dy);
      lasso.style.left = left + 'px';
      lasso.style.top = top + 'px';
      lasso.style.width = width + 'px';
      lasso.style.height = height + 'px';

      const nextSel = new Set(baseSelection);
      for (const card of cards) {
        const r = card.getBoundingClientRect();
        const intersect = !(r.right < left || r.left > left + width || r.bottom < top || r.top > top + height);
        if (intersect) nextSel.add(card.dataset.path);
      }
      selectedPaths = nextSel;
      updateSelectionVisuals();
    };

    const onUp = () => {
      document.removeEventListener('mousemove', onMove);
      document.removeEventListener('mouseup', onUp);
      lasso.style.display = 'none';
      if (invoke) invoke('set_interacting', { active: false });
      syncHitRects();
    };

    document.addEventListener('mousemove', onMove);
    document.addEventListener('mouseup', onUp);
  }

  // ================= 纯指针单选/多选图标拖拽系统 =================
  function startPointerIconDrag(e, item, sourceBox, sourceCard, currentList) {
    if (e.ctrlKey || e.metaKey) {
      if (selectedPaths.has(item.path)) selectedPaths.delete(item.path);
      else selectedPaths.add(item.path);
      lastSelectedAnchor = { boxId: sourceBox.id, path: item.path };
      updateSelectionVisuals();
    } else if (e.shiftKey && lastSelectedAnchor.boxId === sourceBox.id && lastSelectedAnchor.path) {
      const idxA = currentList.findIndex(i => i.path === lastSelectedAnchor.path);
      const idxB = currentList.findIndex(i => i.path === item.path);
      if (idxA >= 0 && idxB >= 0) {
        const [lo, hi] = idxA < idxB ? [idxA, idxB] : [idxB, idxA];
        selectedPaths.clear();
        for (let k = lo; k <= hi; k++) selectedPaths.add(currentList[k].path);
        updateSelectionVisuals();
      }
    } else if (!selectedPaths.has(item.path)) {
      selectedPaths.clear();
      selectedPaths.add(item.path);
      lastSelectedAnchor = { boxId: sourceBox.id, path: item.path };
      updateSelectionVisuals();
    }

    const dragPaths = selectedPaths.has(item.path) ? Array.from(selectedPaths) : [item.path];
    const isBatch = dragPaths.length > 1;

    const startX = e.clientX;
    const startY = e.clientY;
    let active = false;
    let hoverCard = null;
    let hoverBoxEl = null;

    const ghost = document.getElementById('drag-ghost');
    const ghostIcon = document.getElementById('drag-ghost-icon');
    const ghostBadge = document.getElementById('drag-ghost-badge');

    const clearHighlights = () => {
      if (hoverCard) { hoverCard.classList.remove('insert-target', 'folder-drop-target'); hoverCard = null; }
      if (hoverBoxEl) { hoverBoxEl.classList.remove('drag-over'); hoverBoxEl = null; }
    };

    const onMove = (ev) => {
      const dx = ev.clientX - startX;
      const dy = ev.clientY - startY;
      if (!active) {
        if (Math.hypot(dx, dy) < 6) return;
        active = true;
        if (invoke) invoke('set_interacting', { active: true });
        document.querySelectorAll('.icon-card').forEach(c => {
          if (dragPaths.includes(c.dataset.path)) c.classList.add('dragging-source');
        });
        // 用 DOM 而不是 innerHTML：图标 data URL 与兜底字符都通过属性 / textContent 写入，
        // 避免内容里出现引号或尖括号时把幽灵图标模板拆坏
        ghostIcon.textContent = '';
        if (item.icon_data) {
          const img = document.createElement('img');
          img.style.cssText = 'width:40px;height:40px;object-fit:contain;';
          img.src = item.icon_data;
          ghostIcon.appendChild(img);
        } else {
          const span = document.createElement('span');
          span.style.fontSize = '28px';
          span.textContent = getFallbackGlyph(item);
          ghostIcon.appendChild(span);
        }
        ghostBadge.textContent = isBatch ? `已选 ${dragPaths.length} 个项目` : item.name;
        ghost.style.display = 'flex';
      }

      ghost.style.transform = `translate3d(${ev.clientX + 14}px, ${ev.clientY + 14}px, 0)`;
      clearHighlights();

      const under = document.elementFromPoint(ev.clientX, ev.clientY);
      if (!under) return;

      const targetCard = under.closest('.icon-card');
      const targetBoxEl = under.closest('.fence-box');

      if (targetCard && !dragPaths.includes(targetCard.dataset.path)) {
        const isDir = targetCard.dataset.isDir === '1';
        const targetBoxId = targetCard.dataset.boxId;
        if (isDir) {
          hoverCard = targetCard;
          hoverCard.classList.add('folder-drop-target');
          ghostBadge.textContent = isBatch
            ? `📂 批量移入「${targetCard.dataset.name}」(${dragPaths.length}项)`
            : `📂 移入「${targetCard.dataset.name}」`;
          return;
        } else if (targetBoxId === sourceBox.id) {
          hoverCard = targetCard;
          hoverCard.classList.add('insert-target');
          ghostBadge.textContent = isBatch ? `⇅ 批量调整顺序 (${dragPaths.length}项)` : `⇅ 调整顺序`;
          return;
        }
      }

      if (targetBoxEl && targetBoxEl.dataset.id !== sourceBox.id) {
        const tBox = boxes.find(b => b.id === targetBoxEl.dataset.id);
        if (tBox && (!tBox.widgetType || tBox.widgetType === 'files')) {
          hoverBoxEl = targetBoxEl;
          hoverBoxEl.classList.add('drag-over');
          const suffix = isBatch ? ` (${dragPaths.length}项)` : '';
          ghostBadge.textContent = tBox.portalPath
            ? `📦 移入磁盘「${tBox.title}」${suffix}`
            : `➡️ 归类到「${tBox.title}」${suffix}`;
          return;
        }
      }
      ghostBadge.textContent = isBatch ? `已选 ${dragPaths.length} 个项目` : item.name;
    };

    const onUp = async () => {
      document.removeEventListener('mousemove', onMove);
      document.removeEventListener('mouseup', onUp);
      if (!active) return;

      ghost.style.display = 'none';
      document.querySelectorAll('.icon-card.dragging-source').forEach(c => c.classList.remove('dragging-source'));

      const finalCard = hoverCard;
      const finalBoxEl = hoverBoxEl;
      clearHighlights();

      if (invoke) invoke('set_interacting', { active: false });

      if (finalCard) {
        const isDir = finalCard.dataset.isDir === '1';
        const targetPath = finalCard.dataset.path;
        const targetName = finalCard.dataset.name;
        const targetBoxId = finalCard.dataset.boxId;

        if (isDir && invoke) {
          const toMove = dragPaths.filter(p => p !== targetPath);
          const r = await movePathsWithConflict(toMove, targetPath);
          if (r.moved.length > 0) {
            showToast(`已将 ${r.moved.length} 个项目移入「${targetName}」`
              + (r.skipped.length ? `，${r.skipped.length} 项跳过` : ''));
            clearSelection();
            await init();
          } else {
            showToast('移入文件夹失败：' + (r.error || '没有项目被移动'));
          }
          return;
        }

        if (targetBoxId === sourceBox.id) {
          const dragSet = new Set(dragPaths);
          const remaining = currentList.map(i => i.path).filter(p => !dragSet.has(p));
          const orderedDragged = currentList.map(i => i.path).filter(p => dragSet.has(p));
          const idx = remaining.indexOf(targetPath);
          remaining.splice(idx >= 0 ? idx : remaining.length, 0, ...orderedDragged);
          sourceBox.sortBy = 'manual';
          sourceBox.customOrder = remaining;
          saveState();
          renderDesktop(document.getElementById('search-input').value);
          return;
        }
      }

      if (finalBoxEl) {
        const targetBox = boxes.find(b => b.id === finalBoxEl.dataset.id);
        if (targetBox) {
          if (targetBox.portalPath) {
            if (invoke) {
              const destDir = getActivePortalDir(targetBox);
              const r = await movePathsWithConflict(dragPaths, destDir);
              if (r.moved.length > 0) {
                showToast(`已将 ${r.moved.length} 个项目移入「${targetBox.title}」`
                  + (r.skipped.length ? `，${r.skipped.length} 项跳过` : ''));
                clearSelection();
                await init();
              } else {
                showToast('移入传送门失败：' + (r.error || '没有项目被移动'));
              }
            }
          } else {
            const n = classifyPathsToBox(dragPaths, targetBox.id);
            saveState();
            if (n > 0) showToast(isBatch ? `已将 ${dragPaths.length} 个项目移至「${targetBox.title}」` : `已移至「${targetBox.title}」`);
            renderDesktop(document.getElementById('search-input').value);
          }
          return;
        }
      }

      syncHitRects();
    };

    document.addEventListener('mousemove', onMove);
    document.addEventListener('mouseup', onUp);
  }
