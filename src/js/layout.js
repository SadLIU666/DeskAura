// DeskAura 前端 盒子防重叠、贴边收起、鼠标穿透命中区、分类与排序规则
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

  // =========================================================================
  // 盒体边界防重叠物理引擎 (Non-Overlapping Collision & Boundary Separation)
  // 任何移动、缩放、新建盒子/功能格子都严格保持至少 BOX_MARGIN 像素边界感
  // =========================================================================
  declareModule('layout', ['state']);

  const BOX_MARGIN = 14;
  // 贴边收起后留在屏幕上的抓取条宽度（与 CSS 的 --dock-tab 保持一致）
  const DOCK_TAB = 34;
  // 贴边收起的触发距离：光标必须真正推到屏幕边缘才算「有意贴边」，
  // 否则只是被拖拽限位夹到右边，不应该自动收起（长条盒子尤其明显）
  const DOCK_TRIGGER = 10;
  let boxCollisionEnabled = localStorage.getItem('deskaura_box_collision') !== '0';
  // 排列 / 布局预设是否保留盒子原尺寸：默认只挪位置、不改宽高。
  // 用户反馈「自动排列会改变我原来的窗口大小布局」，所以默认开启；
  // 关掉后回到旧的「按预设统一尺寸」行为。
  let layoutKeepSize = localStorage.getItem('deskaura_layout_keep_size') !== '0';

  function setLayoutKeepSize(v) {
    layoutKeepSize = !!v;
    localStorage.setItem('deskaura_layout_keep_size', layoutKeepSize ? '1' : '0');
  }

  // 网格吸附：松手时把位置 / 尺寸对齐到 8px 网格，手摆也能整齐。
  // 默认关闭——有人喜欢像素级微调，吸附反而碍事。
  const GRID_STEP = 8;
  let gridSnapEnabled = localStorage.getItem('deskaura_grid_snap') === '1';

  function setGridSnapEnabled(v) {
    gridSnapEnabled = !!v;
    localStorage.setItem('deskaura_grid_snap', gridSnapEnabled ? '1' : '0');
  }

  function snapToGrid(v) {
    return gridSnapEnabled ? Math.round(v / GRID_STEP) * GRID_STEP : Math.round(v);
  }

  // 只有「不太宽」的盒子才自动收起：长条盒子收起来只剩一条窄缝，
  // 视觉上等于消失，直接贴靠边缘保持可见更合理
  function isDockHidable(boxOrW) {
    const w = typeof boxOrW === 'number' ? boxOrW : (boxOrW.w || 340);
    return w <= Math.max(380, window.innerWidth * 0.42);
  }

  // 取消贴边：把盒子拉回桌面内并重绘（菜单 / 整理 / 诊断都用它）
  function undockBox(box, opts = {}) {
    if (!box || !box.edgeDock) return false;
    const vw = window.innerWidth, vh = window.innerHeight;
    const w = box.w || 340, h = box.collapsed ? 42 : (box.h || 300);
    box.edgeDock = '';
    box.x = Math.round(Math.max(24, Math.min(box.x, Math.max(24, vw - w - 24))));
    box.y = Math.round(Math.max(64, Math.min(box.y, Math.max(64, vh - Math.min(h, vh - 80)))));
    saveState();
    if (!opts.silent) {
      renderDesktop(document.getElementById('search-input').value);
      showToast(`「${box.title}」已取消贴边，可正常拖动`);
    }
    return true;
  }

  function getBoxBounds(b, ox, oy, ow, oh) {
    const hdrH = document.body.classList.contains('ui-compact') ? 36 : (document.body.classList.contains('ui-cozy') ? 46 : 42);
    const x = ox !== undefined ? ox : b.x;
    const y = oy !== undefined ? oy : b.y;
    const w = ow !== undefined ? ow : (b.w || 340);
    const h = oh !== undefined ? oh : (b.collapsed ? hdrH : (b.h || 300));
    return { x, y, w, h };
  }

  function rectsOverlap(a, b, margin = BOX_MARGIN) {
    return !(
      a.x + a.w + margin <= b.x ||
      a.x >= b.x + b.w + margin ||
      a.y + a.h + margin <= b.y ||
      a.y >= b.y + b.h + margin
    );
  }

  function getActiveOtherBoxes(ignoreId) {
    return boxes.filter(o => o.id !== ignoreId && !o.edgeDock);
  }

  function clampCoordsToScreen(x, y, w, h) {
    const maxX = Math.max(0, window.innerWidth - w);
    const maxY = Math.max(0, window.innerHeight - Math.min(h, 42));
    return {
      x: Math.round(Math.max(0, Math.min(maxX, x))),
      y: Math.round(Math.max(0, Math.min(maxY, y)))
    };
  }

  function hasAnyOverlap(cand, ignoreId, margin = BOX_MARGIN) {
    const others = getActiveOtherBoxes(ignoreId);
    for (const o of others) {
      if (rectsOverlap(cand, getBoxBounds(o), margin)) return true;
    }
    return false;
  }

  // 拖动吸附：在 SNAP_DIST 内取最近的一条边（左对左、右对右、边对边留出间隙）。
  // 另外单独吃中线，避免「中心对上别人的左缘」把真正的齐边抢走。
  const SNAP_DIST = 16;
  function pickSnap(origin, size, edges, centers) {
    let best = null;
    let bestD = SNAP_DIST;
    const take = (dist, pos, guide) => {
      if (dist < bestD - 0.01) {
        bestD = dist;
        best = { pos: Math.round(pos), guide: Math.round(guide) };
      }
    };
    for (const edge of edges) {
      take(Math.abs(origin - edge), edge, edge);
      take(Math.abs(origin + size - edge), edge - size, edge);
    }
    if (centers) {
      const mid = origin + size / 2;
      for (const c of centers) take(Math.abs(mid - c), c - size / 2, c);
    }
    return best;
  }

  // 拖动时实时防重叠：计算最小推出向量 + 沿相邻盒子边界顺滑贴边滑动。
  // lock.x / lock.y：这一轴已经吸到邻居边上，只允许沿另一轴让开，否则齐边会被推丢。
  function resolveBoxCollision(dragId, candX, candY, w, h, fallbackX, fallbackY, lock) {
    const collidedIds = new Set();
    const lockX = !!(lock && lock.x);
    const lockY = !!(lock && lock.y);
    if (!boxCollisionEnabled) {
      const c = clampCoordsToScreen(candX, candY, w, h);
      return {
        x: lockX ? Math.round(candX) : c.x,
        y: lockY ? Math.round(candY) : c.y,
        collidedIds
      };
    }

    const others = getActiveOtherBoxes(dragId).map(o => ({ id: o.id, rect: getBoxBounds(o) }));
    let pos = clampCoordsToScreen(candX, candY, w, h);
    if (lockX) pos.x = Math.round(candX);
    if (lockY) pos.y = Math.round(candY);

    // 检测初步碰撞并尝试最小轴向推出（最多 6 轮迭代处理多盒角落）
    for (let iter = 0; iter < 6; iter++) {
      let moved = false;
      for (const { id, rect: o } of others) {
        const cur = { x: pos.x, y: pos.y, w, h };
        if (!rectsOverlap(cur, o, BOX_MARGIN)) continue;
        collidedIds.add(id);

        const pushLeft  = (o.x - BOX_MARGIN - w) - pos.x;   // 负值：往左推
        const pushRight = (o.x + o.w + BOX_MARGIN) - pos.x; // 正值：往右推
        const pushUp    = (o.y - BOX_MARGIN - h) - pos.y;   // 负值：往上推
        const pushDown  = (o.y + o.h + BOX_MARGIN) - pos.y; // 正值：往下推

        const candidates = [
          { dx: pushLeft, dy: 0 },
          { dx: pushRight, dy: 0 },
          { dx: 0, dy: pushUp },
          { dx: 0, dy: pushDown }
        ].filter(c => {
          if (lockX && c.dx) return false;
          if (lockY && c.dy) return false;
          const nx = pos.x + c.dx;
          const ny = pos.y + c.dy;
          return nx >= 0 && nx + w <= window.innerWidth && ny >= 0 && ny + Math.min(h, 42) <= window.innerHeight;
        }).sort((a, b) => (Math.abs(a.dx) + Math.abs(a.dy)) - (Math.abs(b.dx) + Math.abs(b.dy)));

        if (candidates.length > 0) {
          pos = clampCoordsToScreen(pos.x + candidates[0].dx, pos.y + candidates[0].dy, w, h);
          if (lockX) pos.x = Math.round(candX);
          if (lockY) pos.y = Math.round(candY);
          moved = true;
        }
      }
      if (!moved) break;
    }

    // 若仍存在重叠（例如卡在两个盒子狭缝中），尝试仅沿单轴顺滑滑动，彻底禁止穿透重合。
    // 已经吸到对齐线上的轴不参与滑动，避免松手时又被挤歪。
    if (hasAnyOverlap({ x: pos.x, y: pos.y, w, h }, dragId, BOX_MARGIN)) {
      if (!lockX) {
        const slideX = clampCoordsToScreen(candX, fallbackY, w, h);
        if (!hasAnyOverlap({ x: slideX.x, y: slideX.y, w, h }, dragId, BOX_MARGIN)) {
          return { x: slideX.x, y: lockY ? pos.y : slideX.y, collidedIds };
        }
      }
      if (!lockY) {
        const slideY = clampCoordsToScreen(fallbackX, candY, w, h);
        if (!hasAnyOverlap({ x: slideY.x, y: slideY.y, w, h }, dragId, BOX_MARGIN)) {
          return { x: lockX ? pos.x : slideY.x, y: slideY.y, collidedIds };
        }
      }
      if (lockX || lockY) return { x: pos.x, y: pos.y, collidedIds };
      return { x: fallbackX, y: fallbackY, collidedIds };
    }

    return { x: pos.x, y: pos.y, collidedIds };
  }

  // 缩放尺寸时限制最大宽高，防止拉大盒子覆盖相邻盒子。
  // 关键约束：CSS resize 以左上角为锚点，尺寸只会往「右 / 下」增长，
  // 所以只需处理右侧与下方的邻居；但右下斜角邻居会让宽高互相影响，
  // 因此要迭代收敛，最后再做一次重叠兜底（旧版 else-if 只限一个轴 → 必然漏判）。
  function clampBoxSizeAgainstNeighbors(box, candW, candH) {
    const MIN_W = 180, MIN_H = 120;
    // 无论开没开防重叠，尺寸都不允许超过视口，否则贴边后会整块跑出屏幕
    const maxW = Math.max(MIN_W, window.innerWidth - 32);
    const maxH = Math.max(MIN_H, window.innerHeight - 32);
    // 也不能宽到把右下角的缩放柄推出屏幕（推出去就再也拉不回来了）
    const availW = Math.max(MIN_W, window.innerWidth - Math.max(0, Math.round(box.x)) - 8);
    const viewportW = Math.max(MIN_W, Math.min(candW, maxW, availW));
    const viewportH = Math.max(MIN_H, Math.min(candH, maxH));
    if (!boxCollisionEnabled || box.edgeDock) {
      return { w: Math.round(viewportW), h: Math.round(viewportH) };
    }
    // 以「上一次的合法尺寸」为基准：缩小永远安全，只有超过基准的增量才可能压到别人
    const baseW = Math.max(MIN_W, Math.round(box.w || 340));
    const baseH = Math.max(MIN_H, Math.round(box.h || 300));
    let w = viewportW, h = viewportH;
    const others = getActiveOtherBoxes(box.id).map(o => getBoxBounds(o));

    for (let pass = 0; pass < 4; pass++) {
      let changed = false;
      for (const o of others) {
        // 纵向与候选矩形相交 → 右侧的邻居会把右缘钉住
        const verticalTouch = o.y < box.y + h + BOX_MARGIN && o.y + o.h + BOX_MARGIN > box.y;
        if (verticalTouch && o.x >= box.x + baseW - 1) {
          const limit = Math.floor(o.x - BOX_MARGIN - box.x);
          if (limit < w) {
            w = limit >= MIN_W ? limit : Math.max(MIN_W, Math.min(w, baseW));
            changed = true;
          }
        }
        // 横向与候选矩形相交 → 下方的邻居会把下缘钉住
        const horizontalTouch = o.x < box.x + w + BOX_MARGIN && o.x + o.w + BOX_MARGIN > box.x;
        if (horizontalTouch && o.y >= box.y + baseH - 1) {
          const limit = Math.floor(o.y - BOX_MARGIN - box.y);
          if (limit < h) {
            h = limit >= MIN_H ? limit : Math.max(MIN_H, Math.min(h, baseH));
            changed = true;
          }
        }
      }
      if (!changed) break;
    }

    // 兜底：任何残余重叠都不允许落盘。
    // 旧版这里退回「上一次的尺寸」，但状态本身可能就是重合的（老版本存下的布局），
    // 于是变成「只挡变更糟、不纠正已有重合」——实测把已重合的盒子拉大时仍然重合。
    // 现在直接按邻居边界收缩到真正不压住任何人。
    if (hasAnyOverlap({ x: box.x, y: box.y, w, h }, box.id, BOX_MARGIN)) {
      const fit = maxSizeWithoutOverlap(box.x, box.y, w, h, box.id);
      w = Math.min(w, fit.w);
      h = Math.min(h, fit.h);
    }
    return { w: Math.round(w), h: Math.round(h) };
  }

  // —— 统一的尺寸提交入口 ——
  // 盒子的形状有三条写入路径：原生 resize 松手(endResize)、元素自身 mouseup、
  // ResizeObserver 中间帧。以前只有第一条做限幅，后两条直接写原始尺寸，
  // 于是「改完形状就压到隔壁格子」，且下一次限幅还会拿被污染的 box.w 当基准。
  // 现在全部改走这里：先限幅、再落样式、再（防抖）落盘。
  let boxSizeSaveTimer = null;
  function scheduleBoxSizeSave() {
    clearTimeout(boxSizeSaveTimer);
    boxSizeSaveTimer = setTimeout(() => { boxSizeSaveTimer = null; saveState(); }, 180);
  }
  function flushBoxSizeSave() {
    if (!boxSizeSaveTimer) return;
    clearTimeout(boxSizeSaveTimer);
    boxSizeSaveTimer = null;
    saveState();
  }

  function commitBoxSize(box, el, rawW, rawH) {
    if (!box || !el || !el.isConnected || box.collapsed) return { w: box.w, h: box.h, clamped: false };
    if (!(rawW > 80) || !(rawH > 60)) return { w: box.w, h: box.h, clamped: false };
    // 开了网格吸附就先把目标尺寸对齐，再交给限幅（限幅只会收缩，不会放大）
    const wantW = snapToGrid(rawW), wantH = snapToGrid(rawH);
    const target = clampBoxSizeAgainstNeighbors(box, wantW, wantH);
    const changed = Math.abs((box.w || 0) - target.w) > 1 || Math.abs((box.h || 0) - target.h) > 1;
    box.w = target.w;
    box.h = target.h;
    if (Math.round(el.offsetWidth) !== target.w) el.style.width = target.w + 'px';
    if (Math.round(el.offsetHeight) !== target.h) el.style.height = target.h + 'px';
    if (typeof el.__applyColumns === 'function') el.__applyColumns();
    if (changed) scheduleBoxSizeSave();
    syncHitRects();
    return { w: target.w, h: target.h, clamped: target.w < rawW - 1 || target.h < rawH - 1 };
  }

  // 候选位置与所有邻居的重叠面积（0 = 完全空位）
  function overlapAreaAt(x, y, w, h, ignoreId) {
    let area = 0;
    for (const o of getActiveOtherBoxes(ignoreId)) {
      const r = getBoxBounds(o);
      const ox = Math.min(x + w, r.x + r.w) - Math.max(x, r.x);
      const oy = Math.min(y + h, r.y + r.h) - Math.max(y, r.y);
      if (ox > 0 && oy > 0) area += ox * oy;
    }
    return area;
  }

  // 在 (x,y) 放 w×h 时不被任何邻居压住的最大尺寸（只收缩，绝不放大）
  function maxSizeWithoutOverlap(x, y, w, h, ignoreId, minW = 180, minH = 120) {
    let outW = w, outH = h;
    for (const o of getActiveOtherBoxes(ignoreId)) {
      const r = getBoxBounds(o);
      if (r.y < y + outH + BOX_MARGIN && r.y + r.h + BOX_MARGIN > y && r.x >= x) {
        outW = Math.min(outW, r.x - BOX_MARGIN - x);
      }
      if (r.x < x + outW + BOX_MARGIN && r.x + r.w + BOX_MARGIN > x && r.y >= y) {
        outH = Math.min(outH, r.y - BOX_MARGIN - y);
      }
    }
    return { w: Math.round(Math.max(minW, outW)), h: Math.round(Math.max(minH, outH)) };
  }

  // 候选落位坐标：直接把每个邻居的四条边界（加上安全间距）当候选，
  // 比固定 28px 网格可靠 —— 网格会漏掉「刚好能塞进邻居旁边」的缝隙
  function freeSpotCandidates(w, h, ignoreId) {
    const xs = new Set([24]);
    const ys = new Set([64]);
    for (const o of getActiveOtherBoxes(ignoreId)) {
      const r = getBoxBounds(o);
      xs.add(r.x + r.w + BOX_MARGIN);
      xs.add(r.x - w - BOX_MARGIN);
      ys.add(r.y + r.h + BOX_MARGIN);
      ys.add(r.y - h - BOX_MARGIN);
    }
    const maxX = window.innerWidth - w - 16;
    const maxY = window.innerHeight - h - 16;
    const out = [];
    for (const y of ys) {
      if (y < 64 || y > maxY) continue;
      for (const x of xs) {
        if (x < 24 || x > maxX) continue;
        out.push({ x: Math.round(x), y: Math.round(y) });
      }
    }
    return out;
  }

  // 给 w×h 找一个位置：先要「含间距也不重合」，退一步只要「真实不相交」
  function placeRectFree(w, h, prefX, prefY, ignoreId) {
    const start = clampCoordsToScreen(prefX, prefY, w, h);
    if (!hasAnyOverlap({ x: start.x, y: start.y, w, h }, ignoreId, BOX_MARGIN)) return start;
    const strict = freeSpotCandidates(w, h, ignoreId)
      .filter(p => !hasAnyOverlap({ x: p.x, y: p.y, w, h }, ignoreId, BOX_MARGIN));
    if (strict.length) {
      strict.sort((a, b) => (Math.abs(a.x - start.x) + Math.abs(a.y - start.y)) - (Math.abs(b.x - start.x) + Math.abs(b.y - start.y)));
      return strict[0];
    }
    const loose = freeSpotCandidates(w, h, ignoreId)
      .filter(p => !hasAnyOverlap({ x: p.x, y: p.y, w, h }, ignoreId, 0));
    if (loose.length) {
      loose.sort((a, b) => (Math.abs(a.x - start.x) + Math.abs(a.y - start.y)) - (Math.abs(b.x - start.x) + Math.abs(b.y - start.y)));
      return loose[0];
    }
    return null;
  }

  // 为新建盒子或新开启的功能格子寻找不与任何现有盒子重合的空位。
  // 关键：找不到完全空位时返回「重叠面积最小」的位置，绝不返回原位 ——
  // 旧版返回原位等于「放弃防重叠」，屏幕一挤就出现「新建格子直接压在已有格子上」
  // 和「自愈没反应」（实测：756×488 视口下两个 340×300 的格子无处可放）。
  function findFreeSpotForBox(w, h, prefX = 40, prefY = 64, ignoreId = null) {
    const start = clampCoordsToScreen(prefX, prefY, w, h);
    if (!boxCollisionEnabled) return start;
    const spot = placeRectFree(w, h, prefX, prefY, ignoreId);
    if (spot) return spot;

    const step = 28;
    const maxX = Math.max(24, window.innerWidth - w - 16);
    const maxY = Math.max(64, window.innerHeight - h - 16);
    let best = { x: start.x, y: start.y };
    let bestArea = overlapAreaAt(start.x, start.y, w, h, ignoreId);
    for (let y = 64; y <= maxY; y += step) {
      for (let x = 24; x <= maxX; x += step) {
        if (!hasAnyOverlap({ x, y, w, h }, ignoreId, BOX_MARGIN)) return { x, y };
        const a = overlapAreaAt(x, y, w, h, ignoreId);
        if (a < bestArea) { bestArea = a; best = { x, y }; }
      }
    }
    return best;
  }

  // 位置 + 尺寸联合求解：实在放不下就等比收缩，直到能在邻居旁边找到位置。
  // 覆盖「大盒子整个罩住小盒子」这种单靠移动或单靠收缩都无解的情况。
  function placeBoxFree(b, ignoreId) {
    const rect = getBoxBounds(b);
    const minW = 180, minH = b.collapsed ? 42 : 120;
    for (let i = 0; i <= 6; i++) {
      const k = 1 - i * 0.15;
      const w = Math.round(rect.w * k), h = Math.round(rect.h * k);
      if (i > 0 && (w < minW || h < minH)) break;
      const spot = placeRectFree(w, h, b.x, b.y, ignoreId);
      if (spot) {
        b.x = spot.x; b.y = spot.y;
        if (w !== rect.w || h !== rect.h) { b.w = w; b.h = h; if (b.collapsed) b.collapsed = false; }
        return true;
      }
    }
    return false;
  }

  // 启动或分辨率变化时自动解开任何已重合的盒子。
  // 两个要点：
  // 1) 只挪「后出现」的盒子（placed 里是已经安置好的），先建的盒子位置不动，
  //    否则用户一重启就会看到自己摆了很久的格子被随机搬走；
  // 2) 用「位置 + 尺寸联合求解」，屏幕挤的时候只挪位置会失败，
  //    只缩尺寸又解决不了「邻居在左上方」这种收缩无解的情况。
  function deoverlapAllBoxes() {
    if (!boxCollisionEnabled) return false;
    let changed = false;
    for (let round = 0; round < 3; round++) {
      let roundChanged = false;
      const placed = [];
      for (const b of boxes) {
        if (b.edgeDock) continue;
        const rect = getBoxBounds(b);
        const conflict = placed.some(p => rectsOverlap(rect, p, BOX_MARGIN));
        if (conflict && placeBoxFree(b, b.id)) roundChanged = true;
        placed.push(getBoxBounds(b));
      }
      changed = changed || roundChanged;
      if (!roundChanged) break;
    }
    return changed;
  }

  // 当前是否还有盒子被真实压住（不含安全间距）——用于「屏幕确实放不下」时如实提示
  function hasRealOverlap() {
    for (let i = 0; i < boxes.length; i++) {
      if (boxes[i].edgeDock) continue;
      for (let j = i + 1; j < boxes.length; j++) {
        if (boxes[j].edgeDock) continue;
        if (rectsOverlap(getBoxBounds(boxes[i]), getBoxBounds(boxes[j]), 0)) return true;
      }
    }
    return false;
  }

  // ===== 一键布局预设 =====
  // 改动前先存撤销快照（见 saveLayoutUndoSnapshot）。
  // 默认保留每个盒子的原尺寸、只挪位置（layoutKeepSize），放不下就如实提示而不是偷偷缩小；
  // 关掉「保持盒子尺寸」后回到旧的「按预设统一尺寸」行为。
  //   grid    网格：保留尺寸时按原宽高从左到右排，超出可用宽度就换行
  //   cascade 阶梯错位：每个盒子比上一个右移 + 下移一段，层次分明
  //   stack   单列堆叠：竖向依次排开（保留尺寸时居中，不再强拉宽度）
  //   sides   两侧留空：左右两列贴边、中间留空，单侧放不下时同侧向内再开一列
  //
  // 只挪位置、不改尺寸的防重叠：实在放不下就保留原位（允许重叠），
  // 交给 hasRealOverlap 如实提示，绝不把用户摆好的盒子缩小。
  function deoverlapKeepSize(list) {
    let moved = false;
    const placed = [];
    list.forEach(b => {
      const rect = getBoxBounds(b);
      if (placed.some(p => rectsOverlap(rect, p, BOX_MARGIN))) {
        const spot = placeRectFree(rect.w, rect.h, b.x, b.y, b.id);
        if (spot) { b.x = spot.x; b.y = spot.y; moved = true; }
      }
      placed.push(getBoxBounds(b));
    });
    return moved;
  }

  // 把一组盒子按可用高度切成若干列（保持原有顺序与尺寸）
  function packColumns(list, availH, gap) {
    const cols = [];
    let cur = [], curH = 0;
    list.forEach(b => {
      const h = getBoxBounds(b).h;
      if (cur.length && curH + gap + h > availH) { cols.push(cur); cur = []; curH = 0; }
      curH += (cur.length ? gap : 0) + h;
      cur.push(b);
    });
    if (cur.length) cols.push(cur);
    return cols;
  }

  // 保留尺寸的排法（只写 x / y，不碰 w / h，也不展开收起的盒子）
  function applyLayoutPresetKeepSize(kind, active, g) {
    const { left, top, gap, availW, availH, vw } = g;
    if (kind === 'cascade') {
      const stepX = Math.max(24, Math.round(availW * 0.05));
      const stepY = Math.max(20, Math.round(availH * 0.05));
      active.forEach((b, i) => {
        const r = getBoxBounds(b);
        const c = clampCoordsToScreen(left + stepX * i, top + stepY * i, r.w, r.h);
        b.x = c.x;
        b.y = c.y;
      });
    } else if (kind === 'stack') {
      let y = top;
      active.forEach(b => {
        const r = getBoxBounds(b);
        b.x = Math.round(left + Math.max(0, (availW - r.w) / 2));
        b.y = Math.round(y);
        y += r.h + gap;
      });
    } else if (kind === 'sides') {
      // 按当前水平位置分边：中心线左侧的留左、右侧的去右，各自按原有上下顺序堆叠；
      // 某一侧空了就退回「按顺序交替分配」，保证两侧都有内容。
      const mid = vw / 2;
      let leftList = [], rightList = [];
      active.forEach(b => {
        const r = getBoxBounds(b);
        ((r.x + r.w / 2) <= mid ? leftList : rightList).push(b);
      });
      if (!leftList.length || !rightList.length) {
        leftList = [];
        rightList = [];
        active.forEach((b, i) => (i % 2 === 0 ? leftList : rightList).push(b));
      }
      const byY = (a, b) => (getBoxBounds(a).y - getBoxBounds(b).y);
      leftList.sort(byY);
      rightList.sort(byY);
      // 左列从屏幕左边往右排，右列从右边往左排，尽量保住中间的空档。
      const placeSide = (list, fromRight) => {
        let edge = fromRight ? vw - left : left;
        packColumns(list, availH, gap).forEach(col => {
          const colW = Math.max(...col.map(b => getBoxBounds(b).w));
          const colX = fromRight ? edge - colW : edge;
          let y = top;
          col.forEach(b => {
            const r = getBoxBounds(b);
            b.x = Math.round(fromRight ? colX + colW - r.w : colX);
            b.y = Math.round(y);
            y += r.h + gap;
          });
          edge = fromRight ? colX - gap : colX + colW + gap;
        });
      };
      placeSide(leftList, false);
      placeSide(rightList, true);
    } else {
      let x = left, y = top, rowH = 0;
      active.forEach(b => {
        const r = getBoxBounds(b);
        if (x > left && x + r.w > left + availW) { x = left; y += rowH + gap; rowH = 0; }
        b.x = Math.round(x);
        b.y = Math.round(y);
        x += r.w + gap;
        rowH = Math.max(rowH, r.h);
      });
    }
    deoverlapKeepSize(active);
  }

  function applyLayoutPreset(kind) {
    const active = boxes.filter(b => !b.edgeDock);
    if (!active.length) {
      showToast('桌面上没有可排列的盒子（贴边收起的盒子会保持原位）');
      return false;
    }
    saveLayoutUndoSnapshot('preset:' + kind);
    const vw = window.innerWidth, vh = window.innerHeight;
    const left = 24;
    const top = 64;
    const gap = BOX_MARGIN + 4;
    const availW = Math.max(320, vw - left * 2);
    const availH = Math.max(240, vh - top - 40);
    // 「两侧留空」本身就依赖原尺寸，永远走保留尺寸分支
    const keep = layoutKeepSize || kind === 'sides';

    if (keep) {
      // 保留尺寸时先按标准间距排；高度放不下就逐档压缩间距，实在放不下才如实提示
      let fitted = false;
      for (const g of [gap, 10, 6]) {
        applyLayoutPresetKeepSize(kind, active, { left, top, gap: g, availW, availH, vw, vh });
        const bottom = Math.max(...active.map(b => { const r = getBoxBounds(b); return r.y + r.h; }));
        if (bottom <= vh - 16) { fitted = true; break; }
      }
      if (!fitted) showToast('屏幕高度放不下全部盒子，已尽量压缩间距，可手动微调');
    } else if (kind === 'cascade') {
      const stepX = Math.max(24, Math.round(availW * 0.05));
      const stepY = Math.max(20, Math.round(availH * 0.05));
      active.forEach((b, i) => {
        b.w = Math.min(b.w || 340, Math.max(240, availW - stepX * (active.length - 1)));
        b.h = Math.min(b.h || 300, Math.max(160, availH - stepY * (active.length - 1)));
        b.x = Math.round(left + stepX * i);
        b.y = Math.round(top + stepY * i);
        b.preCollapse = null;
        b.collapsed = false;
      });
    } else if (kind === 'stack') {
      let y = top;
      active.forEach(b => {
        b.w = Math.max(240, Math.min(availW, 720));
        b.h = Math.min(b.h || 300, Math.max(160, availH));
        b.x = Math.round(left + (availW - b.w) / 2);
        b.y = Math.round(y);
        b.preCollapse = null;
        y += b.h + gap;
        b.collapsed = false;
      });
    } else {
      const n = active.length;
      const cols = Math.max(1, Math.min(n, Math.ceil(Math.sqrt(n * (availW / Math.max(1, availH))))));
      const rows = Math.ceil(n / cols);
      const cellW = Math.max(200, Math.floor((availW - gap * (cols - 1)) / cols));
      const cellH = Math.max(150, Math.floor((availH - gap * (rows - 1)) / rows));
      active.forEach((b, i) => {
        const c = i % cols;
        const r = Math.floor(i / cols);
        b.w = cellW;
        b.h = cellH;
        b.x = Math.round(left + c * (cellW + gap));
        b.y = Math.round(top + r * (cellH + gap));
        b.preCollapse = null;
        b.collapsed = false;
      });
    }

    if (keep) {
      // 保留尺寸时不能再用会收缩盒子的 deoverlapAllBoxes
      if (hasRealOverlap()) showToast('屏幕放不下，部分盒子仍有重叠（尺寸已保留，可手动微调）');
    } else {
      // 预设只负责「摆成想要的形状」，残余重合交给防重叠引擎兜底
      deoverlapAllBoxes();
    }
    saveState();
    renderDesktop(document.getElementById('search-input').value);
    if (typeof invalidateBoxRects === 'function') invalidateBoxRects();
    syncHitRects();
    return true;
  }

  function syncClipboardBackendState() {
    if (!invoke) return;
    const needClip = boxes.some(b => b.widgetType === 'clipboard') || (boxes.some(b => b.widgetType === 'note') && !!noteData.autoClip);
    invoke('set_clipboard_watch', { enable: needClip }).catch(() => {});
  }

  function hexToRgba(hex, alpha) {
    const clean = (hex || DEFAULT_GLASS_COLOR).replace('#', '');
    const bigint = parseInt(clean, 16);
    return `rgba(${(bigint >> 16) & 255}, ${(bigint >> 8) & 255}, ${bigint & 255}, ${alpha})`;
  }

  // 格子名称 / 图标是用户输入，插入 innerHTML 前必须转义，
  // 否则名字里写个 < 就能把整个标题栏拆掉（改名功能上线后这条才真正暴露）
  function escHtml(v) {
    return String(v == null ? '' : v)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }

  // 命中区上报：同一事件循环内的多次调用合并成一次，内容没变就不重复发 IPC。
  // 旧版一次拖拽会连着触发 rAF + 300/320/360ms 多个定时器，每次都把全部盒子量一遍
  // （getBoundingClientRect 会强制同步布局）再推一次 IPC。
  // 合并用 setTimeout(0) 而不是 rAF：无头环境 / 窗口被遮挡时 rAF 可能一直不触发，
  // 命中区就会停在旧状态，鼠标穿透立刻错位。
  let hitRectTimer = 0;
  let hitRectDirty = false;
  let lastHitRectsKey = '';
  let lastHitRectsAt = 0;
  let lastFlushAt = 0;

  function syncHitRects() {
    if (!invoke || modalOpen) return;
    hitRectDirty = true;
    if (hitRectTimer) return;
    // 展开 / 收起、拖拽、缩放期间尺寸每帧都在变：命中区最多每 120ms 量一次，
    // 否则每帧 getBoundingClientRect（强制同步布局）+ IPC 会把动画拖成幻灯片。
    const wait = Math.max(0, 120 - (Date.now() - lastFlushAt));
    hitRectTimer = setTimeout(() => {
      hitRectTimer = 0;
      if (!hitRectDirty) return;
      hitRectDirty = false;
      lastFlushAt = Date.now();
      flushHitRects();
    }, wait);
  }

  // 搜索框 / 命令面板的显隐动画只动 transform 的 Y 轴，getBoundingClientRect 量到的是过渡
  // 半路的坐标：实测搜索框刚呼出时命中区被登记到 y=-72，而它最终停在 y=14，之后又没人重算，
  // 窗口在搜索框这一带一直是穿透的 —— 表现就是「鼠标放上去没反应、点也点不到」。
  // offsetTop / offsetWidth 是布局坐标，不受 transform 影响，任何时刻都等于动画结束后的位置。
  function pushFixedLayerRect(rects, el, pad) {
    const r = el.getBoundingClientRect();
    rects.push({
      x: r.left - pad,
      y: el.offsetTop - pad,
      width: el.offsetWidth + pad * 2,
      height: el.offsetHeight + pad * 2
    });
  }

  function flushHitRects() {
    if (!invoke || modalOpen) return;
    const now = Date.now();
    if (isPeeking) {
      if (lastHitRectsKey === '[]' && now - lastHitRectsAt < 400) return;
      lastHitRectsKey = '[]';
      lastHitRectsAt = now;
      invoke('update_hit_rects', { rects: [] });
      return;
    }
    const rects = [];
    const pad = 6;
    const pill = document.getElementById('control-pill');
    if (pill) { const r = pill.getBoundingClientRect(); rects.push({ x: r.left - pad, y: r.top - pad, width: r.width + pad * 2, height: r.height + pad * 2 }); }
    const sb = document.getElementById('search-bar');
    if (sb && sb.classList.contains('active')) pushFixedLayerRect(rects, sb, pad);
    // 命令面板在搜索框下方，必须单独登记命中区，否则点击会穿透到桌面
    const pp = document.getElementById('palette-panel');
    if (pp && pp.classList.contains('open')) pushFixedLayerRect(rects, pp, pad);
    const ctx = document.getElementById('ctx-menu');
    if (ctx && ctx.style.display === 'flex') { const r = ctx.getBoundingClientRect(); rects.push({ x: r.left - pad, y: r.top - pad, width: r.width + pad * 2, height: r.height + pad * 2 }); }
    const stage = document.getElementById('desktop-stage');
    if (stage && !stage.classList.contains('hidden-mode')) {
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      const boxById = new Map(boxes.map(b => [b.id, b]));
      document.querySelectorAll('.fence-box').forEach(el => {
        // 贴边收起的盒子只剩一条抓取条：命中区按数据模型算，绝不能用
        // getBoundingClientRect —— transform 有 0.26s 过渡，途中量到的是
        // 半路坐标，命中区会停在屏幕中间，于是抓取条「看得见但点不到」。
        const box = boxById.get(el.dataset.id);
        if (box && box.edgeDock && el.classList.contains('dock-hidden')) {
          const inward = 10;   // 抓取条内侧再多给 10px，鼠标贴近边缘就能唤出
          const h = box.collapsed ? 42 : (el.offsetHeight || box.h || 300);
          const y = Math.max(0, Math.min(box.y, vh));
          const x = box.edgeDock === 'right' ? vw - DOCK_TAB - inward - pad : 0;
          rects.push({
            x,
            y: y - pad,
            width: DOCK_TAB + inward + pad * 2,
            height: Math.min(h, Math.max(24, vh - y)) + pad * 2
          });
          return;
        }
        const r = el.getBoundingClientRect();
        rects.push({ x: r.left - pad, y: r.top - pad, width: r.width + pad * 2, height: r.height + pad * 2 });
      });
    }
    const key = JSON.stringify(rects);
    // 内容没变就不重复推；超过 400ms 仍会补推一次，防止后端状态被别处清空（顶层呼出）而前端不知道
    if (key === lastHitRectsKey && now - lastHitRectsAt < 400) return;
    lastHitRectsKey = key;
    lastHitRectsAt = now;
    invoke('update_hit_rects', { rects });
  }

  // 贴边盒子：抓取条 + 悬停展开。
  // 统一在渲染末尾绑定，文件盒子和功能格子共用同一套，不会两边各写一份漏掉一边。
  function decorateDockedBoxes() {
    document.querySelectorAll('.fence-box').forEach(el => {
      const box = boxes.find(b => b.id === el.dataset.id);
      const side = box && box.edgeDock ? box.edgeDock : '';
      let grip = el.querySelector('.dock-grip');
      if (!side) {
        // 取消贴边后抓取条必须跟着消失，否则会留下一条点不动的死边
        if (grip) grip.remove();
        return;
      }
      if (!grip) {
        grip = document.createElement('div');
        grip.className = 'dock-grip';
        el.appendChild(grip);
      }
      // 右侧贴边收起时抓取条在盒子左缘，箭头朝左表示「点我滑出来」
      grip.textContent = side === 'right' ? '‹' : '›';
      // 同一个元素可能被重复装饰（例如拖动结束后恢复贴边类名），只绑一次
      if (el.dataset.dockWired === '1') return;
      el.dataset.dockWired = '1';

      // transform 过渡结束后再校准一次命中区，避免命中区停在过渡半路
      const resyncSoon = () => {
        requestAnimationFrame(syncHitRects);
        setTimeout(syncHitRects, 300);
      };

      let hideTimer = 0;
      const reveal = () => {
        clearTimeout(hideTimer);
        el.classList.remove('dock-hidden');
        resyncSoon();
      };
      const scheduleHide = () => {
        clearTimeout(hideTimer);
        hideTimer = setTimeout(() => {
          if (el.classList.contains('dragging')) return;
          if (el.matches(':hover')) return;
          el.classList.add('dock-hidden');
          resyncSoon();
        }, 240);
      };

      el.addEventListener('mouseenter', reveal);
      el.addEventListener('mouseleave', scheduleHide);

      // 抓取条上按下：先把盒子滑出来，并吞掉这一次按下（不启动拖拽），
      // 这样「点一下」是展开、「再按住」才是拖动，不会出现点了又立刻缩回去
      el.addEventListener('mousedown', (e) => {
        if (e.button !== 0) return;
        if (!el.classList.contains('dock-hidden')) return;
        e.preventDefault();
        e.stopPropagation();
        reveal();
        if (invoke) invoke('focus_window').catch(() => {});
      }, true);
    });
  }

  function getFallbackGlyph(item) {
    if (item.is_dir) return '📁';
    const map = { lnk: '🚀', exe: '⚙️', pdf: '📕', doc: '📘', docx: '📘', xls: '📗', xlsx: '📗', png: '🖼️', jpg: '🖼️', mp4: '🎬', zip: '📦', rar: '📦', txt: '📝', md: '📝' };
    return map[item.ext] || '📄';
  }

  function matchBoxRule(item, rules) {
    if (!Array.isArray(rules) || rules.length === 0) return false;
    const itemExt = (item.ext || '').toLowerCase();
    const itemName = (item.name || '').toLowerCase();
    for (const rawRule of rules) {
      const rule = String(rawRule || '').trim().toLowerCase();
      if (!rule) continue;
      if (rule.includes('*') || rule.includes('?')) {
        const escaped = rule.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.');
        try {
          if (new RegExp(`^${escaped}$`, 'i').test(itemName)) return true;
        } catch (_) {}
      } else {
        const cleanExt = rule.replace(/^\./, '');
        if (itemExt && itemExt === cleanExt) return true;
      }
    }
    return false;
  }

  function sortBoxItems(list, box) {
    const mode = box.sortBy || 'manual';
    const arr = [...list];
    if (mode === 'name') arr.sort((a, b) => a.name.localeCompare(b.name, 'zh-CN'));
    else if (mode === 'ext') arr.sort((a, b) => (a.is_dir === b.is_dir ? a.ext.localeCompare(b.ext) : a.is_dir ? -1 : 1));
    else if (mode === 'time') arr.sort((a, b) => (b.modified || 0) - (a.modified || 0));
    else if (box.customOrder && box.customOrder.length > 0) {
      const idxMap = new Map(box.customOrder.map((p, idx) => [p, idx]));
      arr.sort((a, b) => (idxMap.has(a.path) ? idxMap.get(a.path) : 99999) - (idxMap.has(b.path) ? idxMap.get(b.path) : 99999));
    }
    return arr;
  }

  function classifyDesktopItems(items) {
    const groups = {};
    const fileBoxes = boxes.filter(b => (!b.widgetType || b.widgetType === 'files') && !b.portalPath);
    fileBoxes.forEach(b => { groups[b.id] = []; });
    const fallbackBox = fileBoxes.find(b => b.id === 'other') || fileBoxes[0];
    items.forEach(item => {
      const manualBoxId = manualMap[item.path];
      if (manualBoxId && groups[manualBoxId]) { groups[manualBoxId].push(item); return; }
      const match = fileBoxes.find(b => matchBoxRule(item, b.exts));
      if (match && groups[match.id]) { groups[match.id].push(item); return; }
      if (fallbackBox && groups[fallbackBox.id]) groups[fallbackBox.id].push(item);
    });
    return groups;
  }

  function updateSelectionVisuals() {
    document.querySelectorAll('.icon-card').forEach(c => {
      c.classList.toggle('selected', selectedPaths.has(c.dataset.path));
    });
  }

  function clearSelection() {
    if (selectedPaths.size > 0) {
      selectedPaths.clear();
      updateSelectionVisuals();
    }
  }

  function getActivePortalDir(box) {
    if (!box.portalPath) return '';
    const stack = portalNavStack[box.id];
    if (Array.isArray(stack) && stack.length > 0) return stack[stack.length - 1];
    return box.portalPath;
  }

  async function navigatePortalSubdir(box, targetFolder) {
    if (!invoke || !box.portalPath) return;
    if (!Array.isArray(portalNavStack[box.id])) portalNavStack[box.id] = [box.portalPath];
    portalNavStack[box.id].push(targetFolder);
    portalCache[box.id] = await invoke('get_folder_items', { folderPath: targetFolder });
    clearSelection();
    renderDesktop(document.getElementById('search-input').value);
  }

  async function navigatePortalBack(box) {
    if (!invoke || !box.portalPath) return;
    const stack = portalNavStack[box.id];
    if (Array.isArray(stack) && stack.length > 1) {
      stack.pop();
      const prevDir = stack[stack.length - 1];
      portalCache[box.id] = await invoke('get_folder_items', { folderPath: prevDir });
      clearSelection();
      renderDesktop(document.getElementById('search-input').value);
    }
  }
