// DeskAura 设置页脚本（由 settings.html 内联脚本抽离，便于纳入 lint 与测试）
//
// 依赖：js/modules.js（declareModule 登记表）。

declareModule('settings', ['modules']);
// Tauri v2 里 invoke 在 window.__TAURI__.core 下（v1 才是顶层），
// 之前直接解构顶层导致设置页所有 invoke 都是 undefined：
// 快捷键读写、开机自启、隐藏原图标、剪贴板监听等全部静默失效
const __T = window.__TAURI__ || {};
const invoke = (__T.core && __T.core.invoke) || __T.invoke || null;
const listen = (__T.event && __T.event.listen) || __T.listen || null;
const { getCurrentWindow } = window.__TAURI__?.window || {};

// ===== 标题栏 =====
const curWin = getCurrentWindow ? getCurrentWindow() : null;
document.getElementById('btn-min').addEventListener('click', () => curWin && curWin.minimize());
document.getElementById('btn-max').addEventListener('click', () => curWin && curWin.toggleMaximize());
document.getElementById('btn-close').addEventListener('click', () => curWin && curWin.hide());

function showToast(msg) {
  const toastEl = document.getElementById('toast');
  toastEl.textContent = msg;
  toastEl.classList.add('show');
  clearTimeout(toastEl._timer);
  toastEl._timer = setTimeout(() => toastEl.classList.remove('show'), 2600);
}

// ===== 导航 =====
const navItems = document.querySelectorAll('.nav-item');
const pages = document.querySelectorAll('.page');
navItems.forEach(item => {
  item.addEventListener('click', () => {
    navItems.forEach(n => n.classList.remove('active'));
    item.classList.add('active');
    pages.forEach(p => p.classList.toggle('active', p.dataset.page === item.dataset.page));
    document.getElementById('content').scrollTop = 0;
  });
});

// ===== 搜索 =====
document.getElementById('search-input').addEventListener('input', (e) => {
  const q = e.target.value.trim().toLowerCase();
  document.querySelectorAll('.page').forEach(page => {
    let visible = 0;
    page.querySelectorAll('.card').forEach(card => {
      const text = (card.dataset.search || '') + ' ' + card.textContent;
      const hit = !q || text.toLowerCase().includes(q);
      card.classList.toggle('hidden', !hit);
      if (hit) visible++;
    });
    page.querySelectorAll('.group-label').forEach(gl => {
      const next = gl.nextElementSibling;
      gl.classList.toggle('hidden', q && next && next.classList.contains('hidden'));
    });
    if (q) page.classList.toggle('active', visible > 0);
    if (!q) page.classList.toggle('active', page.dataset.page === document.querySelector('.nav-item.active')?.dataset.page);
  });
});

// 回车直接跳到第一个匹配项：切到它所在的分区、滚到可见位置并闪一下描边
document.getElementById('search-input').addEventListener('keydown', (e) => {
  if (e.key !== 'Enter') return;
  const kw = e.target.value.trim();
  if (!kw) return;
  const hit = [...document.querySelectorAll('.card')].find(c => !c.classList.contains('hidden'));
  if (!hit) { showToast('没有匹配的设置项'); return; }
  const page = hit.closest('.page');
  if (page) {
    document.querySelectorAll('.nav-item').forEach(n => n.classList.toggle('active', n.dataset.page === page.dataset.page));
    document.querySelectorAll('.page').forEach(p => p.classList.toggle('active', p === page));
  }
  hit.scrollIntoView({ block: 'center', behavior: 'smooth' });
  // 用 CSSOM 赋值，不新增内联 style 属性
  hit.style.outline = '2px solid var(--accent)';
  hit.style.outlineOffset = '2px';
  setTimeout(() => { hit.style.outline = ''; hit.style.outlineOffset = ''; }, 1600);
});

// ===== 事件广播 =====
function emitSetting(key, value) {
  // 通过全局事件广播给主窗口
  if (window.__TAURI__?.event) {
    window.__TAURI__.event.emit('settings-changed', { key, value });
  }
}

// ===== 常规：开机自启 =====
const swAutostart = document.getElementById('sw-autostart');
const subAutostart = document.getElementById('sub-autostart');
async function loadAutostart() {
  if (!invoke) return;
  try {
    swAutostart.checked = await invoke('get_autostart');
  } catch (_) {}
}
swAutostart.addEventListener('change', async () => {
  if (!invoke) return;
  try {
    const ok = await invoke('set_autostart', { enable: swAutostart.checked });
    swAutostart.checked = !!ok;
    subAutostart.textContent = ok ? '登录 Windows 后在后台启动 DeskAura' : '登录 Windows 后在后台启动 DeskAura';
    showToast(ok ? '已开启开机自启动' : '已关闭开机自启动');
  } catch (err) {
    swAutostart.checked = !swAutostart.checked;
    showToast('设置失败：' + err);
  }
});
loadAutostart();

// ===== 常规：自动折叠工具条 =====
const swAutoPill = document.getElementById('sw-auto-pill');
swAutoPill.checked = localStorage.getItem('deskaura_auto_pill') === '1';
swAutoPill.addEventListener('change', () => {
  localStorage.setItem('deskaura_auto_pill', swAutoPill.checked ? '1' : '0');
  emitSetting('autoCollapsePill', swAutoPill.checked);
  showToast(swAutoPill.checked ? '启动时将自动折叠工具条' : '启动时保持工具条展开');
});

// ===== 常规：新手引导 =====
document.getElementById('btn-guide').addEventListener('click', () => {
  if (invoke) invoke('open_item', { path: 'https://github.com/SadLIU666/DeskAura#readme' }).catch(() => {});
});

// ===== 外观：玻璃主题 =====
const selGlass = document.getElementById('sel-glass');
selGlass.value = localStorage.getItem('deskaura_glass_preset') || 'liquid';
selGlass.addEventListener('change', () => {
  localStorage.setItem('deskaura_glass_preset', selGlass.value);
  emitSetting('glassPreset', selGlass.value);
  showToast('主题已切换');
});

// ===== 外观：液态玻璃增强开关、壁纸取色、防重叠与隐私遮罩 =====
const swWallTint = document.getElementById('sw-wallpaper-tint');
const swBoxCollision = document.getElementById('sw-box-collision');
const swLiquidFlow = document.getElementById('sw-liquid-flow');
const swBreathing = document.getElementById('sw-breathing-chrome');
const swPrivacy = document.getElementById('sw-privacy-mode');
const selUiDensity = document.getElementById('sel-ui-density');
const tintDot = document.getElementById('tint-dot-preview');
const btnRefreshTint = document.getElementById('btn-refresh-tint');

function updateTintPreviewDot(rgbStr) {
  if (!tintDot) return;
  const val = rgbStr || localStorage.getItem('deskaura_wallpaper_rgb') || '56, 189, 248';
  tintDot.style.background = `rgb(${val})`;
  tintDot.style.boxShadow = `0 0 12px rgba(${val}, 0.65)`;
}
updateTintPreviewDot();

swWallTint.checked = localStorage.getItem('deskaura_wallpaper_tint') !== '0';
swWallTint.addEventListener('change', () => {
  localStorage.setItem('deskaura_wallpaper_tint', swWallTint.checked ? '1' : '0');
  emitSetting('wallpaperTint', swWallTint.checked);
  showToast(swWallTint.checked ? '已开启壁纸环境光取色' : '已关闭壁纸环境光取色');
});

swBoxCollision.checked = localStorage.getItem('deskaura_box_collision') !== '0';
swBoxCollision.addEventListener('change', () => {
  localStorage.setItem('deskaura_box_collision', swBoxCollision.checked ? '1' : '0');
  emitSetting('boxCollision', swBoxCollision.checked);
  showToast(swBoxCollision.checked ? '已开启盒子边界防重叠' : '已关闭盒子边界防重叠');
});

btnRefreshTint.addEventListener('click', async () => {
  if (invoke) {
    try {
      const tint = await invoke('get_wallpaper_tint');
      if (tint && typeof tint.r === 'number') {
        const str = `${tint.r}, ${tint.g}, ${tint.b}`;
        localStorage.setItem('deskaura_wallpaper_rgb', str);
        updateTintPreviewDot(str);
      }
    } catch (_) {}
  }
  emitSetting('refreshWallpaperTint', Date.now());
  showToast('已重新采样桌面壁纸主色');
});

swLiquidFlow.checked = localStorage.getItem('deskaura_liquid_flow') !== '0';
swLiquidFlow.addEventListener('change', () => {
  localStorage.setItem('deskaura_liquid_flow', swLiquidFlow.checked ? '1' : '0');
  emitSetting('liquidFlow', swLiquidFlow.checked);
  showToast(swLiquidFlow.checked ? '已开启液态流光微循环' : '已关闭液态流光微循环');
});

swBreathing.checked = localStorage.getItem('deskaura_breathing_chrome') !== '0';
swBreathing.addEventListener('change', () => {
  localStorage.setItem('deskaura_breathing_chrome', swBreathing.checked ? '1' : '0');
  emitSetting('breathingChrome', swBreathing.checked);
  showToast(swBreathing.checked ? '已开启呼吸隐身模式' : '已关闭呼吸隐身模式');
});

swPrivacy.checked = localStorage.getItem('deskaura_privacy_mode') === '1';
swPrivacy.addEventListener('change', () => {
  localStorage.setItem('deskaura_privacy_mode', swPrivacy.checked ? '1' : '0');
  emitSetting('privacyMode', swPrivacy.checked);
  showToast(swPrivacy.checked ? '已开启功能格子隐私遮罩' : '已关闭隐私遮罩');
});

selUiDensity.value = localStorage.getItem('deskaura_ui_density') || 'normal';
selUiDensity.addEventListener('change', () => {
  localStorage.setItem('deskaura_ui_density', selUiDensity.value);
  emitSetting('uiDensity', selUiDensity.value);
  showToast('全局界面密度已更新');
});

// ===== 外观：特效等级（毛玻璃开销） =====
const selFxLevel = document.getElementById('sel-fx-level');
selFxLevel.value = localStorage.getItem('deskaura_fx_level') || 'high';
selFxLevel.addEventListener('change', () => {
  localStorage.setItem('deskaura_fx_level', selFxLevel.value);
  emitSetting('fxLevel', selFxLevel.value);
  showToast(selFxLevel.value === 'low' ? '已关闭毛玻璃与流光动画' : (selFxLevel.value === 'mid' ? '毛玻璃模糊已减半' : '已恢复完整特效'));
});

// ===== 窗口：布局预设与撤销 =====
document.querySelectorAll('[data-preset]').forEach(btn => {
  btn.addEventListener('click', () => {
    emitSetting('layoutPreset', btn.dataset.preset);
    showToast('已套用布局预设，可在桌面提示或这里撤销');
  });
});
document.getElementById('btn-layout-undo').addEventListener('click', () => {
  emitSetting('layoutUndo', true);
});

// ===== 窗口：排列时保持盒子尺寸（默认开，只挪位置不改宽高） =====
const swKeepSize = document.getElementById('sw-keep-size');
swKeepSize.checked = localStorage.getItem('deskaura_layout_keep_size') !== '0';
swKeepSize.addEventListener('change', () => {
  localStorage.setItem('deskaura_layout_keep_size', swKeepSize.checked ? '1' : '0');
  emitSetting('layoutKeepSize', swKeepSize.checked);
  showToast(swKeepSize.checked ? '排列将保留盒子原有尺寸' : '排列将按预设统一盒子尺寸');
});

// ===== 窗口：网格吸附（默认关，松手时对齐到 8px） =====
const swGridSnap = document.getElementById('sw-grid-snap');
swGridSnap.checked = localStorage.getItem('deskaura_grid_snap') === '1';
swGridSnap.addEventListener('change', () => {
  localStorage.setItem('deskaura_grid_snap', swGridSnap.checked ? '1' : '0');
  emitSetting('gridSnap', swGridSnap.checked);
  showToast(swGridSnap.checked ? '已开启网格吸附（8px）' : '已关闭网格吸附');
});

// ===== 快捷键：自定义 =====
const hotkeyStatus = document.getElementById('hotkey-status');
const hotkeyBtns = document.querySelectorAll('.hk-btn');
const HK_LABELS = { peek: '顶层呼出', search: '全局搜索', boxes: '显隐盒子' };
let hotkeyCfg = { peek: 'Alt+Space', search: 'Alt+F', boxes: 'Alt+H' };
let recordingAction = null;
let lastFailed = [];

function renderHotkeyButtons() {
  hotkeyBtns.forEach(btn => {
    const a = btn.dataset.action;
    const v = hotkeyCfg[a] || '';
    btn.textContent = recordingAction === a ? '按下组合键…' : (v || '未设置');
    btn.classList.toggle('recording', recordingAction === a);
    if (!lastFailed.includes(a)) btn.classList.remove('err');
  });
  const sub = document.getElementById('sub-hotkeys');
  if (sub) {
    // 快捷键组合来自用户配置 / 后端读取，一律用 textContent 写入，
    // 避免组合里出现 < > 等字符时被当成 HTML 解析
    const entries = [['peek', '顶层呼出'], ['search', '全局搜索'], ['boxes', '显隐盒子']];
    sub.textContent = '';
    entries.forEach(([key, label]) => {
      const kbd = document.createElement('span');
      kbd.className = 'kbd';
      kbd.textContent = hotkeyCfg[key] || '未设置';
      sub.appendChild(kbd);
      sub.appendChild(document.createTextNode(label + ' '));
    });
  }
}

function setHotkeyStatus(failed) {
  lastFailed = failed || [];
  if (!hotkeyStatus) return;
  hotkeyStatus.textContent = '';
  const dot = document.createElement('span');
  if (lastFailed.length === 0) {
    dot.className = 'dot ok';
    hotkeyStatus.appendChild(dot);
    hotkeyStatus.appendChild(document.createTextNode('全部可用'));
    hotkeyStatus.className = 'c-sub ok';
  } else {
    dot.className = 'dot err';
    hotkeyStatus.appendChild(dot);
    const labels = lastFailed.map(a => HK_LABELS[a] || a).join(' / ');
    hotkeyStatus.appendChild(document.createTextNode(labels + ' 注册失败'));
    hotkeyStatus.className = 'c-sub err';
  }
}

async function loadHotkeys() {
  if (invoke) {
    try {
      const cfg = await invoke('get_hotkeys');
      if (cfg) hotkeyCfg = { peek: cfg.peek || '', search: cfg.search || '', boxes: cfg.boxes || '' };
    } catch (_) {}
  }
  renderHotkeyButtons();
}

async function applyHotkeys(patch, label) {
  hotkeyCfg = { ...hotkeyCfg, ...patch };
  renderHotkeyButtons();
  if (!invoke) return;
  try {
    const failed = await invoke('set_hotkeys', { map: hotkeyCfg });
    setHotkeyStatus(Array.isArray(failed) ? failed : []);
    renderHotkeyButtons();
    if (lastFailed.length) {
      showToast(`${lastFailed.map(a => HK_LABELS[a] || a).join('、')} 注册失败：可能被其他程序占用`);
    } else {
      showToast(label ? `${label} 快捷键已更新` : '快捷键已更新');
      emitSetting('hotkeys', { ...hotkeyCfg });
    }
  } catch (e) {
    showToast(String(e).replace(/^Error:\s*/, ''));
    await loadHotkeys();
  }
}

const MOD_KEYS = ['Control', 'Alt', 'Shift', 'Meta', 'OS', 'AltGraph', 'CapsLock'];
function keyToCombo(e) {
  if (MOD_KEYS.includes(e.key)) return null;
  const mods = [];
  if (e.ctrlKey) mods.push('Ctrl');
  if (e.altKey) mods.push('Alt');
  if (e.shiftKey) mods.push('Shift');
  if (e.metaKey) mods.push('Win');
  const k = e.key;
  let main = null;
  if (k === ' ') main = 'Space';
  else if (/^F([1-9]|1[0-9]|2[0-4])$/.test(k)) main = k;
  else if (k.length === 1 && /[a-zA-Z0-9]/.test(k)) main = k.toUpperCase();
  else if (k === 'ArrowUp') main = 'Up';
  else if (k === 'ArrowDown') main = 'Down';
  else if (k === 'ArrowLeft') main = 'Left';
  else if (k === 'ArrowRight') main = 'Right';
  else if (['PageUp', 'PageDown', 'Home', 'End', 'Insert', 'Delete', 'Tab', 'Enter'].includes(k)) main = k;
  else if (['`', '~', '-', '=', '[', ']', '\\', ';', "'", ',', '.', '/'].includes(k)) main = k;
  if (!main) return null;
  if (mods.length === 0 && !/^F\d+$/.test(main)) return null;
  return mods.concat(main).join('+');
}

hotkeyBtns.forEach(btn => {
  btn.addEventListener('click', () => {
    recordingAction = btn.dataset.action;
    renderHotkeyButtons();
    btn.focus();
    showToast('请按下新组合键（Esc 取消 / Backspace 禁用）');
  });
});

window.addEventListener('keydown', (e) => {
  if (!recordingAction) return;
  e.preventDefault();
  e.stopPropagation();
  if (e.key === 'Escape') {
    recordingAction = null;
    renderHotkeyButtons();
    showToast('已取消');
    return;
  }
  if (e.key === 'Backspace' && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
    const action = recordingAction;
    recordingAction = null;
    applyHotkeys({ [action]: '' }, `${HK_LABELS[action]}（已禁用）`);
    return;
  }
  const combo = keyToCombo(e);
  if (!combo) {
    showToast('需包含 Ctrl / Alt / Shift / Win，或使用 F1~F12');
    return;
  }
  const action = recordingAction;
  recordingAction = null;
  applyHotkeys({ [action]: combo }, HK_LABELS[action]);
}, true);

const btnHotkeyReset = document.getElementById('btn-hotkey-reset');
if (btnHotkeyReset) {
  btnHotkeyReset.addEventListener('click', async () => {
    if (!invoke) return;
    try {
      await invoke('reset_hotkeys');
      hotkeyCfg = { peek: 'Alt+Space', search: 'Alt+F', boxes: 'Alt+H' };
      setHotkeyStatus([]);
      renderHotkeyButtons();
      emitSetting('hotkeys', { ...hotkeyCfg });
      showToast('已恢复默认快捷键');
    } catch (e) {
      showToast('恢复失败：' + e);
    }
  });
}

const btnGotoHotkeys = document.getElementById('btn-goto-hotkeys');
if (btnGotoHotkeys) {
  btnGotoHotkeys.addEventListener('click', () => {
    const nav = document.querySelector('.nav-item[data-page="hotkeys"]');
    if (nav) nav.click();
  });
}

if (listen) {
  listen('hotkeys-status', (ev) => {
    const s = ev.payload || {};
    if (s.config) {
      hotkeyCfg = {
        peek: s.config.peek || '',
        search: s.config.search || '',
        boxes: s.config.boxes || '',
      };
      renderHotkeyButtons();
    }
    setHotkeyStatus(Array.isArray(s.failed) ? s.failed : []);
    const fb = Array.isArray(s.fallbacks) ? s.fallbacks : [];
    if (fb.length) {
      showToast(fb.map(([a, c]) => `${HK_LABELS[a] || a} 原组合被占用，已改用 ${c}`).join('；'));
    }
  });
}

loadHotkeys();

// ===== 窗口：整齐排列 =====
document.getElementById('btn-arrange').addEventListener('click', () => {
  if (window.__TAURI__?.event) window.__TAURI__.event.emit('tray-action', 'arrange_boxes');
  showToast('已触发整齐排列');
});

// ===== 窗口：隐藏原生桌面图标 =====
const swDeskIcons = document.getElementById('sw-desk-icons');
async function loadDeskIcons() {
  if (!invoke) return;
  try {
    const hidden = await invoke('get_native_desktop_icons_hidden');
    swDeskIcons.checked = !!hidden;
  } catch (_) {
    swDeskIcons.checked = localStorage.getItem('deskaura_hide_desk_icons') === '1';
  }
}
swDeskIcons.addEventListener('change', async () => {
  if (!invoke) return;
  try {
    const hidden = await invoke('toggle_native_desktop_icons', { hide: swDeskIcons.checked });
    swDeskIcons.checked = !!hidden;
    localStorage.setItem('deskaura_hide_desk_icons', hidden ? '1' : '0');
    emitSetting('hideNativeDeskIcons', !!hidden);
    showToast(hidden ? '已隐藏原生桌面图标' : '已恢复原生桌面图标');
  } catch (err) {
    swDeskIcons.checked = !swDeskIcons.checked;
    showToast('操作失败：' + err);
  }
});
loadDeskIcons();

// ===== 文件与整理 =====
const swAutoOrganize = document.getElementById('sw-auto-organize');
swAutoOrganize.checked = localStorage.getItem('deskaura_auto_organize') !== '0';
async function syncAutoOrganize() {
  if (invoke) await invoke('set_auto_organize', { enable: swAutoOrganize.checked }).catch(() => {});
}
swAutoOrganize.addEventListener('change', async () => {
  localStorage.setItem('deskaura_auto_organize', swAutoOrganize.checked ? '1' : '0');
  await syncAutoOrganize();
  showToast(swAutoOrganize.checked ? '已开启自动收纳' : '已关闭自动收纳');
});
syncAutoOrganize();

const subBundlePath = document.getElementById('sub-bundle-path');
async function loadBundlePath() {
  if (!invoke) return;
  try {
    const p = await invoke('check_bundle_folder', { baseDir: '' });
    subBundlePath.textContent = p || '默认桌面';
    subBundlePath.title = p || '';
  } catch (_) { subBundlePath.textContent = '默认桌面'; }
}
document.getElementById('btn-open-bundle').addEventListener('click', async () => {
  if (!invoke) return;
  try {
    const p = await invoke('check_bundle_folder', { baseDir: '' });
    if (p) await invoke('open_item', { path: p });
  } catch (err) { showToast('打开失败：' + err); }
});
loadBundlePath();

// ===== 功能格子：清空剪贴板历史 =====
document.getElementById('btn-clear-clip').addEventListener('click', () => {
  localStorage.setItem('deskaura_clip_history', '[]');
  if (window.__TAURI__?.event) window.__TAURI__.event.emit('clip-history-cleared', true);
  showToast('剪贴板历史已清空');
});

// ===== 数据与备份 =====
document.getElementById('btn-export').addEventListener('click', async () => {
  if (!invoke) return;
  try {
    const payload = {
      boxes: JSON.parse(localStorage.getItem('deskaura_boxes_v2') || '[]'),
      manualMap: JSON.parse(localStorage.getItem('deskaura_manual_map') || '{}'),
      hideNativeDeskIcons: localStorage.getItem('deskaura_hide_desk_icons') === '1',
      autoCollapsePill: localStorage.getItem('deskaura_auto_pill') === '1',
      glassPreset: localStorage.getItem('deskaura_glass_preset') || 'liquid',
      clipboardHistory: JSON.parse(localStorage.getItem('deskaura_clip_history') || '[]'),
      todoList: JSON.parse(localStorage.getItem('deskaura_todo_list') || '[]'),
      noteData: JSON.parse(localStorage.getItem('deskaura_note_data') || '{}')
    };
    const p = await invoke('export_config_json', { jsonStr: JSON.stringify(payload, null, 2) });
    showToast('已导出备份至：' + p);
  } catch (err) { showToast('导出失败：' + err); }
});

document.getElementById('btn-import').addEventListener('click', async () => {
  if (!invoke) return;
  const raw = await invoke('import_config_json');
  if (raw) {
    try {
      JSON.parse(raw);
      if (window.__TAURI__?.event) window.__TAURI__.event.emit('config-imported', raw);
      showToast('已恢复桌面布局与数据');
    } catch (_) { showToast('配置文件格式无效'); }
  }
});

document.getElementById('btn-clear-cache').addEventListener('click', async () => {
  if (!invoke) return;
  await invoke('clear_icon_cache').catch(() => {});
  // 顺带把桌面 .lnk 的图标重新绑定到当前 exe，解决升级后快捷方式仍是旧图标
  const fixed = await invoke('refresh_shortcut_icons').catch(() => 0);
  if (window.__TAURI__?.event) window.__TAURI__.event.emit('tray-action', 'refresh');
  showToast(fixed ? `图标缓存已清理，已刷新 ${fixed} 个桌面快捷方式` : '图标缓存已清理');
});

document.getElementById('btn-diag').addEventListener('click', async () => {
  if (!invoke) return;
  try {
    const p = await invoke('export_diag_log');
    showToast('诊断日志已导出至：' + p);
  } catch (err) { showToast('导出失败：' + err); }
});

document.getElementById('btn-reset').addEventListener('click', () => {
  emitSetting('reset_layout', true);
  showToast('已恢复默认布局');
});

// ===== 关于 =====
async function loadVersion() {
  if (!invoke) return;
  try {
    const v = await invoke('get_app_version');
    document.getElementById('sub-version').textContent = '版本 v' + v + ' · 高性能桌面整理与美化工具';
  } catch (_) {}
}
document.getElementById('btn-github').addEventListener('click', () => {
  if (invoke) invoke('open_item', { path: 'https://github.com/SadLIU666/DeskAura' }).catch(() => {});
});
document.getElementById('btn-update').addEventListener('click', async () => {
  const btn = document.getElementById('btn-update');
  if (!invoke) return;
  btn.disabled = true; btn.textContent = '检查中…';
  try {
    const info = await invoke('check_update');
    if (!info.available) {
      showToast('当前已是最新版本 v' + info.current_version);
    } else {
      const ok = window.confirm(
        '发现新版本 v' + info.new_version + '（当前 v' + info.current_version + '）\n\n是否现在下载并安装？安装完成后 DeskAura 会自动重启。'
      );
      if (ok) {
        showToast('正在下载更新，请稍候…');
        await invoke('install_update');
      }
    }
  } catch (e) {
    showToast('检查更新失败：' + e + '（请确认网络可访问 GitHub）');
  } finally {
    btn.disabled = false; btn.textContent = '检查';
  }
});
loadVersion();

// ===== 卸载 =====
const confirmMask = document.getElementById('confirm-mask');
const btnUninstall = document.getElementById('btn-uninstall');
const btnConfirmOk = document.getElementById('confirm-ok');
const subUninstall = document.getElementById('sub-uninstall');

function closeConfirm() {
  confirmMask.classList.add('hidden');
  btnConfirmOk.disabled = false;
  btnConfirmOk.textContent = '确认卸载';
}

async function loadUninstallState() {
  if (!invoke) return;
  let has = false;
  try { has = await invoke('uninstall_available'); } catch (_) {}
  btnUninstall.dataset.ready = has ? '1' : '0';
  subUninstall.textContent = has
    ? '恢复原生桌面图标并退出，随后运行卸载程序（保留个人配置）'
    : '未检测到卸载程序：便携版直接删除程序文件夹即可';
}

btnUninstall.addEventListener('click', () => {
  if (!invoke) return;
  if (btnUninstall.dataset.ready !== '1') {
    showToast('未检测到卸载程序，便携版请直接删除程序文件夹');
    return;
  }
  confirmMask.classList.remove('hidden');
  document.getElementById('confirm-cancel').focus();
});

document.getElementById('confirm-cancel').addEventListener('click', closeConfirm);
confirmMask.addEventListener('click', (e) => { if (e.target === confirmMask) closeConfirm(); });
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && !confirmMask.classList.contains('hidden')) closeConfirm();
});

btnConfirmOk.addEventListener('click', async () => {
  if (!invoke) return;
  btnConfirmOk.disabled = true;
  btnConfirmOk.textContent = '正在卸载…';
  try {
    await invoke('uninstall_app');
  } catch (err) {
    // 进程退出时 IPC 可能先断，这类报错不必提示
    const msg = String(err);
    closeConfirm();
    if (!/closed|destroyed|channel|IPC|Not found/i.test(msg)) showToast('卸载失败：' + msg);
    return;
  }
  showToast('已启动卸载程序，DeskAura 即将退出');
});

loadUninstallState();

// ===== 功能格子：添加 / 删除（状态与主窗口双向同步）=====
const WIDGET_KEYS = ['weather', 'clipboard', 'todo', 'note'];
const WIDGET_NAMES = { weather: '实时天气', clipboard: '剪贴板', todo: '待办清单', note: '桌面随记' };
function readWidgetStateFromStorage() {
  const s = {};
  try {
    const raw = JSON.parse(localStorage.getItem('deskaura_boxes_v2') || '[]');
    const arr = Array.isArray(raw) ? raw : (raw.boxes || []);
    WIDGET_KEYS.forEach(w => { s[w] = arr.some(b => b && b.widgetType === w); });
  } catch (_) { WIDGET_KEYS.forEach(w => { s[w] = false; }); }
  return s;
}
let widgetStateCache = readWidgetStateFromStorage();
function applyWidgetState(next) {
  if (next && typeof next === 'object') widgetStateCache = { ...widgetStateCache, ...next };
  document.querySelectorAll('.widget-manage-card').forEach(card => {
    const w = card.dataset.wtype;
    const on = !!widgetStateCache[w];
    const badge = card.querySelector('.widget-state');
    if (badge) { badge.textContent = on ? '已添加' : '未添加'; badge.classList.toggle('on', on); }
    const add = card.querySelector('.widget-add');
    const del = card.querySelector('.widget-del');
    if (add) add.disabled = on;
    if (del) del.disabled = !on;
  });
}
function emitWidgetToggle(w, enable) {
  if (window.__TAURI__?.event) {
    window.__TAURI__.event.emit('widget-toggle', { wtype: w, enable: !!enable });
  }
}
document.querySelectorAll('.widget-manage-card').forEach(card => {
  const w = card.dataset.wtype;
  card.querySelector('.widget-add').addEventListener('click', () => {
    if (widgetStateCache[w]) return;
    applyWidgetState({ [w]: true });
    emitWidgetToggle(w, true);
    showToast(`已添加「${WIDGET_NAMES[w]}」格子`);
  });
  card.querySelector('.widget-del').addEventListener('click', () => {
    if (!widgetStateCache[w]) return;
    applyWidgetState({ [w]: false });
    emitWidgetToggle(w, false);
    showToast(`已删除「${WIDGET_NAMES[w]}」格子`);
  });
});
applyWidgetState({});
if (window.__TAURI__?.event) window.__TAURI__.event.emit('widgets-state-request', {});

document.getElementById('btn-clear-weather').addEventListener('click', () => {
  localStorage.removeItem('deskaura_weather_cache');
  localStorage.removeItem('deskaura_weather_geo_cache');
  if (window.__TAURI__?.event) window.__TAURI__.event.emit('weather-refresh', true);
  showToast(t('天气缓存已清除，正在重新获取'));
});

// 联网 IP 定位开关：关掉后天气不再对外发 IP（结果本来也缓存 24 小时）
const swWeatherIpGeo = document.getElementById('sw-weather-ipgeo');
swWeatherIpGeo.checked = localStorage.getItem('deskaura_weather_ip_geo') !== '0';
swWeatherIpGeo.addEventListener('change', () => {
  localStorage.setItem('deskaura_weather_ip_geo', swWeatherIpGeo.checked ? '1' : '0');
  localStorage.removeItem('deskaura_weather_geo_cache');
  localStorage.removeItem('deskaura_weather_cache');
  if (window.__TAURI__?.event) window.__TAURI__.event.emit('weather-refresh', true);
  showToast(t('已更新定位设置，天气格子正在重新获取'));
});

// 界面语言：切换后整页重载，让静态文案与提示语一次到位
const selLang = document.getElementById('sel-lang');
selLang.value = getLang();
selLang.addEventListener('change', () => {
  setLang(selLang.value);
  location.reload();
});
applyI18n();

// 手动天气坐标：两个窗口共享 localStorage，再广播一次让桌面立即重取
const wxCity = document.getElementById('wx-city');
const wxLat = document.getElementById('wx-lat');
const wxLon = document.getElementById('wx-lon');
try {
  const saved = JSON.parse(localStorage.getItem('deskaura_weather_location') || 'null');
  if (saved) { wxCity.value = saved.city || ''; wxLat.value = saved.lat ?? ''; wxLon.value = saved.lon ?? ''; }
} catch (_) {}
document.getElementById('btn-save-weather-loc').addEventListener('click', () => {
  const lat = wxLat.value.trim(), lon = wxLon.value.trim();
  if (lat === '' || lon === '') {
    localStorage.removeItem('deskaura_weather_location');
    showToast(t('已恢复自动定位'));
  } else if (!Number.isFinite(Number(lat)) || !Number.isFinite(Number(lon))) {
    showToast(t('经纬度必须是数字'));
    return;
  } else {
    localStorage.setItem('deskaura_weather_location', JSON.stringify({ city: wxCity.value.trim(), lat, lon }));
    showToast(t('已保存，天气格子正在重新获取'));
  }
  localStorage.removeItem('deskaura_weather_cache');
  if (window.__TAURI__?.event) window.__TAURI__.event.emit('weather-refresh', true);
});

// 监听主窗口同步来的状态（例如主窗口里改了主题）
if (listen) {
  listen('widgets-state', (ev) => {
    const p = ev.payload || {};
    if (p.enabled) applyWidgetState(p.enabled);
  });
  listen('settings-changed', (ev) => {
    const { key, value } = ev.payload || {};
    if (key === 'glassPreset') { selGlass.value = value; localStorage.setItem('deskaura_glass_preset', value); }
    if (key === 'autoCollapsePill') { swAutoPill.checked = !!value; localStorage.setItem('deskaura_auto_pill', value ? '1' : '0'); }
    if (key === 'hideNativeDeskIcons') { swDeskIcons.checked = !!value; localStorage.setItem('deskaura_hide_desk_icons', value ? '1' : '0'); }
    if (key === 'privacyMode') { swPrivacy.checked = !!value; localStorage.setItem('deskaura_privacy_mode', value ? '1' : '0'); }
    if (key === 'fxLevel') { selFxLevel.value = value || 'high'; localStorage.setItem('deskaura_fx_level', selFxLevel.value); }
  });
}

verifyModules();
