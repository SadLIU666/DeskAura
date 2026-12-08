#!/usr/bin/env node
/**
 * 前端零依赖静态检查（不引入 ESLint / npm 依赖，保持项目「node 直接跑」的风格）
 *
 * 检查项：
 *   1. 语法：对每个前端脚本执行 `node --check`
 *   2. 加载清单：index.html 引用的脚本必须存在；src/js 下的脚本必须被引用
 *   3. 重复声明：经典脚本共享全局作用域，同名顶层声明会互相覆盖 —— 直接报错
 *   4. 模块契约：每个脚本都要 declareModule，且依赖必须已声明
 *   5. 调试残留：console.log / console.debug / debugger
 *
 * 用法：node tests/frontend/lint.js
 */
const fs = require('fs');
const path = require('path');
const { spawnSync } = require('child_process');

const ROOT = path.resolve(__dirname, '..', '..');
const SRC = path.join(ROOT, 'src');
const JS_DIR = path.join(SRC, 'js');
const INDEX = path.join(SRC, 'index.html');

const errors = [];
const warnings = [];
const fail = (msg) => errors.push(msg);

function listJs(dir) {
  return fs.readdirSync(dir)
    .filter((f) => f.endsWith('.js'))
    .map((f) => path.join(dir, f));
}

// 1. 语法检查
const files = [path.join(SRC, 'pinyin.js'), ...listJs(JS_DIR)].filter((f) => fs.existsSync(f));
for (const file of files) {
  const r = spawnSync(process.execPath, ['--check', file], { encoding: 'utf8' });
  if (r.status !== 0) {
    fail(`语法错误 ${path.relative(ROOT, file)}\n${(r.stderr || '').trim()}`);
  }
}

// 2. 加载清单
const html = fs.readFileSync(INDEX, 'utf8');
const declaredScripts = [...html.matchAll(/<script\s+src="([^"]+)"/g)].map((m) => m[1]);
for (const rel of declaredScripts) {
  if (!fs.existsSync(path.join(SRC, rel))) fail(`index.html 引用了不存在的脚本：${rel}`);
}
for (const file of files) {
  const rel = path.relative(SRC, file).replace(/\\/g, '/');
  if (!declaredScripts.includes(rel)) fail(`脚本未被 index.html 加载：${rel}`);
}
for (const mod of ['js/modules.js', 'pinyin.js']) {
  if (!declaredScripts.includes(mod)) fail(`index.html 缺少基础脚本：${mod}`);
}

// 3 & 4. 顶层声明与模块契约
const declRe = /^\s{0,2}(?:async\s+function|function|const|let|var)\s+([A-Za-z_$][\w$]*)/;
const moduleRe = /^\s{0,2}declareModule\(\s*['"]([^'"]+)['"]\s*,\s*\[([^\]]*)\]\s*\)/;
const owners = new Map();
const declaredModules = new Map();

for (const file of files) {
  const rel = path.relative(ROOT, file).replace(/\\/g, '/');
  const lines = fs.readFileSync(file, 'utf8').split(/\r?\n/);
  let hasModule = false;
  lines.forEach((line, i) => {
    const dm = line.match(moduleRe);
    if (dm) {
      hasModule = true;
      const name = dm[1];
      if (declaredModules.has(name)) fail(`模块重复声明：${name}（${rel}）`);
      const deps = dm[2].split(',').map((s) => s.trim().replace(/^['"]|['"]$/g, '')).filter(Boolean);
      declaredModules.set(name, { file: rel, deps });
    }
    const m = line.match(declRe);
    if (!m) return;
    const ident = m[1];
    const prev = owners.get(ident);
    if (prev) {
      fail(`顶层标识符重复声明：${ident}\n  ${prev} 与 ${rel}:${i + 1}`);
    } else {
      owners.set(ident, `${rel}:${i + 1}`);
    }
  });
  if (!['pinyin.js', 'modules.js'].includes(path.basename(file)) && !hasModule) {
    fail(`缺少 declareModule 声明：${rel}`);
  }
}

for (const [name, info] of declaredModules) {
  for (const dep of info.deps) {
    if (dep === 'modules') continue;
    if (!declaredModules.has(dep)) fail(`模块 ${name} 依赖未声明的模块：${dep}（${info.file}）`);
  }
}

// 5. 调试残留
for (const file of files) {
  const rel = path.relative(ROOT, file).replace(/\\/g, '/');
  fs.readFileSync(file, 'utf8').split(/\r?\n/).forEach((line, i) => {
    if (/console\.(log|debug)\s*\(/.test(line) || /^\s*debugger\s*;?\s*$/.test(line)) {
      warnings.push(`调试残留 ${rel}:${i + 1}: ${line.trim()}`);
    }
  });
}

for (const w of warnings) console.warn('⚠ ' + w);
if (errors.length) {
  console.error('\n前端检查失败：\n' + errors.map((e) => '✗ ' + e).join('\n'));
  process.exit(1);
}
console.log(`前端检查通过：${files.length} 个脚本，${declaredModules.size} 个模块，0 个重复顶层声明`);
