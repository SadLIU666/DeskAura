#!/usr/bin/env node
/**
 * 版本号一致性校验（零依赖，纯 Node）
 *
 * 发版时要手工同步 5 处版本号，漏一处就会出现「仓库标了 v0.7.18 但下载链接还指向旧版本」
 * 这类问题。这里把「哪些地方必须等于同一个版本号」写成断言：
 *
 *   1. src-tauri/tauri.conf.json          .version
 *   2. src-tauri/Cargo.toml                [package] version
 *   3. src-tauri/Cargo.lock                deskaura 包 version
 *   4. README.md                           下载链接里的 vX.Y.Z 与文件名里的 X.Y.Z
 *   5. dist/winget/*.yaml                  PackageVersion 与 InstallerUrl
 *
 * 以 tauri.conf.json 为唯一真源（打包与自动更新都读它），其余必须一致。
 *
 * 用法：node tests/version-check.js
 */
const fs = require('fs');
const path = require('path');

const ROOT = path.resolve(__dirname, '..');
const CONF = path.join(ROOT, 'src-tauri', 'tauri.conf.json');
const CARGO_TOML = path.join(ROOT, 'src-tauri', 'Cargo.toml');
const CARGO_LOCK = path.join(ROOT, 'src-tauri', 'Cargo.lock');
const README = path.join(ROOT, 'README.md');
const WINGET_DIR = path.join(ROOT, 'dist', 'winget');

const errors = [];
const fail = (msg) => errors.push(msg);

function read(file) {
  if (!fs.existsSync(file)) {
    fail(`缺少文件：${path.relative(ROOT, file)}`);
    return null;
  }
  return fs.readFileSync(file, 'utf8');
}

// 1. tauri.conf.json —— 真源
const confText = read(CONF);
let expected = null;
if (confText) {
  try {
    expected = JSON.parse(confText).version;
  } catch (e) {
    fail(`tauri.conf.json 不是合法 JSON：${e.message}`);
  }
  if (!expected) fail('tauri.conf.json 缺少 version 字段');
}

if (!expected) {
  console.error('\n版本校验失败：\n' + errors.map((e) => '✗ ' + e).join('\n'));
  process.exit(1);
}

// 2. Cargo.toml —— 只看 [package] 段，避免误伤依赖版本
const toml = read(CARGO_TOML);
if (toml) {
  const pkg = toml.split(/^\[/m).find((s) => /^\s*package\s*\]/.test(s) || s.startsWith('package]'));
  const m = pkg && pkg.match(/^\s*version\s*=\s*"([^"]+)"/m);
  if (!m) fail('Cargo.toml 的 [package] 段缺少 version');
  else if (m[1] !== expected) fail(`Cargo.toml version = ${m[1]}，应为 ${expected}`);
}

// 3. Cargo.lock —— deskaura 自身条目
const lock = read(CARGO_LOCK);
if (lock) {
  const m = lock.match(/name = "deskaura"\s*\r?\nversion = "([^"]+)"/);
  if (!m) fail('Cargo.lock 缺少 deskaura 包条目');
  else if (m[1] !== expected) fail(`Cargo.lock deskaura version = ${m[1]}，应为 ${expected}（跑一次 cargo build 即可同步）`);
}

// 4. README 下载链接
const readme = read(README);
if (readme) {
  const links = [...readme.matchAll(/releases\/download\/v(\d+\.\d+\.\d+)\/DeskAura_(\d+\.\d+\.\d+)_x64/g)];
  if (!links.length) {
    fail('README.md 里没找到 releases/download 下载链接');
  } else {
    links.forEach((m, i) => {
      if (m[1] !== expected) fail(`README.md 第 ${i + 1} 个下载链接的 tag 是 v${m[1]}，应为 v${expected}`);
      if (m[2] !== expected) fail(`README.md 第 ${i + 1} 个下载链接的文件名版本是 ${m[2]}，应为 ${expected}`);
    });
  }
  // 最新版本必须有更新说明小节
  if (!new RegExp(`^## v${expected.replace(/\./g, '\\.')}\\b`, 'm').test(readme)) {
    fail(`README.md 缺少「## v${expected}」更新说明小节`);
  }
}

// 5. winget 清单
if (fs.existsSync(WINGET_DIR)) {
  const yamls = fs.readdirSync(WINGET_DIR).filter((f) => f.endsWith('.yaml'));
  if (!yamls.length) fail('dist/winget 下没有 yaml 清单');
  for (const f of yamls) {
    const text = fs.readFileSync(path.join(WINGET_DIR, f), 'utf8');
    const pv = text.match(/^PackageVersion:\s*(\S+)/m);
    if (pv && pv[1] !== expected) fail(`dist/winget/${f} PackageVersion = ${pv[1]}，应为 ${expected}`);
    for (const m of text.matchAll(/releases\/download\/v(\d+\.\d+\.\d+)\/DeskAura_(\d+\.\d+\.\d+)_x64/g)) {
      if (m[1] !== expected) fail(`dist/winget/${f} InstallerUrl tag 是 v${m[1]}，应为 v${expected}`);
      if (m[2] !== expected) fail(`dist/winget/${f} InstallerUrl 文件名版本是 ${m[2]}，应为 ${expected}`);
    }
  }
  const installer = path.join(WINGET_DIR, 'SadLIU666.DeskAura.installer.yaml');
  if (fs.existsSync(installer)) {
    const text = fs.readFileSync(installer, 'utf8');
    if (!/^\s*InstallerSha256:\s*[0-9A-Fa-f]{64}\s*$/m.test(text)) {
      fail('dist/winget/SadLIU666.DeskAura.installer.yaml 的 InstallerSha256 不是 64 位十六进制');
    }
  }
} else {
  fail('缺少 dist/winget 目录');
}

if (errors.length) {
  console.error('\n版本校验失败：\n' + errors.map((e) => '✗ ' + e).join('\n'));
  process.exit(1);
}
console.log(`版本校验通过：${expected}（tauri.conf.json / Cargo.toml / Cargo.lock / README / winget 全部一致）`);
