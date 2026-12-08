// DeskAura 前端 桌面渲染（盒子与图标网格）
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

  declareModule('render', ['state', 'layout', 'widgets', 'weather', 'drag-select']);

  function renderDesktop(filterText = '') {
    const stage = document.getElementById('desktop-stage');
    stage.innerHTML = '';

    const q = filterText.trim().toLowerCase();
    const allGroups = classifyDesktopItems(desktopItems);
    const filteredGroups = q
      ? classifyDesktopItems(desktopItems.filter(i => textMatches(i.name, q)))
      : allGroups;

    boxes.forEach(box => {
      const wtype = box.widgetType || 'files';
      const isFileBox = wtype === 'files';
      const el = document.createElement('div');
      const dockSide = box.edgeDock || '';
      el.className = 'fence-box'
        + (box.collapsed ? ' collapsed' : '')
        + (box.locked ? ' locked' : '')
        + (box.hideLabels && isFileBox ? ' hide-labels' : '')
        + (dockSide === 'left' ? ' docked-left dock-hidden' : '')
        + (dockSide === 'right' ? ' docked-right dock-hidden' : '');
      el.dataset.id = box.id;

      el.style.setProperty('--dock-y', `${box.y}px`);
      el.style.transform = `translate3d(${box.x}px, ${box.y}px, 0)`;
      el.style.width = (box.w || 340) + 'px';
      if (!box.collapsed) el.style.height = (box.h || 300) + 'px';
      el.style.background = hexToRgba(box.color || DEFAULT_GLASS_COLOR, box.opacity ?? DEFAULT_GLASS_OPACITY);
      el.style.borderRadius = (box.radius ?? 18) + 'px';

      let glintRaf = false;
      el.addEventListener('mousemove', (e) => {
        if (glintRaf || el.classList.contains('dragging')) return;
        glintRaf = true;
        const cx = e.clientX, cy = e.clientY;
        requestAnimationFrame(() => {
          const r = el.getBoundingClientRect();
          el.style.setProperty('--mx', `${Math.round(cx - r.left)}px`);
          el.style.setProperty('--my', `${Math.round(cy - r.top)}px`);
          glintRaf = false;
        });
      });

      // 贴边盒子的抓取条与悬停展开统一在渲染末尾 decorateDockedBoxes() 里绑定，
      // 两种盒子模板共用一套逻辑（见 syncHitRects 之后）

      const isDefaultColor = !box.color || box.color.toLowerCase() === DEFAULT_GLASS_COLOR;
      const dotColor = isDefaultColor ? '#38bdf8' : box.color;

      if (!isFileBox) {
        el.innerHTML = `
          <div class="fence-header">
            <div class="fence-title">
              <span class="tint-dot"></span>
              <span class="fence-emoji">${escHtml(box.icon || '🧩')}</span>
              <span class="fence-title-text">${escHtml(box.title)}</span>
              <span class="fence-badge fence-badge-inline">组件</span>
            </div>
            <div class="fence-actions">
              <button class="hdr-btn btn-more ${box.locked ? 'locked' : ''}" title="更多：锁定 / 外观 / 关闭">⋯</button>
            </div>
          </div>
          <div class="fence-body"></div>
        `;
        const body = el.querySelector('.fence-body');
        const badgeEl = el.querySelector('.fence-badge');
        // 品牌色圆点走 CSSOM：颜色来自用户可选 / 可导入的配置，
        // 拼进 innerHTML 的 style 属性会有注入风险，且会被 CSP 内联样式策略影响
        const wDot = el.querySelector('.tint-dot');
        if (wDot) { wDot.style.background = dotColor; wDot.style.color = dotColor; wDot.style.filter = 'brightness(1.35)'; }
        body.addEventListener('scroll', () => {
          el.classList.toggle('scrolled', body.scrollTop > 4);
        }, { passive: true });
        renderWidgetContent(box, el, body, badgeEl);

        el.querySelector('.btn-more').addEventListener('click', (e) => {
          e.stopPropagation();
          const r = e.currentTarget.getBoundingClientRect();
          openBoxMenu(box, r.right - 210, r.bottom + 6);
        });
      } else {
        let rawList = [];
        let totalCount = 0;
        const navStack = portalNavStack[box.id] || [];
        const inSubdir = box.portalPath && navStack.length > 1;
        let displayTitle = box.title;

        if (box.portalPath) {
          const raw = portalCache[box.id] || [];
          totalCount = raw.length;
          rawList = q ? raw.filter(i => textMatches(i.name, q)) : raw;
          if (inSubdir) {
            const curSub = navStack[navStack.length - 1];
            const segs = curSub.split('\\').filter(Boolean);
            displayTitle = segs[segs.length - 1] || box.title;
          }
        } else {
          totalCount = (allGroups[box.id] || []).length;
          rawList = filteredGroups[box.id] || [];
        }
        const list = sortBoxItems(rawList, box);

        const iconSize = Math.max(24, Number(box.iconSize) || 44);
        const density = box.density || 'normal';
        const preset = GAP_PRESETS[density] || GAP_PRESETS.normal;
        const padAdd = density === 'compact' ? 12 : density === 'spacious' ? 28 : 18;
        // 盒子上存了 gapX / gapY 就用盒子自己的，否则回落到密度预设
        const gapX = Number.isFinite(Number(box.gapX)) && box.gapX !== null && box.gapX !== undefined
          ? Math.max(0, Number(box.gapX))
          : preset.x;
        const gapY = Number.isFinite(Number(box.gapY)) && box.gapY !== null && box.gapY !== undefined
          ? Math.max(0, Number(box.gapY))
          : preset.y;
        const gridGap = `${gapY}px ${gapX}px`;
        const colWidth = iconSize + padAdd;
        const badgeText = q ? `${list.length} / ${totalCount}` : `${totalCount}`;
        const sortLabels = { manual: '手动排序', name: '按名称', ext: '按类型', time: '按修改时间' };

        el.innerHTML = `
          <div class="fence-header">
            <div class="fence-title">
              <span class="tint-dot"></span>
              ${inSubdir ? '<button class="portal-back-btn" title="返回上一级目录">‹ 返回</button>' : `<span class="fence-emoji">${escHtml(box.icon || '📁')}</span>`}
              <span class="fence-title-text" title="${escHtml(displayTitle)}">${escHtml(displayTitle)}</span>
              ${box.portalPath && !inSubdir ? '<span style="font-size:10px;opacity:0.65;flex-shrink:0;">[传送门]</span>' : ''}
              <span class="fence-badge fence-badge-inline">${badgeText}</span>
            </div>
            <div class="fence-actions">
              <button class="hdr-btn btn-more ${box.locked ? 'locked' : ''}" title="更多：排序 / 外观 / 锁定 / 关闭">⋯</button>
            </div>
          </div>
          <div class="fence-body" style="grid-template-columns: repeat(auto-fill, minmax(min(${colWidth}px, calc(50% - ${gapX}px)), 1fr)); column-gap:${gapX}px; row-gap:${gapY}px;"></div>
        `;

        const backBtn = el.querySelector('.portal-back-btn');
        if (backBtn) {
          backBtn.addEventListener('mousedown', (e) => e.stopPropagation());
          backBtn.addEventListener('click', (e) => {
            e.stopPropagation();
            navigatePortalBack(box);
          });
        }

        const body = el.querySelector('.fence-body');
        body.style.columnGap = gapX + 'px';
        body.style.rowGap = gapY + 'px';
        const tintDot = el.querySelector('.tint-dot');
        if (tintDot) { tintDot.style.background = dotColor; tintDot.style.color = dotColor; tintDot.style.filter = 'brightness(1.35)'; }
        // 按实际像素宽度算列数，不依赖 CSS auto-fill 的隐式行为，
        // 保证盒子再窄也不会退化成单列（找东西不用长滚动）
        const applyColumns = () => {
          if (!el.isConnected && !body.clientWidth) return;
          const avail = body.clientWidth - 24; // 左右 padding 各 12px
          if (avail <= 0) return;
          // 支持 DIY 面板拖动间距时实时预览（读元素上的 live 值，而不是闭包里的初始值）
          const gx = el.__gapXLive !== undefined ? el.__gapXLive : gapX;
          const cw = el.__colWidthLive !== undefined ? el.__colWidthLive : colWidth;
          let cols = Math.floor((avail + gx) / (cw + gx));
          cols = Math.max(1, Math.min(cols, 10));
          if (avail >= 150) cols = Math.max(cols, 2);
          body.style.gridTemplateColumns = `repeat(${cols}, minmax(0, 1fr))`;
        };
        el.__applyColumns = applyColumns;
        body.addEventListener('scroll', () => {
          el.classList.toggle('scrolled', body.scrollTop > 4);
        }, { passive: true });
        body.addEventListener('mousedown', (e) => startBoxLassoSelect(e, box, body));

        list.forEach(item => {
          const card = document.createElement('div');
          card.className = 'icon-card' + (selectedPaths.has(item.path) ? ' selected' : '');
          const dirHint = item.is_dir
            ? (box.portalPath ? '（双击在盒内打开 / 拖入文件到此目录）' : '（可直接拖入文件到此文件夹）')
            : '';
          card.title = item.name + dirHint + '\n' + item.path;
          card.dataset.path = item.path;
          card.dataset.name = item.name;
          card.dataset.isDir = item.is_dir ? '1' : '0';
          card.dataset.boxId = box.id;

          const iconHtml = item.icon_data
            ? `<img class="icon-img" style="width:${iconSize}px;height:${iconSize}px;" src="${item.icon_data}" alt="" />`
            : `<div class="icon-glyph" style="width:${iconSize}px;height:${iconSize}px;font-size:${Math.round(iconSize*0.5)}px;">${getFallbackGlyph(item)}</div>`;

          card.innerHTML = iconHtml;
          // Tauri 的 CSP 收紧后（nonce 使 unsafe-inline 失效），innerHTML 里的 style 属性不会被应用，
          // 图标会退回图片原生尺寸 —— 这正是「预览小、保存后变大」的根源。尺寸必须走 CSSOM。
          const iconEl = card.firstElementChild;
          if (iconEl) {
            iconEl.style.width = iconSize + 'px';
            iconEl.style.height = iconSize + 'px';
            if (iconEl.classList.contains('icon-glyph')) iconEl.style.fontSize = Math.round(iconSize * 0.5) + 'px';
          }
          const nameEl = document.createElement('div');
          nameEl.className = 'icon-name';
          nameEl.textContent = item.name;
          card.appendChild(nameEl);

          card.addEventListener('mousedown', (e) => {
            if (e.button !== 0) return;
            e.stopPropagation();
            // 让窗口拿到键盘焦点，选中后的 Ctrl+C / F2 / Delete 才会生效
            if (invoke) invoke('focus_window').catch(() => {});
            startPointerIconDrag(e, item, box, card, list);
          });

          card.addEventListener('dblclick', (e) => {
            e.stopPropagation();
            if (item.is_dir && box.portalPath) {
              navigatePortalSubdir(box, item.path);
            } else if (invoke) {
              invoke('open_item', { path: item.path })
                .catch(err => showToast('打开失败：' + (err && err.message ? err.message : err)));
            }
          });

          card.addEventListener('contextmenu', (e) => {
            e.preventDefault();
            e.stopPropagation();
            if (invoke) invoke('focus_window').catch(() => {});
            refreshClipboardFiles();
            if (!selectedPaths.has(item.path)) {
              selectedPaths.clear();
              selectedPaths.add(item.path);
              updateSelectionVisuals();
            }
            showContextMenu(e.clientX, e.clientY, item, box);
          });

          body.appendChild(card);
        });

        // 「⋯」把排序 / 重命名 / 锁定 / 关闭收进一个菜单，标题栏只留一个按钮
        el.querySelector('.btn-more').addEventListener('click', (e) => {
          e.stopPropagation();
          const r = e.currentTarget.getBoundingClientRect();
          openBoxMenu(box, r.right - 210, r.bottom + 6);
        });
      }

      // 锁定 / 外观 / 关闭已统一收进「⋯」菜单，标题栏不再有独立按钮

      const header = el.querySelector('.fence-header');
      // 记住最近交互的格子：没有选中文件时按 F2 就重命名它
      el.addEventListener('mousedown', () => { lastActiveBoxId = box.id; }, true);

      // 标题栏右键 = 格子菜单（重命名 / 外观 / 锁定 / 关闭）。以前这里根本不弹菜单，
      // 只能绕到右上角 ⋯，改个名字要多点好几步。
      header.addEventListener('contextmenu', (e) => {
        if (e.target.closest('.hdr-btn, .portal-back-btn')) return;
        e.preventDefault();
        e.stopPropagation();
        if (invoke) invoke('focus_window').catch(() => {});
        openBoxMenu(box, e.clientX, e.clientY);
      });

      // 双击标题栏：直接切换类名，保留 DOM 让弹簧高度与胶囊圆角过渡动画完整播放
      header.addEventListener('dblclick', (e) => {
        if (e.target.closest('.hdr-btn, .portal-back-btn')) return;
        e.stopPropagation();
        const liquid = document.body.classList.contains('liquid-flow');
        // 液滴动效统一入口：WAAPI 接管 transform（位置全靠内联 transform，不能用类关键帧），
        // 动画期间临时关掉 CSS 的 transform 过渡，避免动画结束时被未播完的过渡拉出回跳
        const playLiquid = (frames, dur) => {
          if (!liquid) return;
          if (el._liquidAnim) el._liquidAnim.cancel();
          const prevTransition = el.style.transition;
          el.style.transition = 'opacity 0.26s var(--fluid), box-shadow 0.28s var(--fluid), border-color 0.22s var(--fluid), border-radius 0.36s var(--spring), height 0.36s var(--spring), width 0.34s var(--spring-soft), scale 0.26s var(--spring)';
          const anim = el.animate(frames, { duration: dur, easing: 'cubic-bezier(0.22,1,0.36,1)' });
          el._liquidAnim = anim;
          const done = () => {
            el.style.transition = prevTransition;
            if (el._liquidAnim === anim) el._liquidAnim = null;
          };
          anim.addEventListener('finish', done, { once: true });
          anim.addEventListener('cancel', done, { once: true });
        };
        box.collapsed = !box.collapsed;
        el.classList.toggle('collapsed', box.collapsed);
        if (box.collapsed) {
          el.style.height = '';
          // 展开时若被碰撞引擎挪了位，收起时回到展开前的原位，布局不会越挪越乱；
          // 展开期间被手动拖动过的话 preCollapse 已在拖拽结束时作废，就地收起
          if (box.preCollapse && !box.edgeDock && (box.x !== box.preCollapse.x || box.y !== box.preCollapse.y)) {
            const sx = box.x, sy = box.y;
            box.x = box.preCollapse.x;
            box.y = box.preCollapse.y;
            el.style.transform = `translate3d(${box.x}px, ${box.y}px, 0)`;
            // 液滴归位：飞回原位途中沿主运动方向拉伸，落点前轻微过冲再收回
            const dx = box.x - sx, dy = box.y - sy;
            const dist = Math.hypot(dx, dy);
            if (liquid && dist > 2) {
              const horiz = Math.abs(dx) > Math.abs(dy);
              playLiquid([
                { transform: `translate3d(${sx}px, ${sy}px, 0) scale(1, 1)` },
                { transform: `translate3d(${(sx + box.x) / 2}px, ${(sy + box.y) / 2}px, 0) scale(${horiz ? '1.08, 0.94' : '0.94, 1.08'})`, offset: 0.55 },
                { transform: `translate3d(${box.x + dx * 0.06}px, ${box.y + dy * 0.06}px, 0) scale(${horiz ? '0.97, 1.03' : '1.03, 0.97'})`, offset: 0.85 },
                { transform: `translate3d(${box.x}px, ${box.y}px, 0) scale(1, 1)` }
              ], Math.min(460, 180 + dist * 0.9));
            }
          } else if (liquid) {
            // 原地收起：标题条做一次「吸水」脉冲
            el.classList.remove('absorb-pulse');
            void el.offsetWidth;
            el.classList.add('absorb-pulse');
            if (!el._absorbEnd) {
              el._absorbEnd = (ev) => {
                if (ev.animationName === 'hdr-absorb' && !ev.pseudoElement) el.classList.remove('absorb-pulse');
              };
              el.addEventListener('animationend', el._absorbEnd);
            }
          }
          box.preCollapse = null;
        } else {
          // 记住展开前抓取条的位置，收起时回到这里
          if (!box.edgeDock) box.preCollapse = { x: box.x, y: box.y };
          // 展开时检查是否会压到下方盒子，若重合则平滑推开到安全位置
          const h = box.h || 300;
          el.style.height = h + 'px';
          const oldX = box.x, oldY = box.y;
          if (boxCollisionEnabled && !box.edgeDock) {
            const resolved = resolveBoxCollision(box.id, box.x, box.y, box.w || 340, h, box.x, box.y);
            if (resolved.x !== box.x || resolved.y !== box.y) {
              box.x = resolved.x;
              box.y = resolved.y;
              el.style.transform = `translate3d(${box.x}px, ${box.y}px, 0)`;
            }
          }
          // 液滴展开：从胶囊先压扁再果冻式弹开；若被碰撞推开，滑移与弹跳一次完成
          if (liquid) {
            playLiquid([
              { transform: `translate3d(${oldX}px, ${oldY}px, 0) scale(0.94, 0.9)` },
              { transform: `translate3d(${box.x}px, ${box.y}px, 0) scale(1.05, 1.02)`, offset: 0.6 },
              { transform: `translate3d(${box.x}px, ${box.y}px, 0) scale(1, 1)` }
            ], 420);
          }
        }
        saveState();
        setTimeout(syncHitRects, 360);
      });

      header.addEventListener('mousedown', (e) => {
        if (e.button !== 0 || e.target.closest('.hdr-btn, .portal-back-btn') || box.locked) return;
        e.preventDefault();

        const startMouseX = e.clientX;
        const startMouseY = e.clientY;
        const origX = box.x;
        const origY = box.y;
        const curW = el.offsetWidth;
        const curH = el.offsetHeight;
        let curX = origX;
        let curY = origY;
        let rafPending = false;
        let lastBumpedIds = new Set();
        // 只有真的移动了才解除贴边类名：点一下抓取条不应该既展开又立刻重新收起
        let undockedForDrag = false;
        let lastPtrX = startMouseX;
        let lastPtrY = startMouseY;

        if (invoke) invoke('set_interacting', { active: true });
        el.classList.add('dragging');

        // 对齐线同时包含其他盒子的边缘 + 带 BOX_MARGIN 边界感的相邻贴合线
        const otherEdgesX = [16, window.innerWidth - 16];
        const otherEdgesY = [16, window.innerHeight - 16];
        boxes.forEach(other => {
          if (other.id === box.id || other.edgeDock) return;
          const ob = getBoxBounds(other);
          otherEdgesX.push(ob.x, ob.x + ob.w, ob.x - BOX_MARGIN, ob.x + ob.w + BOX_MARGIN);
          otherEdgesY.push(ob.y, ob.y + ob.h, ob.y - BOX_MARGIN, ob.y + ob.h + BOX_MARGIN);
        });

        const guideV = document.getElementById('guide-v');
        const guideH = document.getElementById('guide-h');
        const SNAP_DIST = 10;

        const updateBumpVisuals = (nextIds) => {
          lastBumpedIds.forEach(id => {
            if (!nextIds.has(id)) {
              const node = document.querySelector(`.fence-box[data-id="${id}"]`);
              if (node) node.classList.remove('collision-bump');
            }
          });
          nextIds.forEach(id => {
            if (!lastBumpedIds.has(id)) {
              const node = document.querySelector(`.fence-box[data-id="${id}"]`);
              if (node) node.classList.add('collision-bump');
            }
          });
          lastBumpedIds = nextIds;
        };

        const onMove = (ev) => {
          lastPtrX = ev.clientX;
          lastPtrY = ev.clientY;
          if (!undockedForDrag && (Math.abs(ev.clientX - startMouseX) > 2 || Math.abs(ev.clientY - startMouseY) > 2)) {
            undockedForDrag = true;
            el.classList.remove('dock-hidden', 'docked-left', 'docked-right');
          }
          let nextX = Math.max(0, Math.min(window.innerWidth - curW, origX + (ev.clientX - startMouseX)));
          let nextY = Math.max(0, Math.min(window.innerHeight - 42, origY + (ev.clientY - startMouseY)));
          let snappedV = null, snappedH = null;

          for (const edge of otherEdgesX) {
            if (Math.abs(nextX - edge) < SNAP_DIST) { nextX = edge; snappedV = edge; break; }
            if (Math.abs(nextX + curW - edge) < SNAP_DIST) { nextX = edge - curW; snappedV = edge; break; }
          }
          for (const edge of otherEdgesY) {
            if (Math.abs(nextY - edge) < SNAP_DIST) { nextY = edge; snappedH = edge; break; }
            if (Math.abs(nextY + curH - edge) < SNAP_DIST) { nextY = edge - curH; snappedH = edge; break; }
          }

          // 实时盒体防重叠与边界贴边滑动
          const resolved = resolveBoxCollision(box.id, nextX, nextY, curW, curH, curX, curY);
          curX = resolved.x;
          curY = resolved.y;

          if (!rafPending) {
            rafPending = true;
            requestAnimationFrame(() => {
              el.style.transform = `translate3d(${curX}px, ${curY}px, 0)`;
              updateBumpVisuals(resolved.collidedIds);
              if (snappedV !== null) { guideV.style.left = snappedV + 'px'; guideV.style.display = 'block'; } else { guideV.style.display = 'none'; }
              if (snappedH !== null) { guideH.style.top = snappedH + 'px'; guideH.style.display = 'block'; } else { guideH.style.display = 'none'; }
              rafPending = false;
            });
          }
        };

        const onUp = () => {
          document.removeEventListener('mousemove', onMove);
          document.removeEventListener('mouseup', onUp);
          el.classList.remove('dragging');
          updateBumpVisuals(new Set());
          guideV.style.display = 'none';
          guideH.style.display = 'none';

          // 没有真正移动：只是点了一下（典型场景是点贴边盒子的抓取条），
          // 不要重算贴边，否则会「刚滑出来又被收回去」
          if (!undockedForDrag) {
            if (invoke) invoke('set_interacting', { active: false });
            syncHitRects();
            return;
          }

          box.x = curX;
          box.y = curY;
          // 展开状态下被手动拖动过：展开前的位置记忆作废，收起时就地收起
          if (!box.collapsed) box.preCollapse = null;

          const prevDock = box.edgeDock || '';
          const vw = window.innerWidth, vh = window.innerHeight;
          // 光标必须真的推到屏幕边缘才算「有意贴边」。
          // 之前只看盒子坐标，而拖拽时坐标本来就被夹在屏幕内，
          // 于是任何长条盒子往右一拖就必然触发收起了。
          const atLeft = lastPtrX <= DOCK_TRIGGER && curX <= DOCK_TRIGGER;
          const atRight = lastPtrX >= vw - DOCK_TRIGGER && curX + curW >= vw - DOCK_TRIGGER;
          box.edgeDock = '';

          if (atLeft || atRight) {
            const side = atLeft ? 'left' : 'right';
            box.x = side === 'left' ? 0 : Math.max(0, vw - curW);
            box.y = Math.max(0, Math.min(curY, Math.max(0, vh - 60)));
            if (isDockHidable(curW)) {
              box.edgeDock = side;
              showToast(`「${box.title}」已贴${side === 'left' ? '左' : '右'}边自动收起（悬停或点抓取条滑出）`);
            } else {
              // 长条盒子保持完整可见：收起后只剩一条窄缝，容易彻底点不到
              showToast(`「${box.title}」已贴住${side === 'left' ? '左' : '右'}边缘；长条盒子不自动收起，可直接拖动`);
            }
          }

          saveState();
          if (invoke) invoke('set_interacting', { active: false });
          if ((box.edgeDock || '') !== prevDock) {
            renderDesktop(document.getElementById('search-input').value);
          } else if (box.edgeDock) {
            // 贴边状态没变，但拖动时临时摘掉过类名，这里恢复并重新校准命中区
            el.classList.add(box.edgeDock === 'left' ? 'docked-left' : 'docked-right');
            el.classList.add('dock-hidden');
            decorateDockedBoxes();
            setTimeout(syncHitRects, 320);
          } else {
            syncHitRects();
          }
        };

        document.addEventListener('mousemove', onMove);
        document.addEventListener('mouseup', onUp);
      });

      el.addEventListener('mousedown', (e) => {
        if (e.button !== 0) return;
        const rect = el.getBoundingClientRect();
        if (e.clientX < rect.right - 18 || e.clientY < rect.bottom - 18) return;
        // 角落上的图标卡片优先走自己的拖拽/双击
        if (e.target.closest('.icon-card')) return;
        el.classList.add('dragging');
        el.__nativeResizing = true;
        if (invoke) invoke('set_interacting', { active: true });
        // CSS resize 松开鼠标的位置可能在元素之外，必须 document 级收尾，
        // 否则 interacting 永远为真 → 整个桌面被窗口挡住点不动
        const endResize = () => {
          document.removeEventListener('mouseup', endResize, true);
          window.removeEventListener('blur', endResize);
          if (el.isConnected) {
            el.classList.remove('dragging');
            el.__nativeResizing = false;
            if (!box.collapsed) {
              const rawW = Math.round(el.offsetWidth);
              const rawH = Math.round(el.offsetHeight);
              const res = commitBoxSize(box, el, rawW, rawH);
              flushBoxSizeSave();
              // 最后一道保险：万一状态里本来就带着重合（老版本存下的布局），
              // 松手后立刻整体解一次，绝不让「重合」继续留在屏幕上和状态里
              if (boxCollisionEnabled && !box.edgeDock &&
                  hasAnyOverlap({ x: box.x, y: box.y, w: box.w || 340, h: box.h || 300 }, box.id, BOX_MARGIN)) {
                if (deoverlapAllBoxes()) {
                  saveState();
                  renderDesktop(document.getElementById('search-input').value);
                }
              }
              if (res.clamped && boxCollisionEnabled && !box.edgeDock) {
                showToast(`「${box.title}」已停在可用区域边界，不会压住相邻格子`);
              }
            }
            syncHitRects();
          } else {
            el.__nativeResizing = false;
          }
          if (invoke) invoke('set_interacting', { active: false });
        };
        document.addEventListener('mouseup', endResize, true);
        window.addEventListener('blur', endResize);
      });
      el.addEventListener('mouseup', () => {
        if (el.classList.contains('dragging')) {
          el.classList.remove('dragging');
          if (invoke) invoke('set_interacting', { active: false });
        }
        if (!box.collapsed) {
          const rawW = Math.round(el.offsetWidth);
          const rawH = Math.round(el.offsetHeight);
          if (Math.abs(rawW - (box.w || 0)) > 1 || Math.abs(rawH - (box.h || 0)) > 1) {
            commitBoxSize(box, el, rawW, rawH);
            flushBoxSizeSave();
          }
        }
      });

      stage.appendChild(el);
      if (typeof el.__applyColumns === 'function') el.__applyColumns();

      // CSS resize 手柄拖动不会触发我们的 mouseup，用 ResizeObserver 兜住中间帧与漏收的松手：
      // 只在本元素确实处于原生缩放过程中才回写（折叠/展开动画、程序改尺寸不参与），
      // 且回写必须经过 commitBoxSize 限幅，否则会把未校验尺寸写进状态造成重合。
      if (!box.collapsed && typeof ResizeObserver !== 'undefined') {
        let rafId = 0;
        const ro = new ResizeObserver(() => {
          cancelAnimationFrame(rafId);
          rafId = requestAnimationFrame(() => {
            if (!el.isConnected) { ro.disconnect(); return; }
            if (!el.__nativeResizing || box.collapsed) return;
            const w = Math.round(el.offsetWidth);
            const h = Math.round(el.offsetHeight);
            if (w < 80 || h < 60) return;
            commitBoxSize(box, el, w, h);
          });
        });
        ro.observe(el);
      }
    });

    decorateDockedBoxes();
    requestAnimationFrame(syncHitRects);
    // 有贴边盒子时，等 transform 过渡跑完再同步一次命中区
    if (boxes.some(b => b.edgeDock)) setTimeout(syncHitRects, 320);
  }
