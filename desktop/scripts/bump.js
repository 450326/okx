const fs = require('node:fs');
const path = require('node:path');
process.chdir(path.join(__dirname, '..'));
const pkg = require('../package.json');
const old = pkg.version;
const [major, minor, patch] = old.split('.').map(Number);
pkg.version = [major, minor, patch + 1].join('.');
const files = ['Cargo.toml', 'Cargo.lock'].map(file => {
  const text = fs.readFileSync(file, 'utf8');
  const next = text.replace(/(name = "okx-trading"\r?\nversion = ")([^"]+)"/, (_, prefix, version) => {
    if (version !== old) throw new Error('Version mismatch: ' + file);
    return prefix + pkg.version + '"';
  });
  if (text === next) throw new Error('Missing version: ' + file);
  return [file, next];
});
for (const [file, body] of files) fs.writeFileSync(file, body);
fs.writeFileSync('package.json', JSON.stringify(pkg, null, 2) + '\n');
console.log('v' + pkg.version);
