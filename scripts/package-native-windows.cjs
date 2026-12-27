// Package the Rust native binary as a Windows installer.
const fs = require('node:fs');
const path = require('node:path');
const {execFileSync} = require('node:child_process');
const native = path.resolve(__dirname, '../native');
const build = path.resolve(__dirname, '../build/okx-native');
const tmp = path.join(build,'tmp');
fs.mkdirSync(tmp,{recursive:true});
Object.assign(process.env,{
  TMP: tmp, TEMP: tmp, TMPDIR: tmp,
  CARGO_HOME: path.join(build,'cargo'), CARGO_TARGET_DIR: path.join(build,'target'),
  OKX_NATIVE_CACHE: path.join(build,'installer-tools')
});
if (fs.existsSync(path.join(build,'rustup','toolchains'))) process.env.RUSTUP_HOME=path.join(build,'rustup');
process.env.PATH=[path.join(build,'cargo/bin'),path.join(build,'mingw64/bin'),process.env.PATH].join(path.delimiter);
const {makensis, sha256} = require('./native-download.cjs');
require('./native-version.cjs').check();
const version = fs.readFileSync(path.join(native, 'Cargo.toml'), 'utf8')
  .match(/^version = "(\d+\.\d+\.\d+)"$/m);
if (!version) throw new Error('Expected native x.y.z');
const dest = path.resolve(process.argv[2] || path.join(native, 'output', 'agent-' + version[1]));
const exe = path.join(process.env.CARGO_TARGET_DIR, 'release', 'okx-native.exe');
fs.mkdirSync(dest, {recursive:true});
execFileSync('cargo', ['build','--release','--locked','--bin','okx-native'], {cwd:native,stdio:'inherit'});
execFileSync(makensis(), ['/V2','/INPUTCHARSET','UTF8','/DVERSION='+version[1],
  '/DFILEVERSION='+version[1]+'.0', '/DDEST='+dest, '/DEXE='+path.resolve(exe),
  path.join(__dirname,'native-windows.nsi')], {stdio:'inherit'});
const name = 'OKX-AI-Agent-'+version[1]+'-windows-x64-setup.exe';
const file = path.join(dest,name);
fs.writeFileSync(file+'.sha256',sha256(file)+'  '+name+'\n');
console.log(file);
