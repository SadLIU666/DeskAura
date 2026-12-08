// 「彻底删除」链路回归：按真实浏览器的按下语义跑完整一次点击。
// 关键约定（menuAction 把动作绑在 pointerdown 上，见 context-menu.js 注释）：
//   一次物理按下 = pointerdown → mousedown → mouseup → click，
//   且 mousedown/mouseup 沿用 pointerdown 的 target（Chromium 的兼容鼠标事件规则），
//   不会拿「弹窗打开后的新 hit-test 结果」重新当目标。
// 其它套件只单独派发 pointerdown，看不出「弹窗刚打开就被同一次按下的后续事件关掉」这类串台。
const menu = require('./menu.test.js');

const test = `<script>
setTimeout(async () => {
  const log = [];
  const put = (k, v) => log.push(k + '=' + v);
  const ctx = document.getElementById('ctx-menu');
  const overlay = document.getElementById('modal-overlay');
  const confirm = document.getElementById('confirm-modal');
  const tick = (ms) => new Promise(r => setTimeout(r, ms || 60));
  const findItem = (kw) => [...ctx.querySelectorAll('.ctx-item')].find(d => d.textContent.indexOf(kw) >= 0);
  const rightClick = () => document.querySelector('.icon-card').dispatchEvent(new MouseEvent('contextmenu', {bubbles:true, cancelable:true, clientX:200, clientY:200}));
  const confirmOpen = () => confirm.style.display === 'flex' && overlay.classList.contains('open');
  const delCalls = () => window.__CALLS__.filter(c => c.cmd === 'delete_item_permanent');
  const called = (cmd) => window.__CALLS__.filter(c => c.cmd === cmd);

  // 一次完整按下：四个事件都发给同一个元素（真实浏览器就是这么做的）
  const press = async (el, atPoint) => {
    const r = el.getBoundingClientRect();
    const x = atPoint ? atPoint.x : Math.round(r.left + r.width / 2);
    const y = atPoint ? atPoint.y : Math.round(r.top + r.height / 2);
    const o = {bubbles:true, cancelable:true, clientX:x, clientY:y, pointerId:1, button:0};
    el.dispatchEvent(new PointerEvent('pointerdown', Object.assign({buttons:1}, o)));
    el.dispatchEvent(new MouseEvent('mousedown', Object.assign({buttons:1}, o)));
    el.dispatchEvent(new MouseEvent('mouseup', Object.assign({buttons:0}, o)));
    el.dispatchEvent(new MouseEvent('click', Object.assign({buttons:0}, o)));
    await tick(120);
  };
  const openConfirmViaMenu = async () => { rightClick(); await tick(120); await press(findItem('彻底删除')); };

  try {
    await tick(600);

    // --- A. 只派发 pointerdown（旧套件的写法）：确认框同样应该开着 ---
    rightClick(); await tick(120);
    const it0 = findItem('彻底删除');
    const r0 = it0.getBoundingClientRect();
    it0.dispatchEvent(new PointerEvent('pointerdown', {bubbles:true, cancelable:true, clientX:Math.round(r0.left+6), clientY:Math.round(r0.top+6), pointerId:1, button:0, buttons:1}));
    await tick(120);
    put('A_pointerdown_only', confirmOpen());
    closeModal(); await tick(100);

    // --- B. 完整一次按下：确认框必须还活着，且此时绝不能已经调删除 ---
    await openConfirmViaMenu();
    put('B_confirm_after_press', confirmOpen());
    put('B_body_has_filename', (document.getElementById('confirm-body').textContent || '').indexOf('.png') >= 0);
    put('B_ok_label', document.getElementById('btn-confirm-ok').textContent);
    put('B_no_delete_yet', delCalls().length === 0);
    // 弹窗必须让整窗收回点击（set_interacting），否则面板上的按钮一个都点不到
    put('B_interacting_active', called('set_interacting').some(c => c.args && c.args.active === true));

    // --- C. 点「彻底删除」按钮 → 真的调到后端并关掉弹窗 ---
    window.__CALLS__.length = 0;
    document.getElementById('btn-confirm-ok').click();
    await tick(500);
    put('C_delete_called', delCalls().length === 1);
    put('C_delete_path', !!delCalls()[0] && /示例文件1\\.png$/.test(delCalls()[0].args.path));
    put('C_closed_after_ok', !confirmOpen());

    // --- D. 点「取消」不得删除 ---
    await openConfirmViaMenu();
    window.__CALLS__.length = 0;
    document.getElementById('btn-confirm-cancel').click();
    await tick(300);
    put('D_cancel_no_delete', delCalls().length === 0);
    put('D_closed_after_cancel', !confirmOpen());

    // --- E. 点遮罩空白处 = 取消：必须关掉，但绝不能顺带跑 DIY 的还原逻辑 ---
    await openConfirmViaMenu();
    put('E_open_before_backdrop_press', confirmOpen());
    window.__CALLS__.length = 0;
    await press(overlay, { x: 8, y: 8 });
    put('E_backdrop_press_closes', !confirmOpen());
    put('E_no_delete', delCalls().length === 0);

    // --- F. 确认框开着时点遮罩，不得触发 DIY 保存/取消（曾经的串台） ---
    await openConfirmViaMenu();
    window.__CALLS__.length = 0;
    const diyBefore = document.getElementById('diy-modal').style.display;
    await press(overlay, { x: 8, y: 8 });
    put('F_diy_modal_untouched', document.getElementById('diy-modal').style.display === diyBefore);
    put('F_no_diy_save', called('save_boxes').length === 0);

    // --- G. 菜单动作的失败必须可见（showToast 可用，fire 已接住 async rejection） ---
    put('G_toast_api_exists', typeof showToast === 'function');

    const mustBeTrue = ['A_pointerdown_only','B_confirm_after_press','B_body_has_filename','B_no_delete_yet',
      'B_interacting_active',
      'C_delete_called','C_delete_path','C_closed_after_ok',
      'D_cancel_no_delete','D_closed_after_cancel','E_open_before_backdrop_press','E_backdrop_press_closes',
      'E_no_delete','F_diy_modal_untouched','F_no_diy_save','G_toast_api_exists'];
    const bad = mustBeTrue.filter(k => {
      const line = log.find(s => s.startsWith(k + '='));
      return !line || /=false$/.test(line);
    });
    put('checked', mustBeTrue.length);
    put('failed', bad.join(',') || 'none');
    document.title = 'RESULT|' + log.join('||');
  } catch (e) {
    document.title = 'ERR|' + e.message + '|' + (e.stack || '').split('\\n')[1];
  }
}, 2600);
</script>`;

module.exports = { name: 'permdel', stub: menu.stub, test };
