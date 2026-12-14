// DeskAura 前端 桌面渲染（盒子与图标网格）
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

  declareModule('render', ['state', 'layout', 'widgets', 'weather', 'drag-select']);

  // =========================================================================
  // 增量渲染：盒子元素按 box.id 复用，图标卡按 path 复用
  // 旧版每次 renderDesktop 都把 #desktop-stage 整树清空重建：每个图标卡都要重新解码
  // base64 图标、重新绑定 3~4 个监听器，搜索框每敲一个字（65ms 防抖）、中文输入法
  // 一次上屏、待办勾选都会触发一次全量重建。现在改成「差异补丁」：
  //   · 元素只创建一次，事件只绑一次；
  //   · 数据统一挂在元素上（__box / __item / __list），回调里现取，避免复用后闭包过期；
  //   · 只有值真的变了才写 DOM，顺序变了才移动节点（移动节点会重置盒内滚动位置）。
  // =========================================================================

  // 只在值不同的时候写内联样式：DIY 面板会直接改这些节点，必须能检测到外部改动
  function setInlineStyle(node, prop, value) {
    if (!node || node.style[prop] === value) return;
    node.style[prop] = value;
  }

  function setCustomProp(node, name, value) {
    if (!node || node.style.getPropertyValue(name) === value) return;
    node.style.setProperty(name, value);
  }

  // —— 图标悬浮提示 ——
  // 原生 title 会整块盖住相邻图标、也无法定位，改成自己画一条跟随卡片的小提示条：
  // 优先放在卡片正上方，放不下才落到下方，永远不会挡住旁边的图标。
  let iconTipEl = null;
  let iconTipTimer = 0;
  let iconTipCard = null;

  function ensureIconTip() {
    if (iconTipEl) return iconTipEl;
    iconTipEl = document.createElement('div');
    iconTipEl.id = 'icon-tip';
    document.body.appendChild(iconTipEl);
    return iconTipEl;
  }

  function hideIconTip() {
    clearTimeout(iconTipTimer);
    iconTipTimer = 0;
    iconTipCard = null;
    if (iconTipEl) iconTipEl.style.display = 'none';
  }

  function showIconTip(card) {
    const item = card.__item;
    if (!item) return;
    const box = card.__box;
    const tip = ensureIconTip();
    const dirHint = item.is_dir
      ? (box && box.portalPath ? '（双击在盒内打开 / 拖入文件到此目录）' : '（可直接拖入文件到此文件夹）')
      : '';
    tip.textContent = '';
    const nameLine = document.createElement('div');
    nameLine.className = 'icon-tip-name';
    nameLine.textContent = item.name + dirHint;
    const pathLine = document.createElement('div');
    pathLine.className = 'icon-tip-path';
    pathLine.textContent = item.path;
    tip.appendChild(nameLine);
    tip.appendChild(pathLine);
    tip.style.display = 'block';
    const r = card.getBoundingClientRect();
    const tw = tip.offsetWidth;
    const th = tip.offsetHeight;
    let left = Math.round(r.left + r.width / 2 - tw / 2);
    left = Math.max(8, Math.min(window.innerWidth - tw - 8, left));
    let top = Math.round(r.top - th - 8);
    if (top < 8) top = Math.round(r.bottom + 8);
    tip.style.left = left + 'px';
    tip.style.top = top + 'px';
  }

  function wireIconTip(stage) {
    if (stage.__tipWired) return;
    stage.__tipWired = true;
    stage.addEventListener('mouseover', (e) => {
      const card = e.target.closest && e.target.closest('.icon-card');
      if (!card || card === iconTipCard) return;
      iconTipCard = card;
      clearTimeout(iconTipTimer);
      iconTipTimer = setTimeout(() => showIconTip(card), 420);
    });
    stage.addEventListener('mouseout', (e) => {
      const card = e.target.closest && e.target.closest('.icon-card');
      if (card) hideIconTip();
    });
    // 开始拖拽 / 框选时立刻收掉，避免提示条跟着幽灵图标一起飘
    stage.addEventListener('mousedown', hideIconTip, true);
  }

  // 盒子被程序挪动后（整理 / 视口变化），追光高光用的缓存矩形必须作废
  function invalidateBoxRects() {
    document.querySelectorAll('.fence-box').forEach(n => { n.__rect = null; });
  }

  // —— 图标按需加载 ——
  // 图标本体走 icon:// 协议（后端磁盘缓存直出，不再是 base64 字符串）。
  // 离屏卡片先不请求：盒子收起、滚出视口的图标不占请求与解码，首屏只等看得见的那几十个。
  let iconObserver = null;

  function ensureIconObserver() {
    if (iconObserver) return iconObserver;
    if (typeof IntersectionObserver === 'undefined') return null;
    iconObserver = new IntersectionObserver((entries) => {
      entries.forEach(entry => {
        if (!entry.isIntersecting) return;
        const card = entry.target;
        iconObserver.unobserve(card);
        applyPendingIcon(card);
      });
    }, { rootMargin: '160px 0px' });
    return iconObserver;
  }

  function applyPendingIcon(card) {
    const img = card.__iconEl;
    const src = card.__pendingIconSrc;
    if (!img || !src) return;
    card.__pendingIconSrc = '';
    card.__iconSrc = src;
    img.src = src;
  }

  function queueIconLoad(card, src) {
    card.__pendingIconSrc = src;
    const observer = ensureIconObserver();
    // 没有 IntersectionObserver（极老内核）就立刻加载，功能不能因此少一半
    if (!observer) { applyPendingIcon(card); return; }
    observer.observe(card);
  }

  function releaseIconCard(card) {
    if (iconObserver) iconObserver.unobserve(card);
    card.__pendingIconSrc = '';
  }

  // 抽不出图标（文件已删 / shell 给不出）：退回兜底字符，别留一个破图。
  // 记下失败的地址，patchIconCard 就不会再为同一个地址重建 <img> 反复重试
  function onIconLoadError(card) {
    const item = card.__item;
    if (!item) return;
    card.__iconFailed = card.__iconSrc || card.__pendingIconSrc || '';
    card.__iconEl = null;
    card.__iconSrc = '';
    card.__pendingIconSrc = '';
    // 重新打一次补丁：模式不匹配会换成兜底字符节点，尺寸仍由 patchIconCard 统一写
    patchIconCard(card, item, card.__box, card.__list, card.__iconSize);
  }

  // ================= 图标卡 =================
  function createIconCard() {
    const card = document.createElement('div');
    card.className = 'icon-card';
    // 键盘可达：Tab 能聚焦，Enter / 空格打开，方向键在同格图标之间移动。
    // 聚焦即选中，这样 F2 重命名 / Delete 删除这些全局快捷键对键盘用户同样生效。
    card.tabIndex = 0;
    card.setAttribute('role', 'button');
    card.addEventListener('keydown', (e) => {
      const item = card.__item;
      const box = card.__box;
      if (!item || !box) return;
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        e.stopPropagation();
        if (item.is_dir && box.portalPath) {
          navigatePortalSubdir(box, item.path);
        } else if (invoke) {
          invoke('open_item', { path: item.path })
            .catch(err => showToast('打开失败：' + (err && err.message ? err.message : err)));
        }
        return;
      }
      if (e.key === 'ArrowRight' || e.key === 'ArrowDown' || e.key === 'ArrowLeft' || e.key === 'ArrowUp') {
        e.preventDefault();
        const scope = card.parentElement;
        if (!scope) return;
        const cards = Array.from(scope.querySelectorAll('.icon-card'));
        const idx = cards.indexOf(card);
        if (idx < 0 || cards.length < 2) return;
        const step = (e.key === 'ArrowRight' || e.key === 'ArrowDown') ? 1 : -1;
        const next = cards[(idx + step + cards.length) % cards.length];
        if (next) next.focus();
      }
    });
    card.addEventListener('focus', () => {
      const item = card.__item;
      if (!item || selectedPaths.has(item.path)) return;
      selectedPaths.clear();
      selectedPaths.add(item.path);
      updateSelectionVisuals();
    });
    card.addEventListener('mousedown', (e) => {
      if (e.button !== 0) return;
      e.stopPropagation();
      const item = card.__item;
      const box = card.__box;
      if (!item || !box) return;
      // 让窗口拿到键盘焦点，选中后的 Ctrl+C / F2 / Delete 才会生效
      if (invoke) invoke('focus_window').catch(() => {});
      startPointerIconDrag(e, item, box, card, card.__list);
    });

    card.addEventListener('dblclick', (e) => {
      e.stopPropagation();
      const item = card.__item;
      const box = card.__box;
      if (!item || !box) return;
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
      const item = card.__item;
      const box = card.__box;
      if (!item || !box) return;
      if (invoke) invoke('focus_window').catch(() => {});
      refreshClipboardFiles();
      if (!selectedPaths.has(item.path)) {
        selectedPaths.clear();
        selectedPaths.add(item.path);
        updateSelectionVisuals();
      }
      showContextMenu(e.clientX, e.clientY, item, box);
    });
    return card;
  }

  function patchIconCard(card, item, box, list, iconSize) {
    card.__item = item;
    card.__box = box;
    card.__list = list;
    card.__iconSize = iconSize;

    const selected = selectedPaths.has(item.path);
    if (card.classList.contains('selected') !== selected) card.classList.toggle('selected', selected);

    if (card.dataset.path !== item.path) card.dataset.path = item.path;
    if (card.dataset.name !== item.name) card.dataset.name = item.name;
    if (card.getAttribute('aria-label') !== item.name) card.setAttribute('aria-label', item.name);
    const isDir = item.is_dir ? '1' : '0';
    if (card.dataset.isDir !== isDir) card.dataset.isDir = isDir;
    if (card.dataset.boxId !== box.id) card.dataset.boxId = box.id;

    // 图标：有地址用 <img>，否则用兜底字符；只有类型变了才重建子节点。
    // 地址是 icon:// 协议，src 等进了视口才赋值（见 queueIconLoad）；
    // 加载失败过的地址不再重试，直接用兜底字符
    const wantImg = !!item.icon_data && card.__iconFailed !== item.icon_data;
    let iconEl = card.firstElementChild;
    const modeOk = !!iconEl
      && (wantImg ? iconEl.classList.contains('icon-img') : iconEl.classList.contains('icon-glyph'));
    if (!modeOk) {
      const next = document.createElement(wantImg ? 'img' : 'div');
      next.className = wantImg ? 'icon-img' : 'icon-glyph';
      if (wantImg) {
        next.alt = '';
        // 异步解码：几十个图标同时上屏时不阻塞主线程的首次绘制
        next.decoding = 'async';
        next.addEventListener('error', () => onIconLoadError(card));
        card.__iconEl = next;
        queueIconLoad(card, item.icon_data);
      } else {
        next.textContent = getFallbackGlyph(item);
        card.__iconSrc = '';
        card.__iconEl = null;
        releaseIconCard(card);
      }
      if (iconEl) card.replaceChild(next, iconEl);
      else card.appendChild(next);
      iconEl = next;
    } else if (wantImg) {
      if (card.__iconSrc !== item.icon_data && card.__pendingIconSrc !== item.icon_data) {
        queueIconLoad(card, item.icon_data);
      }
    } else {
      const glyph = getFallbackGlyph(item);
      if (iconEl.textContent !== glyph) iconEl.textContent = glyph;
    }

    // 尺寸必须走 CSSOM：Tauri 的 CSP 收紧后 innerHTML 里的 style 属性不会被应用，
    // 图标会退回图片原生尺寸 —— 这正是「预览小、保存后变大」的根源
    const sizePx = iconSize + 'px';
    setInlineStyle(iconEl, 'width', sizePx);
    setInlineStyle(iconEl, 'height', sizePx);
    if (iconEl.classList.contains('icon-glyph')) {
      setInlineStyle(iconEl, 'fontSize', Math.round(iconSize * 0.5) + 'px');
    }

    let nameEl = card.__nameEl;
    if (!nameEl || nameEl.parentNode !== card) {
      nameEl = card.querySelector('.icon-name');
      if (!nameEl) {
        nameEl = document.createElement('div');
        nameEl.className = 'icon-name';
        card.appendChild(nameEl);
      }
      card.__nameEl = nameEl;
    }
    if (nameEl.textContent !== item.name) nameEl.textContent = item.name;
  }

  // ================= 盒子骨架与事件（每个元素只绑一次） =================
  function ensureBoxSkeleton(el) {
    if (el.__skeleton) return;
    el.__skeleton = true;
    el.innerHTML = '<div class="fence-header"></div><div class="fence-body"></div>';
    const header = el.querySelector('.fence-header');
    const body = el.querySelector('.fence-body');
    el.__header = header;
    el.__body = body;

    // 追光高光：矩形只在进入盒子时量一次，盒子被挪动后作废（见 invalidateBoxRects），
    // 不再每帧 getBoundingClientRect —— 那会强制同步布局，鼠标一动就整屏重排
    let glintRaf = false;
    let glintAt = 0, glintX = -999, glintY = -999;
    el.addEventListener('mouseenter', () => { el.__rect = el.getBoundingClientRect(); });
    el.addEventListener('mousemove', (e) => {
      if (glintRaf || el.classList.contains('dragging')) return;
      // 中 / 低特效本来就是为了少画玻璃。追光每次改 --mx/--my 都会重绘整块
      // backdrop-filter，高刷屏上鼠标停在盒子里慢慢移动仍会拖一层影。
      if (document.body.classList.contains('fx-mid') || document.body.classList.contains('fx-low')) return;
      const cx = e.clientX, cy = e.clientY;
      // 高刷屏 + 高回报率鼠标每秒能推上百个 mousemove，每改一次 --mx/--my
      // 都要重绘整个盒子并重新模糊背景。限到约 25Hz、位移不足 3px 直接跳过。
      const now = performance.now();
      if (now - glintAt < 40) return;
      if (Math.abs(cx - glintX) < 3 && Math.abs(cy - glintY) < 3) return;
      glintAt = now;
      glintX = cx;
      glintY = cy;
      glintRaf = true;
      requestAnimationFrame(() => {
        const r = el.__rect || (el.__rect = el.getBoundingClientRect());
        el.style.setProperty('--mx', `${Math.round(cx - r.left)}px`);
        el.style.setProperty('--my', `${Math.round(cy - r.top)}px`);
        glintRaf = false;
      });
    });

    // 记住最近交互的格子：没有选中文件时按 F2 就重命名它
    el.addEventListener('mousedown', () => { if (el.__box) lastActiveBoxId = el.__box.id; }, true);

    body.addEventListener('scroll', () => {
      el.classList.toggle('scrolled', body.scrollTop > 4);
    }, { passive: true });

    // 盒内框选：只有文件盒子参与，功能格子里的输入框 / 按钮不能被框选抢走按下
    body.addEventListener('mousedown', (e) => {
      if (el.__headerKind !== 'files') return;
      startBoxLassoSelect(e, el.__box, body);
    });

    // 按实际像素宽度算列数，不依赖 CSS auto-fill 的隐式行为，
    // 保证盒子再窄也不会退化成单列（找东西不用长滚动）。
    // 返回是否真的算出来了：量不到宽度时由调用方回落到 CSS 的 auto-fill 兜底。
    const applyColumns = () => {
      if (el.__headerKind !== 'files') return false;
      if (!el.isConnected && !body.clientWidth) return false;
      const avail = body.clientWidth - 24; // 左右 padding 各 12px
      if (avail <= 0) return false;
      // 支持 DIY 面板拖动间距时实时预览（读元素上的 live 值，而不是渲染时的初始值）
      const gx = el.__gapXLive !== undefined ? el.__gapXLive : (el.__gapX || 0);
      const cw = el.__colWidthLive !== undefined ? el.__colWidthLive : (el.__colWidth || 60);
      let cols = Math.floor((avail + gx) / (cw + gx));
      cols = Math.max(1, Math.min(cols, 10));
      if (avail >= 150) cols = Math.max(cols, 2);
      body.style.gridTemplateColumns = `repeat(${cols}, minmax(0, 1fr))`;
      return true;
    };
    el.__applyColumns = applyColumns;

    // 标题栏右键 = 格子菜单（重命名 / 外观 / 锁定 / 关闭）。以前这里根本不弹菜单，
    // 只能绕到右上角 ⋯，改个名字要多点好几步。
    header.addEventListener('contextmenu', (e) => {
      if (e.target.closest('.hdr-btn, .portal-back-btn')) return;
      e.preventDefault();
      e.stopPropagation();
      const box = el.__box;
      if (!box) return;
      if (invoke) invoke('focus_window').catch(() => {});
      openBoxMenu(box, e.clientX, e.clientY);
    });

    // 双击标题栏：直接切换类名，保留 DOM 让弹簧高度与胶囊圆角过渡动画完整播放
    header.addEventListener('dblclick', (e) => {
      if (e.target.closest('.hdr-btn, .portal-back-btn')) return;
      e.stopPropagation();
      const box = el.__box;
      if (!box) return;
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
      // 展开 / 收起动画期间关掉毛玻璃：背景每帧重新采样是掉帧主因，动画结束再恢复
      el.classList.add('animating');
      clearTimeout(el.__animTimer);
      el.__animTimer = setTimeout(() => el.classList.remove('animating'), 380);
      if (box.collapsed) {
        el.style.height = '';
        // 展开时若被碰撞引擎挪了位，收起时回到展开前的原位，布局不会越挪越乱；
        // 展开期间被手动拖动过的话 preCollapse 已在拖拽结束时作废，就地收起。
        // 原位必须先确认没被别的盒子占掉：展开期间别人完全可能挪进那块空地，
        // 不检查就飞回去，收起后两个盒子会直接叠在一起。
        const pre = box.preCollapse;
        const preFree = pre && !box.edgeDock &&
          (box.x !== pre.x || box.y !== pre.y) &&
          !(boxCollisionEnabled && hasAnyOverlap(getBoxBounds(box, pre.x, pre.y), box.id, BOX_MARGIN));
        if (preFree) {
          const sx = box.x, sy = box.y;
          box.x = box.preCollapse.x;
          box.y = box.preCollapse.y;
          el.style.transform = `translate3d(${box.x}px, ${box.y}px, 0)`;
          el.__rect = null;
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
            el.__rect = null;
          }
          // 碰撞引擎在夹缝里找不到落点时会退回原位（等于放弃防重叠），
          // 这里再退一步做全屏空位搜索，实在没有才允许压住邻居。
          if (hasAnyOverlap(getBoxBounds(box), box.id, BOX_MARGIN)) {
            const spot = placeRectFree(box.w || 340, h, box.x, box.y, box.id);
            if (spot) {
              box.x = spot.x;
              box.y = spot.y;
              el.style.transform = `translate3d(${box.x}px, ${box.y}px, 0)`;
              el.__rect = null;
            }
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
      const box = el.__box;
      if (!box) return;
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

      // 对齐线：屏幕边、邻居的左右/上下缘，以及留出 BOX_MARGIN 的贴合线。
      // 中线单独记，用来把宽窄不同的盒子中心对齐。
      const otherEdgesX = [16, window.innerWidth - 16];
      const otherEdgesY = [16, window.innerHeight - 16];
      const otherCentersX = [];
      const otherCentersY = [];
      boxes.forEach(other => {
        if (other.id === box.id || other.edgeDock) return;
        const ob = getBoxBounds(other);
        otherEdgesX.push(ob.x, ob.x + ob.w, ob.x - BOX_MARGIN, ob.x + ob.w + BOX_MARGIN);
        otherEdgesY.push(ob.y, ob.y + ob.h, ob.y - BOX_MARGIN, ob.y + ob.h + BOX_MARGIN);
        otherCentersX.push(ob.x + ob.w / 2);
        otherCentersY.push(ob.y + ob.h / 2);
      });

      const guideV = document.getElementById('guide-v');
      const guideH = document.getElementById('guide-h');
      let holdSnapX = false;
      let holdSnapY = false;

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

        // 先吸到最近的一条边，再让防重叠只沿另一轴让开。
        // 旧逻辑是「列表里第一条够近的边」并且随后允许被碰撞推离这条线，
        // 上下叠着的胶囊经常差一截就对不齐。
        const snapX = pickSnap(nextX, curW, otherEdgesX, otherCentersX);
        const snapY = pickSnap(nextY, curH, otherEdgesY, otherCentersY);
        if (snapX) { nextX = snapX.pos; snappedV = snapX.guide; }
        if (snapY) { nextY = snapY.pos; snappedH = snapY.guide; }
        holdSnapX = !!snapX;
        holdSnapY = !!snapY;

        const resolved = resolveBoxCollision(box.id, nextX, nextY, curW, curH, curX, curY, {
          x: holdSnapX,
          y: holdSnapY
        });
        curX = resolved.x;
        curY = resolved.y;

        if (!rafPending) {
          rafPending = true;
          requestAnimationFrame(() => {
            el.style.transform = `translate3d(${curX}px, ${curY}px, 0)`;
            el.__rect = null;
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
        el.__rect = null;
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
        // 开了网格吸附：松手时对齐到 8px 网格。已经吸在邻居边上的轴不再挪，
        // 否则 8px 网格会把刚对齐的边再次错开。
        if (gridSnapEnabled) {
          if (!holdSnapX) box.x = snapToGrid(box.x);
          if (!holdSnapY) box.y = snapToGrid(box.y);
          el.style.transform = `translate3d(${box.x}px, ${box.y}px, 0)`;
        }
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

        // 最后一道保险：网格吸附与贴边定位都是直接算坐标、不走碰撞引擎，
        // 松手后统一再确认一次，仍有重合就挪到最近的空位。
        if (boxCollisionEnabled && !box.edgeDock) {
          const rect = { x: box.x, y: box.y, w: curW, h: curH };
          if (hasAnyOverlap(rect, box.id, BOX_MARGIN)) {
            const spot = placeRectFree(curW, curH, box.x, box.y, box.id);
            if (spot) {
              box.x = spot.x;
              box.y = spot.y;
              el.style.transform = `translate3d(${box.x}px, ${box.y}px, 0)`;
              el.__rect = null;
            }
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
      const box = el.__box;
      if (!box) return;
      const rect = el.getBoundingClientRect();
      if (e.clientX < rect.right - 18 || e.clientY < rect.bottom - 18) return;
      // 角落上的图标卡片优先走自己的拖拽/双击
      if (e.target.closest('.icon-card')) return;
      el.classList.add('dragging', 'resizing');
      el.__nativeResizing = true;
      if (invoke) invoke('set_interacting', { active: true });
      // CSS resize 松开鼠标的位置可能在元素之外，必须 document 级收尾，
      // 否则 interacting 永远为真 → 整个桌面被窗口挡住点不动
      const endResize = () => {
        document.removeEventListener('mouseup', endResize, true);
        window.removeEventListener('blur', endResize);
        if (el.isConnected) {
          el.classList.remove('dragging', 'resizing');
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
          el.classList.remove('resizing');
        }
        if (invoke) invoke('set_interacting', { active: false });
      };
      document.addEventListener('mouseup', endResize, true);
      window.addEventListener('blur', endResize);
    });
    el.addEventListener('mouseup', () => {
      const box = el.__box;
      if (!box) return;
      if (el.classList.contains('dragging')) {
        el.classList.remove('dragging', 'resizing');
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

    // CSS resize 手柄拖动不会触发我们的 mouseup，用 ResizeObserver 兜住中间帧与漏收的松手：
    // 只在本元素确实处于原生缩放过程中才回写（折叠/展开动画、程序改尺寸不参与），
    // 且回写必须经过 commitBoxSize 限幅，否则会把未校验尺寸写进状态造成重合。
    if (typeof ResizeObserver !== 'undefined') {
      let rafId = 0;
      const ro = new ResizeObserver(() => {
        const box = el.__box;
        if (!box || !el.__nativeResizing || box.collapsed) return;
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
      el.__ro = ro;
    }
  }

  // 文件盒子的标题栏：结构只建一次，之后逐项打补丁（DIY 面板会直接改这些节点）
  function buildFileHeader(el, box, displayTitle) {
    const header = el.__header;
    header.innerHTML = `
      <div class="fence-title">
        <span class="tint-dot"></span>
        <button class="portal-back-btn" title="返回上一级目录">‹ 返回</button>
        <span class="fence-emoji">${escHtml(box.icon || '📁')}</span>
        <span class="fence-title-text" title="${escHtml(displayTitle)}">${escHtml(displayTitle)}</span>
        <span class="portal-tag">[传送门]</span>
        <span class="fence-badge fence-badge-inline"></span>
      </div>
      <div class="fence-actions">
        <button class="hdr-btn btn-more" title="更多：排序 / 外观 / 锁定 / 关闭">⋯</button>
      </div>
    `;
    el.__emojiEl = header.querySelector('.fence-emoji');
    el.__titleEl = header.querySelector('.fence-title-text');
    el.__badgeEl = header.querySelector('.fence-badge');
    el.__tintDot = header.querySelector('.tint-dot');
    el.__backBtn = header.querySelector('.portal-back-btn');
    el.__portalTag = header.querySelector('.portal-tag');
    el.__moreBtn = header.querySelector('.btn-more');
    // 内联 style 属性在收紧后的 CSP 下不生效，显示与尺寸一律走 CSSOM
    el.__backBtn.style.display = 'none';
    el.__portalTag.style.display = 'none';
    el.__portalTag.style.fontSize = '10px';
    el.__portalTag.style.opacity = '0.65';
    el.__portalTag.style.flexShrink = '0';

    el.__backBtn.addEventListener('mousedown', (e) => e.stopPropagation());
    el.__backBtn.addEventListener('click', (e) => {
      e.stopPropagation();
      const b = el.__box;
      if (b) navigatePortalBack(b);
    });
    el.__moreBtn.addEventListener('click', (e) => {
      e.stopPropagation();
      const box = el.__box;
      if (!box) return;
      const r = e.currentTarget.getBoundingClientRect();
      openBoxMenu(box, r.right - 210, r.bottom + 6);
    });
  }

  // 功能格子的标题栏：内容整体重建（组件渲染器会给徽标挂监听器，必须每次换新节点）
  function buildWidgetHeader(el, box) {
    const header = el.__header;
    header.innerHTML = `
      <div class="fence-title">
        <span class="tint-dot"></span>
        <span class="fence-emoji">${escHtml(box.icon || '🧩')}</span>
        <span class="fence-title-text" title="${escHtml(box.title)}">${escHtml(box.title)}</span>
        <span class="fence-badge fence-badge-inline">组件</span>
      </div>
      <div class="fence-actions">
        <button class="hdr-btn btn-more" title="更多：锁定 / 外观 / 关闭">⋯</button>
      </div>
    `;
    el.__emojiEl = header.querySelector('.fence-emoji');
    el.__titleEl = header.querySelector('.fence-title-text');
    el.__badgeEl = header.querySelector('.fence-badge');
    el.__tintDot = header.querySelector('.tint-dot');
    el.__backBtn = null;
    el.__portalTag = null;
    const moreBtn = header.querySelector('.btn-more');
    el.__moreBtn = moreBtn;
    moreBtn.classList.toggle('locked', !!box.locked);
    moreBtn.addEventListener('click', (e) => {
      e.stopPropagation();
      const cur = el.__box;
      if (!cur) return;
      const r = e.currentTarget.getBoundingClientRect();
      openBoxMenu(cur, r.right - 210, r.bottom + 6);
    });
  }

  function renderDesktop(filterText = '') {
    const stage = document.getElementById('desktop-stage');
    hideIconTip();
    wireIconTip(stage);

    const q = filterText.trim().toLowerCase();
    const allGroups = classifyDesktopItems(desktopItems);
    const filteredGroups = q
      ? classifyDesktopItems(desktopItems.filter(i => textMatches(i.name, q)))
      : allGroups;

    // 上一轮留下的盒子元素：按 id 复用，已经不存在的盒子在循环结束后整体移除
    const prevEls = new Map();
    Array.from(stage.children).forEach(node => {
      if (node.dataset && node.dataset.id) prevEls.set(node.dataset.id, node);
    });

    let slot = 0;
    boxes.forEach(box => {
      const wtype = box.widgetType || 'files';
      const isFileBox = wtype === 'files';
      let el = prevEls.get(box.id);
      if (el) prevEls.delete(box.id);
      if (!el) {
        el = document.createElement('div');
        el.className = 'fence-box';
        el.dataset.id = box.id;
      } else if (!el.classList.contains('fence-box')) {
        el.classList.add('fence-box');
      }
      // 事件回调统一从这里取最新数据，盒子对象被整体替换（导入配置 / 恢复默认）也不会闭包过期
      el.__box = box;
      el.__rect = null;
      ensureBoxSkeleton(el);

      const navStack = portalNavStack[box.id] || [];
      const inSubdir = !!(box.portalPath && navStack.length > 1);
      let displayTitle = box.title;
      if (inSubdir) {
        const curSub = navStack[navStack.length - 1];
        const segs = curSub.split('\\').filter(Boolean);
        displayTitle = segs[segs.length - 1] || box.title;
      }

      if (el.__headerKind !== wtype) {
        el.__headerKind = wtype;
        el.__cards = null;
        // 盒子类型变了（导入配置 / 恢复默认布局）：旧内容必须整体清掉，
        // 否则文件盒子会残留组件 DOM，组件格子也会带着 widget-body 的 flex 布局
        el.__body.innerHTML = '';
        el.__body.classList.remove('widget-body');
        if (isFileBox) buildFileHeader(el, box, displayTitle);
        else buildWidgetHeader(el, box);
      } else if (!isFileBox) {
        buildWidgetHeader(el, box);
      }

      const dockSide = box.edgeDock || '';
      if (el.__dockSide !== dockSide) {
        // 贴边状态切换必须一步到位：复用元素后 transform 会走 0.36s 过渡，
        // 抓取条和命中区会停在半路（旧版每次重建元素所以天然是瞬移）
        el.style.transition = 'none';
        el.__dockSide = dockSide;
        const restoreTransition = () => { if (el.style.transition === 'none') el.style.transition = ''; };
        requestAnimationFrame(restoreTransition);
        setTimeout(restoreTransition, 60);
      }
      el.classList.toggle('collapsed', !!box.collapsed);
      el.classList.toggle('locked', !!box.locked);
      el.classList.toggle('hide-labels', !!(box.hideLabels && isFileBox));
      el.classList.toggle('docked-left', dockSide === 'left');
      el.classList.toggle('docked-right', dockSide === 'right');
      el.classList.toggle('dock-hidden', dockSide === 'left' || dockSide === 'right');

      setCustomProp(el, '--dock-y', `${box.y}px`);
      setInlineStyle(el, 'transform', `translate3d(${box.x}px, ${box.y}px, 0)`);
      setInlineStyle(el, 'width', (box.w || 340) + 'px');
      if (!box.collapsed) setInlineStyle(el, 'height', (box.h || 300) + 'px');
      setInlineStyle(el, 'background', hexToRgba(box.color || DEFAULT_GLASS_COLOR, box.opacity ?? DEFAULT_GLASS_OPACITY));
      setInlineStyle(el, 'borderRadius', (box.radius ?? 18) + 'px');

      // 品牌色圆点走 CSSOM：颜色来自用户可选 / 可导入的配置，
      // 拼进 innerHTML 的 style 属性会有注入风险，且会被 CSP 内联样式策略影响
      const isDefaultColor = !box.color || box.color.toLowerCase() === DEFAULT_GLASS_COLOR;
      const dotColor = isDefaultColor ? '#38bdf8' : box.color;
      if (el.__tintDot) {
        setInlineStyle(el.__tintDot, 'background', dotColor);
        setInlineStyle(el.__tintDot, 'color', dotColor);
        setInlineStyle(el.__tintDot, 'filter', 'brightness(1.35)');
      }

      const body = el.__body;
      let fallbackCols = '';
      if (!isFileBox) {
        body.innerHTML = '';
        renderWidgetContent(box, el, body, el.__badgeEl);
      } else {
        // 标题栏逐项打补丁（DIY 面板会直接改这些节点，必须能检测到外部改动）
        const emoji = box.icon || '📁';
        if (el.__emojiEl) {
          if (el.__emojiEl.textContent !== emoji) el.__emojiEl.textContent = emoji;
          setInlineStyle(el.__emojiEl, 'display', inSubdir ? 'none' : '');
        }
        if (el.__backBtn) setInlineStyle(el.__backBtn, 'display', inSubdir ? '' : 'none');
        if (el.__portalTag) setInlineStyle(el.__portalTag, 'display', box.portalPath && !inSubdir ? '' : 'none');
        if (el.__titleEl) {
          if (el.__titleEl.textContent !== displayTitle) el.__titleEl.textContent = displayTitle;
          if (el.__titleEl.title !== displayTitle) el.__titleEl.title = displayTitle;
        }
        if (el.__moreBtn) el.__moreBtn.classList.toggle('locked', !!box.locked);

        let rawList = [];
        let totalCount = 0;
        if (box.portalPath) {
          const raw = portalCache[box.id] || [];
          totalCount = raw.length;
          rawList = q ? raw.filter(i => textMatches(i.name, q)) : raw;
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
        const colWidth = iconSize + padAdd;
        const badgeText = q ? `${list.length} / ${totalCount}` : `${totalCount}`;
        if (el.__badgeEl && el.__badgeEl.textContent !== badgeText) el.__badgeEl.textContent = badgeText;

        el.__gapX = gapX;
        el.__colWidth = colWidth;
        fallbackCols = `repeat(auto-fill, minmax(min(${colWidth}px, calc(50% - ${gapX}px)), 1fr))`;
        setInlineStyle(body, 'columnGap', gapX + 'px');
        setInlineStyle(body, 'rowGap', gapY + 'px');

        // 图标卡按 path 复用：只新建 / 移除真正变化的卡片，顺序变了才移动节点
        const prevCards = el.__cards || new Map();
        const nextCards = new Map();
        let cursor = body.firstElementChild;
        list.forEach(item => {
          let card = prevCards.get(item.path);
          if (card) prevCards.delete(item.path);
          else card = createIconCard();
          patchIconCard(card, item, box, list, iconSize);
          nextCards.set(item.path, card);
          if (card === cursor) {
            cursor = cursor.nextElementSibling;
          } else {
            body.insertBefore(card, cursor);
          }
        });
        prevCards.forEach(card => { releaseIconCard(card); card.remove(); });
        el.__cards = nextCards;
      }

      // 保持 DOM 顺序与 boxes 一致；已经就位的元素不移动（移动会重置盒内滚动位置）
      const cur = stage.children[slot];
      if (cur !== el) stage.insertBefore(el, cur || null);
      slot++;

      // 按实际像素宽度算列数，不依赖 CSS auto-fill 的隐式行为，
      // 保证盒子再窄也不会退化成单列（找东西不用长滚动）
      if (isFileBox) {
        const applied = el.__applyColumns ? el.__applyColumns() : false;
        if (!applied && fallbackCols) body.style.gridTemplateColumns = fallbackCols;
      }
    });

    prevEls.forEach(node => {
      if (node.__ro) { try { node.__ro.disconnect(); } catch (_) {} }
      node.remove();
    });

    decorateDockedBoxes();
    requestAnimationFrame(syncHitRects);
    // 有贴边盒子时，等 transform 过渡跑完再同步一次命中区
    if (boxes.some(b => b.edgeDock)) setTimeout(syncHitRects, 320);
  }
