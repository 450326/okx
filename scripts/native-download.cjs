const fs = require('node:fs');
const path = require('node:path');
const { createHash } = require('node:crypto');
const { execFileSync } = require('node:child_process');

const cache = process.env.OKX_NATIVE_CACHE || path.join(__dirname, '../build/okx-native/installer-tools');
function sha256(file) {
  return createHash('sha256').update(fs.readFileSync(file)).digest('hex');
}

// Windows ships curl and tar. Only extract pinned archives after verifying their bytes.
function extract(url, checksum, files = []) {
  fs.mkdirSync(cache, { recursive: true });
  const zip = path.join(cache, path.basename(url));
  if (!fs.existsSync(zip) || sha256(zip) !== checksum) {
    execFileSync('curl.exe', ['-fsSL', '--retry', '3', '--proto', '=https', url, '-o', zip], { stdio: 'inherit' });
  }
  if (sha256(zip) !== checksum) throw new Error('SHA-256 mismatch: ' + zip);
  execFileSync('tar.exe', ['-xf', zip, '-C', cache, ...files], { stdio: 'inherit' });
}

function nodeRuntime(stage) {
  const name = 'node-v24.24.0-win-x64';
  extract('https://nodejs.org/dist/v24.24.0/' + name + '.zip',
    '97cde0e6f2bfc44422cdb37ea507ca06f257b8bd70852ee532d44684e46561fc',
    [name + '/node.exe', name + '/LICENSE']);
  fs.copyFileSync(path.join(cache, name, 'node.exe'), path.join(stage, 'node.exe'));
  fs.copyFileSync(path.join(cache, name, 'LICENSE'), path.join(stage, 'NODE-LICENSE.txt'));
}

function makensis() {
  if (process.env.MAKENSIS) return process.env.MAKENSIS;
  extract('https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.11/nsis-3.11.zip',
    'c7d27f780ddb6cffb4730138cd1591e841f4b7edb155856901cdf5f214394fa1');
  return path.join(cache, 'nsis-3.11', 'makensis.exe');
}

module.exports = { nodeRuntime, makensis, sha256 };
