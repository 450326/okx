const fs = require('node:fs');
const path = require('node:path');
const { nodeRuntime } = require('./download');
const { buildSync } = require('esbuild');
const root = path.resolve(__dirname, '../..');

function prepare(stage) {
  const frontend = path.join(stage, 'frontend');
  const assets = path.join(frontend, 'assets');
  const dist = path.join(root, 'frontend/dist');
  fs.mkdirSync(assets, { recursive: true });
  if (fs.realpathSync(assets) !== path.resolve(assets)) throw new Error('Unexpected staging symlink');
  if (process.platform === 'win32') nodeRuntime(stage);
  fs.copyFileSync(path.join(dist, 'index.html'), path.join(frontend, 'index.html'));
  for (const file of fs.readdirSync(assets)) {
    if (/\.(js|css)$/.test(file)) fs.unlinkSync(path.join(assets, file));
  }
  for (const item of fs.readdirSync(path.join(dist, 'assets'), { withFileTypes: true })) {
    if (!item.isFile() || !/\.(js|css)$/.test(item.name)) throw new Error('Unexpected asset: ' + item.name);
    fs.copyFileSync(path.join(dist, 'assets', item.name), path.join(assets, item.name));
  }
  // Bundle Nest's compiled JS so TypeScript decorator metadata is preserved.
  buildSync({
    entryPoints: [path.join(__dirname, 'backend.cjs')],
    outfile: path.join(stage, 'backend.cjs'),
    platform: 'node', target: 'node22', bundle: true, format: 'cjs',
    keepNames: true, minify: true, legalComments: 'eof',
    external: ['@nestjs/microservices', 'class-transformer/storage', 'bufferutil', 'utf-8-validate'],
  });
}
module.exports = prepare;
if (require.main === module) prepare(path.join(root, 'desktop/release/windows-x64'));
