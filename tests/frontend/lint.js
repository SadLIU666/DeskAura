#!/usr/bin/env node
/**
 * 前端零依赖静态检查（不引入 ESLint / npm 依赖，保持项目「node 直接跑」的风格）
 *
 * 检查项：
 *   1. 语法：对每个前端脚本执行 `node --check`
 *   2. 加载清单：页面引用的脚本必须存在；src/js 与 src 根下的脚本必须被某个页面引用
 *   3. 重复声明：经典脚本共享全局作用域，同名顶层声明会互相覆盖 —— 直接报错
 *   4. 模块契约：每个脚本都要 declareModule，且依赖必须已声明
 *   5. 调试残留：console.log / console.debug / debugger
 *
 * 第 3、4 项按页面分组：index.html 与 settings.html 是两个互不相干的全局作用域，
 * 两边各有一个 `showToast` / `invoke` 是完全正常的，跨页面判重只会误报。
 *
 * 用法：node tests/frontend/lint.js
 */
const fs = require('fs');
const path = require('path');
const { spawnSync } = require('child_process');

const ROOT = path.resolve(__dirname, '..', '..');
const SRC = path.join(ROOT, 'src');
const JS_DIR = path.join(SRC, 'js');
/** 每个页面各自是一个独立的全局作用域 */
const PAGES = ['index.html', 'settings.html'];
/** 不参与 declareModule 契约的基础脚本 */
const BASE_SCRIPTS = ['js/modules.js', 'pinyin.js'];

const errors = [];
const warnings = [];
const fail = (msg) => errors.push(msg);
const rel = (f) => path.relative(ROOT, f).replace(/\\/g, '/');

function listJs(dir) {
  return fs.readdirSync(dir)
    .filter((f) => f.endsWith('.js'))
    .map((f) => path.join(dir, f));
}

// 每个页面引用的脚本（绝对路径）
const pageScripts = new Map();
for (const page of PAGES) {
  const htmlPath = path.join(SRC, page);
  if (!fs.existsSync(htmlPath)) {
    fail(`缺少页面：${page}`);
    continue;
  }
  const html = fs.readFileSync(htmlPath, 'utf8');
  const refs = [...html.matchAll(/<script\s+src="([^"]+)"/g)].map((m) => m[1]);
  for (const r of refs) {
    if (!fs.existsSync(path.join(SRC, r))) fail(`${page} 引用了不存在的脚本：${r}`);
  }
  pageScripts.set(page, refs);
}

// 所有脚本：磁盘上的 + 页面引用的（去重）
const onDisk = [path.join(SRC, 'pinyin.js'), ...listJs(JS_DIR)].filter((f) => fs.existsSync(f));
const referenced = new Set();
for (const refs of pageScripts.values()) {
  for (const r of refs) referenced.add(path.normalize(path.join(SRC, r)));
}
const files = [...new Set([...onDisk, ...referenced])];

// 1. 语法检查
for (const file of files) {
  const r = spawnSync(process.execPath, ['--check', file], { encoding: 'utf8' });
  if (r.status !== 0) {
    fail(`语法错误 ${rel(file)}\n${(r.stderr || '').trim()}`);
  }
}

// 2. 加载清单：磁盘上的脚本必须被某个页面加载
for (const file of onDisk) {
  if (!referenced.has(path.normalize(file))) fail(`脚本未被任何页面加载：${rel(file)}`);
}
const indexRefs = pageScripts.get('index.html') || [];
for (const mod of BASE_SCRIPTS) {
  if (!indexRefs.includes(mod)) fail(`index.html 缺少基础脚本：${mod}`);
}

// 3 & 4. 顶层声明与模块契约（按页面分组）
const declRe = /^\s{0,2}(?:async\s+function|function|const|let|var)\s+([A-Za-z_$][\w$]*)/;
const moduleRe = /^\s{0,2}declareModule\(\s*['"]([^'"]+)['"]\s*,\s*\[([^\]]*)\]\s*\)/;

let moduleTotal = 0;
for (const [page, refs] of pageScripts) {
  const owners = new Map();
  const declaredModules = new Map();

  for (const ref of refs) {
    const file = path.join(SRC, ref);
    if (!fs.existsSync(file)) continue;
    const r = rel(file);
    const lines = fs.readFileSync(file, 'utf8').split(/\r?\n/);
    let hasModule = false;
    lines.forEach((line, i) => {
      const dm = line.match(moduleRe);
      if (dm) {
        hasModule = true;
        const name = dm[1];
        if (declaredModules.has(name)) fail(`模块重复声明：${name}（${r}）`);
        const deps = dm[2].split(',').map((s) => s.trim().replace(/^['"]|['"]$/g, '')).filter(Boolean);
        declaredModules.set(name, { file: r, deps });
      }
      const m = line.match(declRe);
      if (!m) return;
      const ident = m[1];
      const prev = owners.get(ident);
      if (prev) {
        fail(`顶层标识符重复声明（${page}）：${ident}\n  ${prev} 与 ${r}:${i + 1}`);
      } else {
        owners.set(ident, `${r}:${i + 1}`);
      }
    });
    if (!BASE_SCRIPTS.includes(ref) && !hasModule) {
      fail(`缺少 declareModule 声明：${r}`);
    }
  }

  for (const [name, info] of declaredModules) {
    for (const dep of info.deps) {
      if (dep === 'modules') continue;
      if (!declaredModules.has(dep)) fail(`模块 ${name} 依赖未声明的模块：${dep}（${info.file}）`);
    }
  }
  moduleTotal += declaredModules.size;
}

// 5. 调试残留
for (const file of files) {
  fs.readFileSync(file, 'utf8').split(/\r?\n/).forEach((line, i) => {
    if (/console\.(log|debug)\s*\(/.test(line) || /^\s*debugger\s*;?\s*$/.test(line)) {
      warnings.push(`调试残留 ${rel(file)}:${i + 1}: ${line.trim()}`);
    }
  });
}

for (const w of warnings) console.warn('⚠ ' + w);
if (errors.length) {
  console.error('\n前端检查失败：\n' + errors.map((e) => '✗ ' + e).join('\n'));
  process.exit(1);
}
console.log(`前端检查通过：${files.length} 个脚本，${pageScripts.size} 个页面，${moduleTotal} 个模块，0 个重复顶层声明`);
