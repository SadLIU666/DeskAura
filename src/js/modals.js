// DeskAura 前端 系统弹窗、DIY 外观面板与实时预览、功能格子开关
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

  const overlay = document.getElementById('modal-overlay');
  const diyModal = document.getElementById('diy-modal');
  const sysModal = document.getElementById('sys-modal');
  const renameModal = document.getElementById('rename-modal');
  const boxRenameModal = document.getElementById('box-rename-modal');
  const confirmModal = document.getElementById('confirm-modal');
  const customColorPicker = document.getElementById('diy-custom-color');
  let selectedColor = DEFAULT_GLASS_COLOR;
  let selectedIconSize = 44;
  let selectedDensity = 'normal';
  // 图标间距（可调，左右 = 列间距 / 上下 = 行间距）
  const GAP_PRESETS = { compact: { x: 44, y: 14 }, normal: { x: 63, y: 19 }, spacious: { x: 80, y: 26 } };
  let selectedGapX = GAP_PRESETS.normal.x;
  let selectedGapY = GAP_PRESETS.normal.y;
  // DIY 面板里拖动间距会即时预览，取消时用它还原（避免取消后视觉已变、数据没存）
  let gapBackup = null;
  // 打开 DIY 时对盒子做完整快照：预览会直接改盒子数据，取消要能一键还原
  let diyBackup = null;

  // 打开弹窗前是否已在顶层呼出（peek）状态：是的话弹窗关闭时不能把窗口压回桌面层
  let modalPeekRestore = false;

  function showModalPanel(panel) {
    modalOpen = true;
    modalPeekRestore = isPeeking;
    if (invoke) {
      // 这两步决定弹窗「看得见、点得动」，失败绝不能静默：
      // set_interacting 失败 → 整窗继续按命中矩形穿透，面板上的按钮一个都点不到；
      // set_modal_foreground 失败 → 主窗口还贴在桌面层，面板被前台软件窗口整个盖住。
      // 两种情况的观感都是「点了彻底删除没反应」，所以必须说出原因。
      invoke('set_interacting', { active: true })
        .catch(() => showToast('弹窗交互通道异常：面板可能点不动，请重启 DeskAura'));
      // 主窗口平时贴在桌面层，弹窗画在它里面会被任何前台软件窗口盖住：
      // 弹窗期间整窗临时置顶，关闭时还原（peek 模式下本来就置顶，无需动作）
      if (!isPeeking && !window.__DESKAURA_PREVIEW__) {
        invoke('set_modal_foreground', { enable: true })
          .catch(() => showToast('弹窗无法置顶：面板可能被其它窗口挡住'));
      }
    }
    diyModal.style.display = panel === 'diy' ? 'flex' : 'none';
    sysModal.style.display = panel === 'sys' ? 'flex' : 'none';
    renameModal.style.display = panel === 'rename' ? 'flex' : 'none';
    boxRenameModal.style.display = panel === 'boxrename' ? 'flex' : 'none';
    confirmModal.style.display = panel === 'confirm' ? 'flex' : 'none';
    // 编辑已有盒子时进入「真预览」模式：面板居中、遮罩完全透明，
    // 桌面上那个盒子在原位置、原亮度下被实时调整，所见即保存后的样子。
    const previewing = panel === 'diy' && !!editingBoxId;
    overlay.classList.toggle('preview-mode', previewing);
    overlay.classList.remove('pv-left');
    document.querySelectorAll('.fence-box.diy-editing').forEach(n => n.classList.remove('diy-editing'));
    if (previewing) {
      const node = document.querySelector(`.fence-box[data-id="${editingBoxId}"]`);
      if (node) node.classList.add('diy-editing');
    }
    overlay.classList.add('open');
    if (invoke) requestAnimationFrame(() => invoke('focus_window'));
  }

  function closeModal() {
    modalOpen = false;
    // 确认框还开着就被 ESC / 点空白关掉时，按「取消」处理，避免调用方一直等 Promise
    if (typeof confirmResolve === 'function') {
      const r = confirmResolve;
      confirmResolve = null;
      r(false);
    }
    overlay.classList.remove('open', 'preview-mode', 'pv-left');
    document.querySelectorAll('.fence-box.diy-editing').forEach(n => n.classList.remove('diy-editing'));
    if (invoke) {
      invoke('set_interacting', { active: false });
      // 弹窗期间窗口是临时置顶的，关闭时还原贴底（打开前已在 peek 模式则不动）
      if (!modalPeekRestore) invoke('set_modal_foreground', { enable: false }).catch(() => {});
    }
    modalPeekRestore = false;
    syncHitRects();
  }

  // ===== 通用确认框（目前用于「彻底删除」）=====
  // Promise 化：调用方 await openConfirm({...}) 得到 true/false；
  // ESC、点空白、点取消都算 false，closeModal 里统一兜底 resolve，避免调用方卡住
  let confirmResolve = null;
  function openConfirm(opts) {
    const o = opts || {};
    return new Promise((resolve) => {
      confirmResolve = resolve;
      document.getElementById('confirm-title').textContent = o.title || '确认操作';
      // 一律用 textContent：文件名里的 < > & 不会被当标签解析
      document.getElementById('confirm-body').textContent = o.body || '';
      const ok = document.getElementById('btn-confirm-ok');
      ok.textContent = o.okLabel || '删除';
      ok.className = 'btn-solid ' + (o.danger === false ? 'btn-save' : 'btn-danger');
      showModalPanel('confirm');
      // 默认把焦点给「取消」：回车/空格误按的成本远低于误删
      setTimeout(() => { try { document.getElementById('btn-confirm-cancel').focus(); } catch (_) {} }, 40);
    });
  }
  function finishConfirm(value) {
    const r = confirmResolve;
    confirmResolve = null;
    closeModal();
    if (r) r(value);
  }
  document.getElementById('btn-confirm-cancel').addEventListener('click', () => finishConfirm(false));
  document.getElementById('btn-confirm-ok').addEventListener('click', () => finishConfirm(true));

  // 点遮罩空白处：必须按「此刻到底开着哪个弹窗」分派，绝不能让别的弹窗的收尾逻辑接手。
  // 之前确认框（彻底删除）也走到最后的 cancelDiy()：closeModal() 把挂起的
  // confirmResolve 兜底成 false，deletePathsPermanently 直接 return —— 既不删也没任何提示，
  // 表现就是「点彻底删除没反应」；DIY 快照没清干净时还会顺带把盒子数据整体还原。
  overlay.addEventListener('mousedown', (e) => {
    if (e.target !== overlay) return;
    if (confirmModal.style.display === 'flex') { finishConfirm(false); return; }
    if (boxRenameModal.style.display === 'flex') { closeBoxRename(); return; }
    if (renameModal.style.display === 'flex') { closeModal(); return; }
    if (sysModal.style.display === 'flex') { closeModal(); return; }
    if (diyModal.style.display !== 'flex') { closeModal(); return; }
    // 编辑已有盒子时进入「真预览」模式：遮罩完全透明，用户看不见它。以前点一下桌面空白处（其实点在遮罩上）
    // 就会静默 cancelDiy() 把刚调好的外观整体回滚 —— 表现为「图标尺寸改小了，关掉面板又变回去」。
    // 编辑已有盒子时，这个「点外面收起面板」的意图一律当作应用并保存（等价于点「保存」）；
    // 想丢弃改动请用明确的「取消」按钮或 ESC。
    if (overlay.classList.contains('preview-mode')) {
      const saveBtn = document.getElementById('btn-diy-save');
      if (saveBtn) saveBtn.click();
      return;
    }
    // 新建盒子时点空白处只是丢弃草稿，不会凭空多建一个盒子
    cancelDiy();
  });

  // 取消 DIY：把实时预览改过的盒子数据整体还原，再重绘桌面。
  // 点遮罩、点取消、按 ESC 都走这里，保证「取消 = 完全没改过」。
  function cancelDiy() {
    if (editingBoxId && diyBackup) {
      const i = boxes.findIndex(b => b.id === editingBoxId);
      if (i >= 0) boxes[i] = JSON.parse(JSON.stringify(diyBackup));
    }
    diyBackup = null;
    gapBackup = null;
    editingBoxId = null;
    closeModal();
    renderDesktop();
  }

  function renderSwatches() {
    const wrap = document.getElementById('diy-swatches');
    wrap.innerHTML = '';
    PRESET_COLORS.forEach(item => {
      const s = document.createElement('div');
      s.className = 'swatch' + (item.hex.toLowerCase() === selectedColor.toLowerCase() ? ' active' : '');
      s.style.background = item.hex;
      s.title = item.label;
      s.addEventListener('click', () => { selectedColor = item.hex; customColorPicker.value = item.hex; renderSwatches(); previewAppearance(); });
      wrap.appendChild(s);
    });
  }

  customColorPicker.addEventListener('input', (e) => { selectedColor = e.target.value; renderSwatches(); previewAppearance(); });
  document.getElementById('btn-reset-color').addEventListener('click', () => {
    selectedColor = DEFAULT_GLASS_COLOR; customColorPicker.value = DEFAULT_GLASS_COLOR;
    document.getElementById('diy-opacity').value = 50; document.getElementById('val-opacity').textContent = '50%'; renderSwatches();
    previewAppearance();
  });

  // ===== DIY 全项实时预览 =====
  // 颜色 / 不透明度 / 圆角 / 极简模式 / 名称图标都不再是「只改数字」：
  // 同时更新面板顶部预览卡片，以及桌面上正在编辑的那个真实盒子。
  // 预览直接写 box 字段，保存时走同一份数据，因此「所见即所得」。
  function previewAppearance() {
    const opInput = document.getElementById('diy-opacity');
    const radInput = document.getElementById('diy-radius');
    const opacity = (parseInt(opInput.value, 10) || 50) / 100;
    const radius = parseInt(radInput.value, 10) || 0;
    const title = document.getElementById('diy-name').value.trim() || '自定义盒子';
    const icon = document.getElementById('diy-icon').value.trim() || '📦';
    const hideLabels = document.getElementById('diy-hidelabels').checked;
    const bg = hexToRgba(selectedColor, opacity);

    const pv = document.getElementById('diy-preview-box');
    if (pv) {
      pv.style.background = bg;
      pv.style.borderRadius = radius + 'px';
      const pi = pv.querySelector('.pv-icon'); if (pi) pi.textContent = icon;
      const pt = pv.querySelector('.pv-title'); if (pt) pt.textContent = title;
      const pdot = pv.querySelector('.tint-dot');
      if (pdot) { pdot.style.background = dotColorFor(selectedColor); pdot.style.color = dotColorFor(selectedColor); }
      pv.classList.toggle('hide-labels', hideLabels);
    }

    if (!editingBoxId) return;
    const box = boxes.find(b => b.id === editingBoxId);
    if (box) {
      box.color = selectedColor;
      box.opacity = opacity;
      box.radius = radius;
      box.title = title;
      box.icon = icon;
      box.hideLabels = hideLabels;
    }
    const el = document.querySelector(`.fence-box[data-id="${editingBoxId}"]`);
    if (!el) return;
    el.style.background = bg;
    el.style.borderRadius = radius + 'px';
    el.classList.toggle('hide-labels', hideLabels);
    const ft = el.querySelector('.fence-title-text'); if (ft) ft.textContent = title;
    const fe = el.querySelector('.fence-emoji'); if (fe) fe.textContent = icon;
    const dot = el.querySelector('.tint-dot');
    if (dot) { dot.style.background = selectedColor; dot.style.color = selectedColor; }
  }
  ['diy-name', 'diy-icon'].forEach(id => {
    const inp = document.getElementById(id);
    if (inp) inp.addEventListener('input', previewAppearance);
  });
  document.getElementById('diy-hidelabels').addEventListener('change', previewAppearance);

  // 预览卡片里的图标：条数 / 名称 / 图标都跟着真实盒子走，布局公式与 renderDesktop 完全一致
  const PV_GLYPHS = ['🖼️', '📄', '📁', '🎵', '🎬', '📦'];
  function dotColorFor(color) {
    return (!color || String(color).toLowerCase() === DEFAULT_GLASS_COLOR) ? '#38bdf8' : color;
  }
  function previewCardItems() {
    const box = editingBoxId ? boxes.find(b => b.id === editingBoxId) : null;
    if (!box || (box.widgetType && box.widgetType !== 'files')) return [];
    if (box.portalPath) return portalCache[box.id] || [];
    return classifyDesktopItems(desktopItems)[box.id] || [];
  }
  function renderPreviewCard() {
    const pv = document.getElementById('diy-preview-box');
    if (!pv) return;
    const body = pv.querySelector('.fence-body');
    if (!body) return;
    const padAdd = selectedDensity === 'compact' ? 12 : selectedDensity === 'spacious' ? 28 : 18;
    const colW = selectedIconSize + padAdd;
    const gapX = selectedGapX, gapY = selectedGapY;
    body.style.columnGap = gapX + 'px';
    body.style.rowGap = gapY + 'px';
    const avail = Math.max(0, body.clientWidth - 24);   // 与真实盒子一样：左右 padding 各 12px
    let cols = avail > 0 ? Math.floor((avail + gapX) / (colW + gapX)) : 3;
    cols = Math.max(1, Math.min(cols, 8));
    body.style.gridTemplateColumns = `repeat(${cols}, minmax(0, 1fr))`;

    const items = previewCardItems();
    // 最多铺两行：卡片高度是自适应的，两行永远完整显示，不会被切在半截
    const count = Math.min(Math.max(items.length, 3), Math.max(3, cols * 2));
    body.innerHTML = '';
    for (let i = 0; i < count; i++) {
      const it = items[i];
      const card = document.createElement('div');
      card.className = 'icon-card';
      const label = it ? it.name : ['示例图片', '示例文档', '示例文件夹'][i % 3];
      card.innerHTML = (it && it.icon_data)
        ? `<img class="icon-img" style="width:${selectedIconSize}px;height:${selectedIconSize}px;" src="${it.icon_data}" alt="" />`
        : `<div class="icon-glyph" style="width:${selectedIconSize}px;height:${selectedIconSize}px;font-size:${Math.round(selectedIconSize * 0.5)}px;">${PV_GLYPHS[i % PV_GLYPHS.length]}</div>`;
      const pvIcon = card.firstElementChild;
      if (pvIcon) {
        pvIcon.style.width = selectedIconSize + 'px';
        pvIcon.style.height = selectedIconSize + 'px';
        if (pvIcon.classList.contains('icon-glyph')) pvIcon.style.fontSize = Math.round(selectedIconSize * 0.5) + 'px';
      }
      const nm = document.createElement('div');
      nm.className = 'icon-name';
      nm.textContent = label;
      card.appendChild(nm);
      body.appendChild(card);
    }
    const cnt = document.getElementById('pv-count');
    if (cnt) cnt.textContent = String(items.length || count);
    pv.classList.toggle('hide-labels', document.getElementById('diy-hidelabels').checked);
  }
  // 图标尺寸滑杆：拖动即时预览，保存后与预览完全一致
  const iconsizeSlider = document.getElementById('diy-iconsize');
  const valIconSize = document.getElementById('val-iconsize');
  if (iconsizeSlider) {
    iconsizeSlider.addEventListener('input', () => {
      selectedIconSize = parseInt(iconsizeSlider.value) || 44;
      if (valIconSize) valIconSize.textContent = selectedIconSize + 'px';
      previewIconSize();
    });
  }

  // 图标尺寸即时预览：改的是盒子真实 iconSize 与列宽，和保存后渲染用同一套公式
  function previewIconSize() {
    // 先把面板里的迷你盒子刷到位（新建盒子也要跟手），再动桌面上的真实盒子
    renderPreviewCard();
    if (!editingBoxId) return;
    const box = boxes.find(b => b.id === editingBoxId);
    if (box) box.iconSize = selectedIconSize;
    const el = document.querySelector(`.fence-box[data-id="${editingBoxId}"]`);
    if (!el) return;
    el.querySelectorAll('.icon-img, .icon-glyph').forEach(n => {
      n.style.width = selectedIconSize + 'px';
      n.style.height = selectedIconSize + 'px';
      if (n.classList.contains('icon-glyph')) n.style.fontSize = Math.round(selectedIconSize * 0.5) + 'px';
    });
    // 密度用面板当前选中的 selectedDensity，与保存后 renderDesktop 完全一致
    const padAdd = selectedDensity === 'compact' ? 12 : selectedDensity === 'spacious' ? 28 : 18;
    el.__colWidthLive = selectedIconSize + padAdd;
    if (typeof el.__applyColumns === 'function') el.__applyColumns();
  }
  document.querySelectorAll('#diy-density .seg-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      selectedDensity = btn.dataset.density;
      document.querySelectorAll('#diy-density .seg-btn').forEach(b => b.classList.remove('active'));
      btn.classList.add('active');
      // 切换密度时把间距带到位，之后还能用间距滑杆微调
      const p = GAP_PRESETS[selectedDensity] || GAP_PRESETS.normal;
      setGapValues(p.x, p.y);
      // 同步盒子的密度，保证图标列宽(依赖密度)预览与保存一致
      const box = boxes.find(b => b.id === editingBoxId);
      if (box) box.density = selectedDensity;
      previewGaps();
      previewIconSize();
    });
  });

  function setGapValues(x, y) {
    selectedGapX = Math.max(0, Math.min(96, Math.round(x)));
    selectedGapY = Math.max(0, Math.min(110, Math.round(y)));
    const sx = document.getElementById('diy-gapx');
    const sy = document.getElementById('diy-gapy');
    if (sx) sx.value = selectedGapX;
    if (sy) sy.value = selectedGapY;
    document.getElementById('val-gapx').textContent = selectedGapX + 'px';
    document.getElementById('val-gapy').textContent = selectedGapY + 'px';
  }

  function previewGaps() {
    renderPreviewCard();
    if (!editingBoxId) return;
    const box = boxes.find(b => b.id === editingBoxId);
    if (box) { box.gapX = selectedGapX; box.gapY = selectedGapY; }
    const el = document.querySelector(`.fence-box[data-id="${editingBoxId}"]`);
    if (!el) return;
    const body = el.querySelector('.fence-body');
    if (!body) return;
    body.style.columnGap = selectedGapX + 'px';
    body.style.rowGap = selectedGapY + 'px';
    el.__gapXLive = selectedGapX;
    if (typeof el.__applyColumns === 'function') el.__applyColumns();
  }

  ['diy-gapx', 'diy-gapy'].forEach(id => {
    const input = document.getElementById(id);
    if (!input) return;
    input.addEventListener('input', (e) => {
      if (id === 'diy-gapx') { selectedGapX = parseInt(e.target.value) || 0; document.getElementById('val-gapx').textContent = selectedGapX + 'px'; }
      else { selectedGapY = parseInt(e.target.value) || 0; document.getElementById('val-gapy').textContent = selectedGapY + 'px'; }
      previewGaps();
    });
  });
  document.querySelectorAll('#glass-preset-group .seg-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      applyGlassPreset(btn.dataset.glass);
      saveState();
      showToast('已切换液态玻璃质感：' + btn.textContent.trim());
    });
  });
  document.getElementById('diy-opacity').addEventListener('input', (e) => { document.getElementById('val-opacity').textContent = e.target.value + '%'; previewAppearance(); });
  document.getElementById('diy-radius').addEventListener('input', (e) => { document.getElementById('val-radius').textContent = e.target.value + 'px'; previewAppearance(); });

  // ===== 功能格子：设置页与内置弹窗共用的增删入口 =====
  const WIDGET_TYPES = ['clipboard', 'todo', 'note', 'weather'];
  function widgetState() {
    const s = {};
    WIDGET_TYPES.forEach(wt => { s[wt] = boxes.some(b => b.widgetType === wt); });
    return s;
  }
  function emitWidgetState() {
    const ev = window.__TAURI__?.event;
    if (!ev || typeof ev.emit !== 'function') return;
    const p = ev.emit('widgets-state', { enabled: widgetState() });
    if (p && typeof p.catch === 'function') p.catch(() => {});
  }
  function setWidgetEnabled(wt, enable) {
    const idx = boxes.findIndex(b => b.widgetType === wt);
    if (!enable) {
      if (idx < 0) return;
      const removed = boxes.splice(idx, 1)[0];
      saveState();
      syncClipboardBackendState();
      updateWidgetToggleCards();
      renderDesktop(document.getElementById('search-input').value);
      showToast(`已移除「${removed.title}」格子`);
    } else {
      if (idx >= 0) return;
      const preset = WIDGET_PRESETS[wt];
      if (!preset) return;
      const prefX = Math.max(40, window.innerWidth - preset.w - 48);
      const prefY = 68 + (boxes.filter(b => b.widgetType && b.widgetType !== 'files').length * 44);
      const freeSpot = findFreeSpotForBox(preset.w, preset.h, prefX, prefY);
      boxes.push({
        ...preset,
        x: freeSpot.x,
        y: freeSpot.y,
        color: DEFAULT_GLASS_COLOR,
        opacity: DEFAULT_GLASS_OPACITY,
        radius: 18,
        locked: false,
        collapsed: false,
        edgeDock: ''
      });
      // 同新建文件格子：位置只是「重叠最小」时，统一再解一次
      deoverlapAllBoxes();
      saveState();
      syncClipboardBackendState();
      updateWidgetToggleCards();
      renderDesktop(document.getElementById('search-input').value);
      showToast(`已添加「${preset.title}」格子`);
    }
    emitWidgetState();
  }
  function updateWidgetToggleCards() {
    const s = widgetState();
    document.querySelectorAll('#widget-toggles .widget-toggle-card').forEach(card => {
      card.classList.toggle('active', !!s[card.dataset.wtype]);
    });
  }
  document.querySelectorAll('#widget-toggles .widget-toggle-card').forEach(card => {
    card.addEventListener('click', () => {
      const wt = card.dataset.wtype;
      setWidgetEnabled(wt, !boxes.some(b => b.widgetType === wt));
    });
  });
  // 设置页的「添加 / 删除」按钮通过全局事件驱动主窗口增删格子
  listen('widget-toggle', (ev) => {
    const p = ev.payload || {};
    if (WIDGET_TYPES.includes(p.wtype)) setWidgetEnabled(p.wtype, !!p.enable);
  });
  listen('widgets-state-request', () => emitWidgetState());

  function updatePortalLabelUI() {
    const lbl = document.getElementById('portal-path-label');
    const clr = document.getElementById('btn-clear-portal');
    if (pickedPortalPath) {
      lbl.textContent = '已映射目录：' + pickedPortalPath;
      lbl.style.display = 'block';
      clr.style.display = 'inline-block';
    } else {
      lbl.style.display = 'none';
      clr.style.display = 'none';
    }
  }

  document.getElementById('btn-pick-portal').addEventListener('click', async () => {
    if (!invoke) return;
    const folder = await invoke('pick_folder');
    if (folder) {
      pickedPortalPath = folder;
      updatePortalLabelUI();
      if (!document.getElementById('diy-name').value) {
        const parts = folder.split('\\');
        document.getElementById('diy-name').value = parts[parts.length - 1] || '文件夹';
        document.getElementById('diy-icon').value = '📂';
      }
    }
  });

  document.getElementById('btn-clear-portal').addEventListener('click', () => {
    pickedPortalPath = '';
    updatePortalLabelUI();
  });

  function openDiyModal(box = null) {
    editingBoxId = box ? box.id : null;
    diyBackup = box ? JSON.parse(JSON.stringify(box)) : null;
    gapBackup = box ? { x: box.gapX, y: box.gapY, iconSize: box.iconSize } : null;
    const isFileBox = !box || !box.widgetType || box.widgetType === 'files';
    document.getElementById('portal-row').style.display = isFileBox ? 'flex' : 'none';
    document.getElementById('diy-files-only-wrap').style.display = isFileBox ? 'flex' : 'none';

    pickedPortalPath = box?.portalPath || '';
    document.getElementById('modal-title').textContent = box ? `🎨 DIY 设置：${box.title}` : '＋ 新建分类盒子';
    document.getElementById('diy-icon').value = box?.icon || '📦';
    document.getElementById('diy-name').value = box?.title || '';
    document.getElementById('diy-exts').value = box?.exts ? box.exts.join(', ') : '';
    updatePortalLabelUI();
    selectedColor = box?.color || DEFAULT_GLASS_COLOR;
    customColorPicker.value = selectedColor;
    renderSwatches();
    const op = Math.round((box?.opacity ?? DEFAULT_GLASS_OPACITY) * 100);
    document.getElementById('diy-opacity').value = op; document.getElementById('val-opacity').textContent = op + '%';
    const rad = box?.radius ?? 18;
    document.getElementById('diy-radius').value = rad; document.getElementById('val-radius').textContent = rad + 'px';
    selectedIconSize = Math.max(24, Math.min(80, Number(box?.iconSize) || 44));
    const iconsizeSliderEl = document.getElementById('diy-iconsize');
    if (iconsizeSliderEl) iconsizeSliderEl.value = selectedIconSize;
    const valIconSizeEl = document.getElementById('val-iconsize');
    if (valIconSizeEl) valIconSizeEl.textContent = selectedIconSize + 'px';
    selectedDensity = box?.density || 'normal';
    document.querySelectorAll('#diy-density .seg-btn').forEach(b => b.classList.toggle('active', b.dataset.density === selectedDensity));
    const gapPreset = GAP_PRESETS[selectedDensity] || GAP_PRESETS.normal;
    setGapValues(
      (box && box.gapX !== undefined && box.gapX !== null) ? box.gapX : gapPreset.x,
      (box && box.gapY !== undefined && box.gapY !== null) ? box.gapY : gapPreset.y
    );
    document.getElementById('diy-hidelabels').checked = !!box?.hideLabels;
    document.getElementById('diy-edgedock').checked = !!box?.edgeDock;
    document.getElementById('btn-diy-delete').style.display = (box && boxes.length > 1) ? 'block' : 'none';
    showModalPanel('diy');
    previewAppearance();
    renderPreviewCard();
  }

  let cachedAutostart = localStorage.getItem('deskaura_autostart') === '1';
  function openSysModal() {
    const chkAuto = document.getElementById('chk-autostart');
    chkAuto.checked = cachedAutostart;
    document.getElementById('chk-hide-desk-icons').checked = hideNativeDeskIcons;
    document.getElementById('chk-auto-pill').checked = autoCollapsePill;
    applyGlassPreset(glassPreset);
    updateWidgetToggleCards();
    showModalPanel('sys');
    if (invoke) {
      invoke('get_autostart').then(val => {
        cachedAutostart = !!val;
        localStorage.setItem('deskaura_autostart', cachedAutostart ? '1' : '0');
        chkAuto.checked = cachedAutostart;
      }).catch(() => {});
    }
  }

  function openRenameModal(item) {
    renamingTarget = item;
    const inp = document.getElementById('rename-input');
    inp.value = item.name;
    showModalPanel('rename');
    setTimeout(() => { inp.focus(); inp.select(); }, 30);
  }

  document.getElementById('btn-diy-cancel').addEventListener('click', cancelDiy);
  document.getElementById('btn-sys-close').addEventListener('click', closeModal);
  document.getElementById('btn-rename-cancel').addEventListener('click', closeModal);

  async function submitRename() {
    if (!renamingTarget || !invoke) return;
    const val = document.getElementById('rename-input').value.trim();
    if (!val || val === renamingTarget.name) { closeModal(); return; }
    try {
      const oldPath = renamingTarget.path;
      const newPath = await invoke('rename_item', { srcPath: oldPath, newName: val });
      if (manualMap[oldPath]) { manualMap[newPath] = manualMap[oldPath]; delete manualMap[oldPath]; saveState(); }
      closeModal();
      await init();
      showToast('已重命名为：' + val);
    } catch (e) { showToast('重命名失败：' + e); }
  }
  document.getElementById('btn-rename-confirm').addEventListener('click', submitRename);
  document.getElementById('rename-input').addEventListener('keydown', (e) => { if (e.key === 'Enter') submitRename(); });

  // ===================== 重命名已创建的格子 =====================
  // 之前只能进「外观设置」再滚到名称输入框，入口太深；这里给一个独立小窗，
  // 从格子右上角 ⋯ 菜单 / 格子标题右键直接进。
