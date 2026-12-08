#!/usr/bin/env node
/**
 * 前端回归测试运行器。
 *
 * 每个 suites/*.test.js 提供两段脚本：
 *   stub —— 在页面脚本之前注入，用假的 __TAURI__ 顶替真实后端（不读写磁盘、不碰桌面）；
 *   test —— 在 </body> 前注入，驱动界面并把结果写进 document.title（RESULT|k=v||k=v…）。
 *
 * 本脚本把两段注入 index.html 的副本，用本地 HTTP 服务提供给无头 Edge
 * （与 Tauri 的 http 源一致，file:// 下模块脚本会被 CORS 拦掉），
 * 再把每项结果与 baseline.json 逐项比对。
 *
 * 用法：
 *   node tests/frontend/run.js                     运行全部，与基线比对
 *   node tests/frontend/run.js --suite diy         只跑一个
 *   node tests/frontend/run.js --show              打印每项实测值（新套件先看清基线用）
 *   node tests/frontend/run.js --update-baseline   用当前结果覆盖基线
 *
 * 可用环境变量 EDGE_PATH 指定 msedge.exe 的位置。
 */
const fs = require('fs');
const http = require('http');
const os = require('os');
const path = require('path');
const { spawn } = require('child_process');

const ROOT = path.resolve(__dirname, '..', '..');
const SRC_DIR = path.join(ROOT, 'src');
const SUITE_DIR = path.join(__dirname, 'suites');
const BASELINE = path.join(__dirname, 'baseline.json');
const STUB_ANCHOR = '<script src="pinyin.js"></script>';

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.png': 'image/png',
  '.json': 'application/json; charset=utf-8',
};

function findEdge() {
  const candidates = [
    process.env.EDGE_PATH,
    'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe',
    'C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe',
  ].filter(Boolean);
  return candidates.find((p) => fs.existsSync(p));
}

/** 解析 title 里的 RESULT|k=v||k=v，得到 { ok, result, error } */
function parseTitle(dom) {
  const m = /<title>([\s\S]*?)<\/title>/i.exec(dom);
  const title = m ? m[1].trim() : '';
  if (title.startsWith('ERR|') || title.startsWith('REJ|')) return { ok: false, error: title };
  if (!title.startsWith('RESULT|')) return { ok: false, error: '页面没有输出结果（title=' + title.slice(0, 120) + '）' };
  const result = {};
  for (const pair of title.slice('RESULT|'.length).split('||')) {
    const i = pair.indexOf('=');
    result[i < 0 ? pair : pair.slice(0, i)] = i < 0 ? '' : pair.slice(i + 1);
  }
  return { ok: true, result };
}

function startServer(suites) {
  const server = http.createServer((req, res) => {
    // 用例页面的地址必须和真实的 index.html 相同（只靠查询参数区分），
    // 否则页面里的相对路径（js/*.js、styles.css）会解析到别的目录下
    const [urlPath, query] = req.url.split('?');
    const suiteName = new URLSearchParams(query || '').get('suite');
    if (urlPath === '/index.html' && suiteName && suites[suiteName]) {
      const s = suites[suiteName];
      let html = fs.readFileSync(path.join(SRC_DIR, 'index.html'), 'utf8');
      if (!html.includes(STUB_ANCHOR)) {
        res.writeHead(500);
        res.end('index.html 里找不到 ' + STUB_ANCHOR);
        return;
      }
      html = html.replace(STUB_ANCHOR, STUB_ANCHOR + '\n' + s.stub);
      html = html.replace('</body>', s.test + '\n</body>');
      res.writeHead(200, { 'Content-Type': MIME['.html'] });
      res.end(html);
      return;
    }
    const file = path.join(SRC_DIR, path.normalize(decodeURIComponent(urlPath)).replace(/^([/\\])+/, ''));
    // 只提供 src/ 目录内的文件
    if (!file.startsWith(SRC_DIR) || !fs.existsSync(file) || !fs.statSync(file).isFile()) {
      res.writeHead(404);
      res.end('not found');
      return;
    }
    res.writeHead(200, { 'Content-Type': MIME[path.extname(file).toLowerCase()] || 'application/octet-stream' });
    res.end(fs.readFileSync(file));
  });
  return new Promise((resolve) => server.listen(0, '127.0.0.1', () => resolve(server)));
}

// 必须用异步的 spawn：同步等待会卡住 Node 的事件循环，
// 本地 HTTP 服务就没法响应页面请求，Edge 和服务端会互相等到超时
function launchEdge(edge, url, profile) {
  return new Promise((resolve) => {
    const child = spawn(
      edge,
      [
        '--headless=new',
        '--disable-gpu',
        '--no-first-run',
        '--no-default-browser-check',
        '--user-data-dir=' + profile,
        '--virtual-time-budget=15000',
        '--dump-dom',
        url,
      ],
      { stdio: ['ignore', 'pipe', 'ignore'] }
    );
    let out = '';
    let settled = false;
    const done = (dom) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve(parseTitle(dom));
    };
    // 页面因弹窗等原因卡住时的兜底
    const timer = setTimeout(() => {
      child.kill();
      done('');
    }, 60000);
    child.stdout.setEncoding('utf8');
    child.stdout.on('data', (d) => (out += d));
    child.on('error', () => done(''));
    child.on('close', () => done(out));
  });
}

async function runSuite(edge, url) {
  // 每个用例用全新的配置目录，保证 localStorage 是干净的
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'deskaura-reg-'));
  try {
    return await launchEdge(edge, url, profile);
  } finally {
    fs.rmSync(profile, { recursive: true, force: true });
  }
}

async function main() {
  const args = process.argv.slice(2);
  const update = args.includes('--update-baseline');
  const show = args.includes('--show');
  const only = args.includes('--suite') ? args[args.indexOf('--suite') + 1] : null;

  const edge = findEdge();
  if (!edge) {
    console.error('找不到 msedge.exe，可用环境变量 EDGE_PATH 指定');
    process.exit(2);
  }

  const suites = {};
  const names = fs.readdirSync(SUITE_DIR).filter((f) => f.endsWith('.test.js')).map((f) => f.slice(0, -'.test.js'.length)).sort();
  for (const n of names) suites[n] = require(path.join(SUITE_DIR, n + '.test.js'));

  const baseline = fs.existsSync(BASELINE) ? JSON.parse(fs.readFileSync(BASELINE, 'utf8')) : {};
  const target = only ? [only] : names;
  if (only && !suites[only]) {
    console.error('没有这个用例：' + only + '（可选：' + names.join(', ') + '）');
    process.exit(2);
  }

  const server = await startServer(suites);
  const base = 'http://127.0.0.1:' + server.address().port;
  const collected = {};
  let failed = 0;

  try {
    for (const name of target) {
      const out = await runSuite(edge, base + '/index.html?suite=' + name);
      process.stdout.write('[' + name + '] ');
      if (!out.ok) {
        failed++;
        console.log('运行出错 → ' + out.error);
        continue;
      }
      collected[name] = out.result;
      if (show) {
        for (const k of Object.keys(out.result).sort()) console.log('    ' + k + ' = ' + out.result[k]);
      }
      const expected = baseline[name];
      if (!expected) {
        console.log(out.result ? '无基线，共 ' + Object.keys(out.result).length + ' 项' : '无基线');
        continue;
      }
      const keys = Array.from(new Set([...Object.keys(expected), ...Object.keys(out.result)]));
      const diffs = keys.filter((k) => String(expected[k]) !== String(out.result[k]));
      if (diffs.length === 0) {
        console.log('与基线一致，共 ' + keys.length + ' 项');
      } else {
        failed++;
        console.log('有 ' + diffs.length + ' 项与基线不同（共 ' + keys.length + ' 项）：');
        for (const k of diffs) {
          console.log('    ' + k + ': 基线=' + expected[k] + '  现在=' + out.result[k]);
        }
      }
    }
  } finally {
    server.close();
  }

  if (update) {
    for (const name of Object.keys(collected)) baseline[name] = collected[name];
    fs.writeFileSync(BASELINE, JSON.stringify(baseline, null, 2) + '\n');
    console.log('基线已更新：' + BASELINE);
  }
  process.exit(failed ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(2);
});
