const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const net = require('node:net');
const { once } = require('node:events');
const { spawn } = require('node:child_process');

const dir = path.resolve(process.argv[2] || path.join(__dirname, '../release/windows-x64'));
const root = fs.mkdtempSync(path.join(os.tmpdir(), 'okx-desktop-test-'));

async function run(conflict) {
  const temp = fs.mkdtempSync(path.join(root, 'profile-'));
  const child = spawn(path.join(dir, 'okx-trading.exe'), ['--smoke-test'], {
    windowsHide: true, cwd: dir, timeout: 45000,
    env: { ...process.env, TMP: temp, TEMP: temp, APPDATA: temp },
  });
  const [code] = await once(child, 'exit');
  const home = path.join(temp, 'okx-smoke-' + child.pid);
  if (conflict) {
    assert.equal(code, 1);
    assert.match(fs.readFileSync(path.join(home, 'logs/backend.log'), 'utf8'), /EADDRINUSE/);
    assert.equal(fs.existsSync(path.join(home, 'startup.json')), false);
    console.log('Port conflict correctly rejected');
    return;
  }
  assert.equal(code, 0, 'See ' + home);
  const report = JSON.parse(fs.readFileSync(path.join(home, 'startup.json'), 'utf8'));
  assert.equal(report.pause_start_restart, true);
  assert.ok(report.login_and_health_ms > 0);
  assert.ok(fs.existsSync(path.join(home, 'data/app.db')));
  console.log(report);
}

async function main() {
  const count = Number(process.argv[3] || 1);
  assert.ok(Number.isInteger(count) && count >= 1 && count <= 10);
  for (let i = 0; i < count; i++) await run(false);
  // Binding the same port checks that no child was left behind.
  const listener = net.createServer(socket => socket.end());
  listener.listen(3000, '127.0.0.1');
  await once(listener, 'listening');
  try { await run(true); } finally { listener.close(); }
  if (fs.realpathSync(path.dirname(root)) === fs.realpathSync(os.tmpdir()) &&
      !fs.lstatSync(root).isSymbolicLink() && path.basename(root).startsWith('okx-desktop-test-')) {
    // WebView2 finishes flushing its profile after the controller closes.
    await new Promise(resolve => setTimeout(resolve, 1800));
    await fs.promises.rm(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 });
  }
}
main().catch(error => { console.error(error, root); process.exitCode = 1; });
