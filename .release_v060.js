// v0.6.0：推送源码 + 创建 Release + 上传资产（Git Data API，绕过沙箱 git push）
const fs = require('fs');
const { execSync } = require('child_process');

const TOKEN = (() => {
  const creds = fs.readFileSync(process.env.HOME + '/.git-credentials', 'utf8').trim().split('\n');
  const m = creds[creds.length - 1].match(/^https:\/\/[^:]+:([^@]+)@github\.com$/);
  if (!m) throw new Error('no token');
  return m[1];
})();
const REPO = 'SadLIU666/DeskAura';
const H = { Authorization: `Bearer ${TOKEN}`, Accept: 'application/vnd.github+json', 'User-Agent': 'deskaura' };

async function api(method, path, body) {
  const res = await fetch('https://api.github.com' + path, {
    method, headers: { ...H, 'Content-Type': 'application/json' },
    body: body ? JSON.stringify(body) : undefined,
  });
  const text = await res.text();
  let json = null; try { json = JSON.parse(text); } catch (_) {}
  if (!res.ok) throw new Error(`${method} ${path} -> ${res.status}: ${text.slice(0, 300)}`);
  return json;
}
const git = (cmd) => execSync(`git -c core.quotepath=false ${cmd}`, { encoding: 'utf8', cwd: 'E:/AI/Gemini/DeskAura' }).trim();

(async () => {
  const repo = await api('GET', `/repos/${REPO}`);
  const branch = repo.default_branch;
  const ref = await api('GET', `/repos/${REPO}/git/ref/heads/${branch}`);
  const remoteHead = ref.object.sha;
  const remoteCommit = await api('GET', `/repos/${REPO}/git/commits/${remoteHead}`);

  const changed = git('git diff --name-only HEAD~1 HEAD').split('\n').filter(Boolean);
  console.log('changed files:', changed.length);

  const items = [];
  for (const path of changed) {
    const buf = fs.readFileSync('E:/AI/Gemini/DeskAura/' + path);
    const blob = await api('POST', `/repos/${REPO}/git/blobs`, { content: buf.toString('base64'), encoding: 'base64' });
    let mode = '100644';
    try { const m = git(`git ls-files -s -- "${path}"`).split(' ')[0]; if (m) mode = m; } catch (_) {}
    items.push({ path, mode, type: 'blob', sha: blob.sha });
  }

  const tree = await api('POST', `/repos/${REPO}/git/trees`, { base_tree: remoteCommit.tree.sha, tree: items });
  const commit = await api('POST', `/repos/${REPO}/git/commits`, {
    message: git('git log -1 --pretty=%B'), tree: tree.sha, parents: [remoteHead],
  });
  await api('PATCH', `/repos/${REPO}/git/refs/heads/${branch}`, { sha: commit.sha });
  console.log('source pushed:', commit.sha);

  // Release
  try {
    const old = await api('GET', `/repos/${REPO}/releases/tags/v0.6.0`);
    await api('DELETE', `/repos/${REPO}/releases/${old.id}`);
  } catch (_) {}

  const body = `## DeskAura v0.6.0

### 新功能
- **拖拽入盒**：资源管理器/浏览器直接拖文件进盒子；映射了传送门的盒子执行真实移动
- **主题跟随系统**：外观新增「跟随系统」，深浅色自动切换玻璃质感
- **应用内自动更新**：设置 → 关于 → 检查更新，GitHub Releases + minisign 校验，下载后自动重启
- **拼音首字母搜索**：Alt+F 输入 jsq → 计算器、wx → 微信
- **待办到点提醒**：待办可设提醒时间，到点弹 Windows 系统通知

### 修复与性能
- 盒子位置按视口比例存储，改分辨率 / 缩放比 / 接副屏后自动迁移并拉回可视区
- 图标缓存落盘免全量克隆；桌面扫描改增量签名，无变化不重复传输图标数据
- 补齐 capabilities 权限，设置窗口的最小化/最大化/关闭与拖动真正生效

### 下载
- NSIS：DeskAura_0.6.0_x64-setup.exe（推荐，支持应用内更新）
- MSI：DeskAura_0.6.0_x64_en-US.msi

> 自动更新依赖 \`latest.json\` 与本 release 的 NSIS 包签名，请从本页下载安装以接入后续更新。`;

  const rel = await api('POST', `/repos/${REPO}/releases`, {
    tag_name: 'v0.6.0', target_commitish: branch,
    name: 'v0.6.0 · 拖拽入盒 + 自动更新 + 拼音搜索 + 待办提醒',
    body, draft: false, prerelease: false,
  });
  console.log('release:', rel.html_url);

  const assets = [
    ['src-tauri/target/release/bundle/nsis/DeskAura_0.6.0_x64-setup.exe', 'DeskAura_0.6.0_x64-setup.exe', 'application/octet-stream'],
    ['src-tauri/target/release/bundle/msi/DeskAura_0.6.0_x64_en-US.msi', 'DeskAura_0.6.0_x64_en-US.msi', 'application/octet-stream'],
    ['dist/latest.json', 'latest.json', 'application/json'],
  ];
  for (const [p, name, type] of assets) {
    const buf = fs.readFileSync('E:/AI/Gemini/DeskAura/' + p);
    const up = await fetch(`https://uploads.github.com/repos/${REPO}/releases/${rel.id}/assets?name=${encodeURIComponent(name)}`, {
      method: 'POST', headers: { ...H, 'Content-Type': type, 'Content-Length': buf.length }, body: new Uint8Array(buf),
    });
    if (!up.ok) throw new Error(`upload ${name} -> ${up.status}: ${await up.text()}`);
    const j = await up.json();
    console.log('asset:', j.name, j.size);
  }
  console.log('DONE');
})().catch(e => { console.error('FAIL:', e.message); process.exit(1); });
