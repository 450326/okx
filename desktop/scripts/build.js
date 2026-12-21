const fs = require('node:fs');
const path = require('node:path');
const { execFileSync, spawn } = require('node:child_process');
const prepare = require('./prepare-runtime');
const { makensis, sha256 } = require('./download');
const { version } = require('../package.json');

const cwd = path.resolve(__dirname, '..');
const release = path.join(cwd, 'release');
const stage = path.join(release, 'windows-x64');
const exe = 'okx-trading.exe';
const run = (file, args) => execFileSync(file, args, { cwd, stdio: 'inherit' });
if (process.platform !== 'win32' || process.arch !== 'x64') throw new Error('Windows x64 required');
run('cargo', ['build', '--release', '--locked']);
const metadata = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--locked'],
  { cwd, encoding: 'utf8', maxBuffer: 8 * 1024 * 1024 }));
const loader = metadata.packages.find(pkg => pkg.name === 'webview2-com-sys');
const app = metadata.packages.find(pkg => pkg.name === 'okx-trading');
if (!loader || app?.version !== version || !/^\d+\.\d+\.\d+$/.test(version)) {
  throw new Error('Check desktop/package.json and Cargo.toml version');
}
prepare(stage);
fs.copyFileSync(path.join(metadata.target_directory, 'release', exe), path.join(stage, exe));
fs.copyFileSync(path.join(path.dirname(loader.manifest_path), 'x64/WebView2Loader.dll'),
  path.join(stage, 'WebView2Loader.dll'));

if (process.argv.includes('--run')) {
  spawn(path.join(stage, exe), [], { cwd: stage, stdio: 'inherit' });
} else if (!process.argv.includes('--pack')) {
  run(makensis(), ['/V2', '/INPUTCHARSET', 'UTF8', '/DVERSION=' + version, 'installer.nsi']);
  const file = path.join(release, 'OKX-Trading-Setup-' + version + '.exe');
  const hash = sha256(file);
  fs.writeFileSync(file + '.sha256', hash + '  ' + path.basename(file) + '\n');
  console.log(file, fs.statSync(file).size, 'bytes\nSHA-256', hash);
}
