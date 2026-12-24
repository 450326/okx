// Package the Rust native binary without the legacy desktop backend.
const fs = require('node:fs');
const path = require('node:path');
const {execFileSync} = require('node:child_process');
const {makensis, sha256} = require('../desktop/scripts/download');
const native = path.resolve(__dirname, '../native');
const version = fs.readFileSync(path.join(native, 'Cargo.toml'), 'utf8')
  .match(/^version = "(\d+\.\d+\.\d+-alpha\.(\d+))"$/m);
if (!version) throw new Error('Expected native x.y.z-alpha.n');
const dest = path.resolve(process.argv[2] || path.join(native, 'output', 'windows'));
const exe = path.join(process.env.CARGO_TARGET_DIR || path.join(native, 'target'), 'release', 'okx-native.exe');
fs.mkdirSync(dest, {recursive:true});
execFileSync('cargo', ['build','--release','--locked','--bin','okx-native'], {cwd:native,stdio:'inherit'});
execFileSync(makensis(), ['/V2','/INPUTCHARSET','UTF8','/DVERSION='+version[1],
  '/DFILEVERSION='+version[1].replace('-alpha.', '.'), '/DDEST='+dest, '/DEXE='+path.resolve(exe),
  path.join(__dirname,'native-windows.nsi')], {stdio:'inherit'});
const name = 'OKX-Native-'+version[1]+'-windows-x64-setup.exe';
const file = path.join(dest,name);
fs.writeFileSync(file+'.sha256',sha256(file)+'  '+name+'\n');
console.log(file);
