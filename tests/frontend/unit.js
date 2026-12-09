#!/usr/bin/env node
/**
 * 前端纯逻辑单测（零依赖，node 直接跑）
 *
 * 8 套件跑的是「真实页面 + 无头浏览器」的端到端断言，覆盖不到纯函数；
 * 这里用 vm 沙箱把 modules.js / pinyin.js / state.js / layout.js 按页面顺序加载，
 * 只验证不依赖 DOM 的纯逻辑：拼音首字母、图标分类、排序、防重叠与一键解重叠。
 *
 * 用法：node tests/frontend/unit.js
 */
const assert = require('assert');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const SRC = path.resolve(__dirname, '..', '..', 'src');
const SCRIPTS = ['js/modules.js', 'pinyin.js', 'js/state.js', 'js/layout.js'];

/** 一个够用的浏览器环境：只有被测代码真正会碰到的 API，其余一律空实现 */
function makeSandbox() {
  const store = new Map();
  const localStorage = {
    getItem: (k) => (store.has(k) ? store.get(k) : null),
    setItem: (k, v) => { store.set(k, String(v)); },
    removeItem: (k) => { store.delete(k); },
    clear: () => store.clear()
  };
  const el = () => ({
    classList: { contains: () => false, add() {}, remove() {}, toggle() {} },
    style: {},
    dataset: {},
    textContent: '',
    value: '',
    addEventListener() {},
    removeEventListener() {},
    appendChild() {},
    querySelector: () => null,
    querySelectorAll: () => [],
    getBoundingClientRect: () => ({ left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 })
  });
  const document = {
    body: el(),
    title: '',
    getElementById: () => null,
    querySelector: () => null,
    querySelectorAll: () => [],
    createElement: el,
    addEventListener() {},
    removeEventListener() {}
  };

  const sandbox = {
    console,
    document,
    localStorage,
    // 定时器一律不真正触发：state.js 里有「渲染自检」轮询，沙箱里没有 DOM 可查
    setInterval: () => 0,
    clearInterval: () => {},
    setTimeout: () => 0,
    clearTimeout: () => {},
    requestAnimationFrame: () => 0,
    cancelAnimationFrame: () => {},
    innerWidth: 1920,
    innerHeight: 1080,
    addEventListener() {},
    removeEventListener() {},
    __TAURI__: {
      core: { invoke: async () => null },
      event: { listen: async () => () => {}, emit: async () => {} }
    }
  };
  sandbox.window = sandbox;
  vm.createContext(sandbox);

  for (const rel of SCRIPTS) {
    const file = path.join(SRC, rel);
    vm.runInContext(fs.readFileSync(file, 'utf8'), sandbox, { filename: file });
  }

  // 顶层 const/let 不是全局对象属性，这里显式把它们导出给测试用
  vm.runInContext(`
    globalThis.__api = {
      daInitials: window.daInitials,
      rectsOverlap,
      resolveBoxCollision,
      deoverlapAllBoxes,
      sortBoxItems,
      classifyDesktopItems,
      matchBoxRule,
      getBoxBounds,
      BOX_MARGIN,
      applyLayoutPresetKeepSize,
      deoverlapKeepSize,
      packColumns,
      setLayoutKeepSize,
      setGridSnapEnabled,
      snapToGrid,
      get layoutKeepSize() { return layoutKeepSize; },
      get boxes() { return boxes; },
      set boxes(v) { boxes = v; },
      get manualMap() { return manualMap; },
      set manualMap(v) { manualMap = v; },
      get boxCollisionEnabled() { return boxCollisionEnabled; },
      set boxCollisionEnabled(v) { boxCollisionEnabled = v; }
    };
  `, sandbox);

  return sandbox.__api;
}

const api = makeSandbox();
const tests = [];
const test = (name, fn) => tests.push({ name, fn });

/** 造一个最小可用的文件格子 */
const fileBox = (id, over) => Object.assign({
  id,
  widgetType: 'files',
  title: id,
  x: 0, y: 0, w: 340, h: 300,
  collapsed: false,
  edgeDock: '',
  sortBy: 'manual',
  customOrder: [],
  exts: [],
  portalPath: ''
}, over || {});

// ================= 拼音首字母 =================
test('拼音：空串与纯 ASCII', () => {
  assert.strictEqual(api.daInitials(''), '');
  assert.strictEqual(api.daInitials('ABC-1'), 'abc-1');
});

test('拼音：汉字取首字母且长度为字数', () => {
  // 汉字首字母保持大写，ASCII 字符转小写（与搜索框的匹配逻辑配套）
  assert.strictEqual(api.daInitials('微信'), 'WX');
  const mixed = api.daInitials('a微b');
  assert.strictEqual(mixed.length, 3);
  assert.strictEqual(mixed[0], 'a');
  assert.strictEqual(mixed[2], 'b');
});

test('拼音：同一输入结果稳定', () => {
  assert.strictEqual(api.daInitials('桌面整理'), api.daInitials('桌面整理'));
});

// ================= 防重叠基础 =================
test('rectsOverlap：完全重合 / 留足间距 / 恰好贴边', () => {
  const a = { x: 0, y: 0, w: 100, h: 100 };
  assert.strictEqual(api.rectsOverlap(a, { x: 10, y: 10, w: 100, h: 100 }), true);
  // 间距正好等于 BOX_MARGIN：不算重叠
  assert.strictEqual(api.rectsOverlap(a, { x: 100 + api.BOX_MARGIN, y: 0, w: 100, h: 100 }), false);
  // 少 1px 就算重叠
  assert.strictEqual(api.rectsOverlap(a, { x: 100 + api.BOX_MARGIN - 1, y: 0, w: 100, h: 100 }), true);
});

test('rectsOverlap：margin=0 时只看真实压盖', () => {
  const a = { x: 0, y: 0, w: 100, h: 100 };
  assert.strictEqual(api.rectsOverlap(a, { x: 100, y: 0, w: 50, h: 50 }, 0), false);
  assert.strictEqual(api.rectsOverlap(a, { x: 99, y: 0, w: 50, h: 50 }, 0), true);
});

// ================= 分类 =================
test('matchBoxRule：扩展名与通配符规则', () => {
  assert.strictEqual(api.matchBoxRule({ ext: 'lnk', name: 'a.lnk' }, ['lnk', 'exe']), true);
  assert.strictEqual(api.matchBoxRule({ ext: 'png', name: 'a.png' }, ['lnk']), false);
  assert.strictEqual(api.matchBoxRule({ ext: '', name: '截图_2024.png' }, ['截图*']), true);
  assert.strictEqual(api.matchBoxRule({ ext: 'png', name: 'a.png' }, []), false);
  assert.strictEqual(api.matchBoxRule({ ext: 'PNG', name: 'A.PNG' }, ['.png']), true);
});

test('classifyDesktopItems：按规则分类，未命中落到兜底格子', () => {
  api.boxes = [fileBox('apps', { exts: ['lnk', 'exe'] }), fileBox('other')];
  api.manualMap = {};
  const groups = api.classifyDesktopItems([
    { path: 'C:\\a.lnk', name: 'a.lnk', ext: 'lnk' },
    { path: 'C:\\b.zzz', name: 'b.zzz', ext: 'zzz' }
  ]);
  assert.strictEqual(groups.apps.length, 1);
  assert.strictEqual(groups.apps[0].path, 'C:\\a.lnk');
  assert.strictEqual(groups.other.length, 1);
  assert.strictEqual(groups.other[0].path, 'C:\\b.zzz');
});

test('classifyDesktopItems：手动映射优先于规则', () => {
  api.boxes = [fileBox('apps', { exts: ['lnk'] }), fileBox('other')];
  api.manualMap = { 'C:\\a.lnk': 'other' };
  const groups = api.classifyDesktopItems([{ path: 'C:\\a.lnk', name: 'a.lnk', ext: 'lnk' }]);
  assert.strictEqual(groups.apps.length, 0);
  assert.strictEqual(groups.other.length, 1);
});

test('classifyDesktopItems：传送门格子与功能格子不参与分类', () => {
  api.boxes = [
    fileBox('apps', { exts: ['lnk'] }),
    fileBox('portal', { portalPath: 'D:\\' }),
    fileBox('todo', { widgetType: 'todo' })
  ];
  api.manualMap = {};
  const groups = api.classifyDesktopItems([{ path: 'C:\\a.lnk', name: 'a.lnk', ext: 'lnk' }]);
  assert.deepStrictEqual(Object.keys(groups).sort(), ['apps']);
  assert.strictEqual(groups.apps.length, 1);
});

// ================= 排序 =================
test('sortBoxItems：按名称 / 扩展名 / 时间 / 自定义顺序', () => {
  const list = [
    { path: 'p2', name: 'b.txt', ext: 'txt', is_dir: false, modified: 10 },
    { path: 'p1', name: 'a.txt', ext: 'txt', is_dir: false, modified: 30 },
    { path: 'p3', name: 'dir', ext: '', is_dir: true, modified: 20 }
  ];
  // 沙箱里的数组来自另一个 realm，deepStrictEqual 会因原型不同而失败，统一用 join 比较
  const byName = api.sortBoxItems(list, { sortBy: 'name' });
  assert.strictEqual(byName.map(i => i.name).join(','), 'a.txt,b.txt,dir');

  const byExt = api.sortBoxItems(list, { sortBy: 'ext' });
  assert.strictEqual(byExt[0].is_dir, true, '文件夹应排在文件前面');

  const byTime = api.sortBoxItems(list, { sortBy: 'time' });
  assert.strictEqual(byTime.map(i => i.modified).join(','), '30,20,10');

  const byOrder = api.sortBoxItems(list, { sortBy: 'manual', customOrder: ['p3', 'p1'] });
  assert.strictEqual(byOrder.map(i => i.path).join(','), 'p3,p1,p2');
});

test('sortBoxItems：不改动原数组', () => {
  const list = [{ path: 'p2', name: 'b', ext: 'txt', is_dir: false }, { path: 'p1', name: 'a', ext: 'txt', is_dir: false }];
  const before = list.map(i => i.path);
  api.sortBoxItems(list, { sortBy: 'name' });
  assert.deepStrictEqual(list.map(i => i.path), before);
});

// ================= 拖拽防重叠 =================
test('resolveBoxCollision：撞上别的盒子会被推开并记录碰撞对象', () => {
  api.boxes = [fileBox('fixed', { x: 400, y: 100, w: 340, h: 300 })];
  api.boxCollisionEnabled = true;
  const res = api.resolveBoxCollision('drag', 420, 120, 340, 300);
  assert.ok(res.collidedIds.has('fixed'), '应记录被撞到的盒子');
  const dragged = { x: res.x, y: res.y, w: 340, h: 300 };
  assert.strictEqual(api.rectsOverlap(dragged, api.getBoxBounds(api.boxes[0])), false, '推开后不应再重叠');
});

test('resolveBoxCollision：关掉防重叠时只做屏幕夹取', () => {
  api.boxes = [fileBox('fixed', { x: 400, y: 100, w: 340, h: 300 })];
  api.boxCollisionEnabled = false;
  const res = api.resolveBoxCollision('drag', 4000, 4000, 340, 300);
  assert.strictEqual(res.collidedIds.size, 0);
  assert.ok(res.x + 340 <= 1920 && res.y <= 1080, '坐标应被夹回屏幕内');
  api.boxCollisionEnabled = true;
});

// ================= 一键解重叠 =================
test('deoverlapAllBoxes：把重合的盒子挪开，先建的盒子不动', () => {
  const first = fileBox('first', { x: 100, y: 100, w: 340, h: 300 });
  const second = fileBox('second', { x: 120, y: 120, w: 340, h: 300 });
  api.boxes = [first, second];
  api.boxCollisionEnabled = true;
  assert.strictEqual(api.deoverlapAllBoxes(), true);
  assert.strictEqual(first.x, 100);
  assert.strictEqual(first.y, 100);
  assert.strictEqual(api.rectsOverlap(api.getBoxBounds(first), api.getBoxBounds(second)), false);
});

test('deoverlapAllBoxes：已经摆好时不做任何改动', () => {
  api.boxes = [
    fileBox('a', { x: 100, y: 100, w: 340, h: 300 }),
    fileBox('b', { x: 100 + 340 + api.BOX_MARGIN, y: 100, w: 340, h: 300 })
  ];
  api.boxCollisionEnabled = true;
  assert.strictEqual(api.deoverlapAllBoxes(), false);
});

// ================= 保留尺寸的布局预设 =================
// 沙箱视口固定 1920×1080，body 上没有 ui-compact / ui-cozy，收起高度按 42 算。
const GEOM = (() => {
  const left = 24, top = 64, gap = 14 + 4;
  const vw = 1920, vh = 1080;
  return { left, top, gap, availW: vw - left * 2, availH: vh - top - 40, vw, vh };
})();

test('预设默认保留尺寸：开关默认开启，可显式关闭', () => {
  assert.strictEqual(api.layoutKeepSize, true);
  api.setLayoutKeepSize(false);
  assert.strictEqual(api.layoutKeepSize, false);
  api.setLayoutKeepSize(true);
  assert.strictEqual(api.layoutKeepSize, true);
});

test('grid（保留尺寸）：只改位置，宽高与收起状态不变，超宽自动换行', () => {
  const list = [
    fileBox('a', { x: 0, y: 0, w: 700, h: 300 }),
    fileBox('b', { x: 0, y: 0, w: 700, h: 300 }),
    fileBox('c', { x: 0, y: 0, w: 700, h: 300 })
  ];
  api.boxes = list;
  api.applyLayoutPresetKeepSize('grid', list, GEOM);
  assert.deepStrictEqual(list.map(b => [b.w, b.h]), [[700, 300], [700, 300], [700, 300]]);
  assert.strictEqual(list[0].x, 24);
  assert.strictEqual(list[0].y, 64);
  assert.strictEqual(list[1].x, 24 + 700 + GEOM.gap);
  assert.strictEqual(list[1].y, 64);
  // 第三个放不下，落到第二行
  assert.strictEqual(list[2].x, 24);
  assert.strictEqual(list[2].y, 64 + 300 + GEOM.gap);
});

test('sides：左右两列贴边、中间留空，尺寸不变', () => {
  const list = [
    fileBox('a', { x: 0, y: 0, w: 400, h: 200 }),
    fileBox('b', { x: 0, y: 0, w: 400, h: 200 }),
    fileBox('c', { x: 0, y: 0, w: 400, h: 200 }),
    fileBox('d', { x: 0, y: 0, w: 400, h: 200 })
  ];
  api.boxes = list;
  api.applyLayoutPresetKeepSize('sides', list, GEOM);
  assert.deepStrictEqual(list.map(b => [b.w, b.h]), [[400, 200], [400, 200], [400, 200], [400, 200]]);
  // 交替分到两侧：a、c 在左，b、d 在右
  assert.strictEqual(list[0].x, 24);
  assert.strictEqual(list[2].x, 24);
  assert.strictEqual(list[1].x, 1920 - 24 - 400);
  assert.strictEqual(list[3].x, 1920 - 24 - 400);
  assert.strictEqual(list[0].y, 64);
  assert.strictEqual(list[2].y, 64 + 200 + GEOM.gap);
  const leftEdge = Math.max(list[0].x + list[0].w, list[2].x + list[2].w);
  const rightEdge = Math.min(list[1].x, list[3].x);
  assert.ok(rightEdge - leftEdge >= 400, '中间应留出明显空档');
});

test('stack（保留尺寸）：居中堆叠，不再强拉宽度', () => {
  const list = [fileBox('a', { x: 0, y: 0, w: 400, h: 300 }), fileBox('b', { x: 0, y: 0, w: 600, h: 200 })];
  api.boxes = list;
  api.applyLayoutPresetKeepSize('stack', list, GEOM);
  assert.strictEqual(list[0].w, 400);
  assert.strictEqual(list[1].w, 600);
  assert.strictEqual(list[0].x, Math.round(24 + (GEOM.availW - 400) / 2));
  assert.strictEqual(list[1].y, 64 + 300 + GEOM.gap);
});

test('cascade（保留尺寸）：只挪位置，尺寸与收起状态不变', () => {
  const list = [
    fileBox('a', { x: 0, y: 0, w: 340, h: 300 }),
    fileBox('b', { x: 0, y: 0, w: 340, h: 300, collapsed: true })
  ];
  api.boxes = list;
  api.applyLayoutPresetKeepSize('cascade', list, GEOM);
  assert.strictEqual(list[0].w, 340);
  assert.strictEqual(list[1].w, 340);
  assert.strictEqual(list[1].collapsed, true, '收起的盒子不应被强行展开');
  assert.strictEqual(list[0].x, 24);
  assert.strictEqual(list[0].y, 64);
});

test('deoverlapKeepSize：只挪位置，绝不缩小盒子', () => {
  const first = fileBox('first', { x: 100, y: 100, w: 340, h: 300 });
  const second = fileBox('second', { x: 120, y: 120, w: 340, h: 300 });
  api.boxes = [first, second];
  api.boxCollisionEnabled = true;
  api.deoverlapKeepSize([first, second]);
  assert.strictEqual(second.w, 340, '尺寸必须保持');
  assert.strictEqual(second.h, 300);
  assert.strictEqual(api.rectsOverlap(api.getBoxBounds(first), api.getBoxBounds(second)), false);
});

test('sides：按当前水平位置分边，原本在左的留左、在右的去右', () => {
  const list = [
    fileBox('l1', { x: 40, y: 300, w: 400, h: 200 }),
    fileBox('r1', { x: 1500, y: 100, w: 400, h: 200 }),
    fileBox('l2', { x: 60, y: 100, w: 400, h: 200 }),
    fileBox('r2', { x: 1480, y: 400, w: 400, h: 200 })
  ];
  api.boxes = list;
  api.applyLayoutPresetKeepSize('sides', list, GEOM);
  // 左侧两个都贴左边，右侧两个都贴右边
  assert.strictEqual(list[0].x, 24);
  assert.strictEqual(list[2].x, 24);
  assert.strictEqual(list[1].x, 1920 - 24 - 400);
  assert.strictEqual(list[3].x, 1920 - 24 - 400);
  // 各自按原有上下顺序堆叠：l2 原本更高，所以排在 l1 上面
  assert.ok(list[2].y < list[0].y, '左侧应保持原有上下顺序');
  assert.ok(list[1].y < list[3].y, '右侧应保持原有上下顺序');
  assert.deepStrictEqual(list.map(b => [b.w, b.h]), [[400, 200], [400, 200], [400, 200], [400, 200]]);
});

test('网格吸附：默认关闭，开启后对齐到 8px', () => {
  assert.strictEqual(api.snapToGrid(101), 101, '默认不吸附');
  api.setGridSnapEnabled(true);
  assert.strictEqual(api.snapToGrid(101), 104);
  assert.strictEqual(api.snapToGrid(97), 96);
  api.setGridSnapEnabled(false);
  assert.strictEqual(api.snapToGrid(101), 101);
});

// ================= 运行 =================
let failed = 0;
for (const { name, fn } of tests) {
  try {
    fn();
    console.log('✓ ' + name);
  } catch (err) {
    failed++;
    console.error('✗ ' + name + '\n  ' + (err && err.message ? err.message : err));
  }
}
console.log(`\n纯逻辑单测：${tests.length - failed}/${tests.length} 通过`);
if (failed) process.exit(1);
