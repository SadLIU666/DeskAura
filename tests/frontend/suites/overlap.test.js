// 防重叠引擎回归：四条会写入盒子坐标/尺寸的路径，逐条要求「不许真实压住」
// 背景：v0.7.15 之前，findFreeSpotForBox 在找不到空位时返回原位，
// deoverlapAllBoxes 又只在「位置变了」时才动手 —— 屏幕一挤，自愈与新建双双静默放弃，
// 表现为「有的格子能防住、有的防不住」。
const { stub } = require('./diy.test.js');   // 复用同一套 Tauri 桩

const TEST = `
<script>
setTimeout(async () => {
  const log = [];
  const put = (k, v) => log.push(k + "=" + v);
  const step = (n, fn) => { try { put(n, fn()); } catch (e) { put(n, "THREW:" + e.message); } };
  const tick = (ms) => new Promise(r => setTimeout(r, ms || 80));
  const real = () => {
    for (let i = 0; i < boxes.length; i++)
      for (let j = i + 1; j < boxes.length; j++)
        if (rectsOverlap(getBoxBounds(boxes[i]), getBoxBounds(boxes[j]), 0)) return boxes[i].id + "+" + boxes[j].id;
    return "none";
  };
  const gap = () => {
    for (let i = 0; i < boxes.length; i++)
      for (let j = i + 1; j < boxes.length; j++)
        if (rectsOverlap(getBoxBounds(boxes[i]), getBoxBounds(boxes[j]), BOX_MARGIN)) return boxes[i].id + "+" + boxes[j].id;
    return "none";
  };
  const mk = (id, x, y, w, h) => ({ id, widgetType: "files", title: id, x, y, w, h, color: "#181820", opacity: 0.5, radius: 18, iconSize: 44, density: "normal", hideLabels: false, locked: false, collapsed: false, edgeDock: "", sortBy: "manual", customOrder: [], exts: [], portalPath: "" });

  try {
    await tick(700);

    // 1) 状态里本来就重合（老布局）→ 自愈必须解开，且不能动先建的盒子
    boxes = [mk("A", 40, 64, 340, 310), mk("B", 120, 150, 340, 300)];
    manualMap = {}; selectedPaths = new Set(); renderDesktop("");
    put("1_changed", String(deoverlapAllBoxes()));
    put("1_real", real());
    put("1_gap", gap());
    put("1_A_untouched", String(boxes[0].x === 40 && boxes[0].y === 64));

    // 2) 拖动到别人身上：必须被推开
    boxes = [mk("A", 40, 64, 340, 310), mk("B", 120, 150, 340, 300)];
    renderDesktop(""); deoverlapAllBoxes();
    const r2 = resolveBoxCollision("B", 60, 80, 340, 300, 900, 600);
    put("2_drag_real", String(rectsOverlap({ x: r2.x, y: r2.y, w: 340, h: 300 }, getBoxBounds(boxes.find(b => b.id === "A")), 0)));

    // 3) 从干净位置拉大：右/下邻居必须钉住尺寸
    boxes = [mk("A", 40, 64, 340, 310), mk("B", 420, 64, 200, 150)];
    renderDesktop("");
    const B3 = boxes.find(b => b.id === "B");
    const c3 = clampBoxSizeAgainstNeighbors(B3, 1200, 900);
    B3.w = c3.w; B3.h = c3.h;
    put("3_grow_real", real());

    // 4) 大盒子整个罩住小盒子：只挪或只缩都无解，联合求解必须解开
    boxes = [mk("A", 40, 64, 340, 310), mk("B", 100, 100, 600, 500)];
    renderDesktop("");
    put("4_before", real());
    deoverlapAllBoxes();
    put("4_after", real());

    // 5) 两个盒子起点几乎重合：后建的让位，先建的不动
    boxes = [mk("A", 40, 64, 340, 310), mk("B", 60, 70, 340, 300)];
    renderDesktop(""); deoverlapAllBoxes();
    put("5_first_stays", String(boxes[0].x === 40 && boxes[0].y === 64));
    put("5_real", real());

    // 6) 视口确实放不下第三个 340x300（探针视口 756x488）：
    //    允许仍重合，但必须如实报告 hasRealOverlap()，前端据此提示用户
    boxes = [mk("A", 40, 64, 340, 310), mk("B", 60, 80, 340, 300), mk("C", 80, 96, 340, 300)];
    renderDesktop(""); deoverlapAllBoxes();
    put("6_real", real());
    put("6_flag", String(hasRealOverlap()));

    const bad = ["1_real", "1_gap", "2_drag_real", "3_grow_real", "4_after", "5_real"]
      .filter(k => !["none", "false"].includes(log.find(x => x.startsWith(k + "=")).split("=")[1]));
    put("failed", bad.join(",") || "none");
    document.title = "RESULT|" + log.join("||");
  } catch (e) {
    document.title = "ERR|" + e.message + "|" + String(e.stack || "").split("\\n")[1];
  }
}, 400);
</script>
`;

module.exports = { name: 'overlap', stub, test: TEST };
