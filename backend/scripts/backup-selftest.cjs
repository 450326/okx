// 只用临时数据目录、临时密钥和已编译的后端，不打开开发数据。
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { randomBytes } = require('node:crypto');
const { DatabaseSync } = require('node:sqlite');

const dist = path.resolve(__dirname, '../dist');
const cli = path.join(dist, 'backup/cli.js');

function fixture(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'okx-backup-test-'));
  const data = path.join(root, '测试 data');
  const dir = path.join(root, '备份');
  fs.mkdirSync(data);
  t.after(() => fs.rmSync(root, { recursive: true, force: true, maxRetries: 3 }));
  const env = {
    ...process.env, NODE_ENV: 'production', OKX_DATA_DIR: data, OKX_BACKUP_DIR: dir,
    ACCOUNT_ENCRYPTION_KEY: randomBytes(32).toString('hex'), AUTH_JWT_SECRET: randomBytes(48).toString('hex'),
    OKX_BACKUP_INTERVAL_HOURS: '6', OKX_BACKUP_KEEP: '2', OKX_BACKUP_ENABLED: '',
    OKX_DESKTOP: '', OKX_SEED_DEMO_ACCOUNTS: 'false', OKX_SUPER_EMAIL: '', OKX_SUPER_PASSWORD: '',
  };
  function run(args, overrides = {}, success = true) {
    const child = spawnSync(process.execPath, args, {
      cwd: root, env: { ...env, ...overrides }, encoding: 'utf8', timeout: 20000, windowsHide: true,
    });
    assert.ifError(child.error);
    assert.equal(child.status, success ? 0 : 1, child.stderr + child.stdout);
    return child.stdout;
  }
  const backups = () => fs.existsSync(dir) ? fs.readdirSync(dir)
    .filter(name => /^okx-.*\.okxbak$/.test(name)).sort().map(name => path.join(dir, name)) : [];
  return { root, data, dir, env, run, backups };
}

function sampleDB(data) {
  const db = new DatabaseSync(path.join(data, 'app.db'));
  db.exec(`PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
    CREATE TABLE users (id TEXT); CREATE TABLE refresh_tokens(id);
    CREATE TABLE sim_accounts(id); CREATE TABLE sim_ledger(id); CREATE TABLE live_orders(id);
    INSERT INTO users VALUES('committed');`);
  return db;
}

test('真实 Nest 后端首次启动自动备份，重启不重复，过期补做，开发及桌面禁用', t => {
  const { run, backups, root } = fixture(t);
  const script = `
    const { NestFactory } = require(${JSON.stringify(require.resolve('@nestjs/core'))});
    const { AppModule } = require(${JSON.stringify(path.join(dist, 'app.module.js'))});
    (async () => {
      const app = await NestFactory.createApplicationContext(AppModule, { logger: ['error'] });
      await new Promise(resolve => setTimeout(resolve, 350));
      await app.close();
    })().catch(e => { console.error(e); process.exitCode = 1; });`;
  run(['-e', script], { NODE_ENV: 'development' });
  run(['-e', script], { OKX_DESKTOP: '1' });
  run(['-e', script], { OKX_BACKUP_ENABLED: 'false' });
  assert.equal(backups().length, 0);
  run(['-e', script]);
  const [first] = backups();
  assert.ok(first);
  run(['-e', script]);
  assert.deepEqual(backups(), [first]);
  fs.utimesSync(first, new Date(0), new Date(0));
  run(['-e', script]);
  assert.equal(backups().length, 2);
  const target = path.join(root, 'restored');
  run([cli, 'restore', first, target]);
  run(['-e', script], { OKX_DATA_DIR: target, OKX_BACKUP_ENABLED: 'false' });
});

test('后端持续运行时按剩余间隔触发下一次备份', t => {
  const { data, run, backups } = fixture(t);
  sampleDB(data).close();
  run([cli, 'create']);
  const [first] = backups();
  run(['-e', `
    const fs = require('node:fs');
    const { BackupService } = require(${JSON.stringify(path.join(dist, 'backup/backup.service.js'))});
    const service = new BackupService();
    const dir = process.env.OKX_BACKUP_DIR;
    const count = () => fs.readdirSync(dir).filter(name => name.endsWith('.okxbak')).length;
    // 只改测试文件的时间，使下一次备份在 500ms 后到期。
    const old = new Date(Date.now() - 6 * 3600000 + 500);
    fs.utimesSync(${JSON.stringify(first)}, old, old);
    service.onApplicationBootstrap();
    setTimeout(() => require('node:assert/strict').equal(count(), 1), 100);
    const start = Date.now();
    const timer = setInterval(() => {
      if (Date.now() - start > 8000) throw new Error('未按时自动备份');
      if (count() === 2) {
        clearInterval(timer);
        service.onModuleDestroy();
      }
    }, 100);`]);
  assert.equal(backups().length, 2);
  run([cli, 'verify', backups()[1]]);
});

test('在线备份读取 WAL 已提交内容，排除未提交事务和独立密钥，恢复不覆盖已有目录', t => {
  const { root, data, env, run, backups } = fixture(t);
  const files = ['account-mode.json', 'account-mode-u_1.json', 'notifications-u_1.json'];
  for (const file of files) fs.writeFileSync(path.join(data, file), '{"version":1}');
  for (const file of ['auth-secret.key', 'account-encryption.key', 'other.json', '.env', 'accounts.json.tmp']) {
    fs.writeFileSync(path.join(data, file), 'excluded');
  }
  const cryptoPath = path.join(dist, 'modules/account/account-crypto.service.js');
  run(['-e', `
    const {AccountCryptoService} = require(${JSON.stringify(cryptoPath)});
    const service = new AccountCryptoService();
    const account = {id:'a',userId:'u_1',exchange:'okx'};
    for (const name of ['apiKey','apiSecret','passphrase']) account[name+'Cipher'] = service.encrypt('fake', 'a:u_1:okx:'+name);
    require('fs').writeFileSync(require('path').join(process.env.OKX_DATA_DIR,'accounts.json'),JSON.stringify([account]));`]);
  const source = sampleDB(data);
  try {
    source.exec("BEGIN IMMEDIATE; INSERT INTO users VALUES('uncommitted')");
    run([cli, 'create']);
    assert.equal(source.prepare("SELECT count(*) AS n FROM sqlite_master WHERE name='_okx_backup_files'").get().n, 0);
    source.exec('ROLLBACK');
  } finally { source.close(); }
  const [file] = backups();
  assert.ok(file);
  assert.ok(!fs.readFileSync(file).includes('SQLite format'));
  if (process.platform !== 'win32') assert.equal(fs.statSync(file).mode & 0o777, 0o600);
  run([cli, 'verify', file], { ACCOUNT_ENCRYPTION_KEY: Buffer.from(env.ACCOUNT_ENCRYPTION_KEY, 'hex').toString('base64') });
  run([cli, 'restore', file, data], {}, false);
  const target = path.join(root, 'recovery');
  run([cli, 'restore', file, target]);
  assert.deepEqual(fs.readdirSync(target).sort(), [...files, 'accounts.json', 'app.db'].sort());
  for (const name of [...files, 'accounts.json']) {
    assert.deepEqual(fs.readFileSync(path.join(target, name)), fs.readFileSync(path.join(data, name)));
  }
  const restored = new DatabaseSync(path.join(target, 'app.db'), { readOnly: true });
  try {
    assert.deepEqual(restored.prepare('SELECT id FROM users').all().map(row => row.id), ['committed']);
    assert.equal(restored.prepare("SELECT count(*) AS n FROM sqlite_master WHERE name='_okx_backup_files'").get().n, 0);
  } finally { restored.close(); }
});

test('错误密钥、截断和篡改的备份不能恢复，且不残留目标或明文临时目录', t => {
  const { root, data, run, backups } = fixture(t);
  sampleDB(data).close();
  run([cli, 'create']);
  const [file] = backups();
  const target = path.join(root, 'broken');
  run([cli, 'restore', file, target], { ACCOUNT_ENCRYPTION_KEY: randomBytes(32).toString('hex') }, false);
  const buf = fs.readFileSync(file);
  buf[30] ^= 1;
  fs.writeFileSync(file, buf);
  run([cli, 'restore', file, target], {}, false);
  fs.truncateSync(file, 10);
  run([cli, 'restore', file, target], {}, false);
  assert.equal(fs.existsSync(target), false);
  assert.ok(!fs.readdirSync(root).some(name => name.startsWith('.restore-')));
});

test('更换密钥不清理其他密钥下的备份，旧密钥仍能恢复', t => {
  const { data, run, backups } = fixture(t);
  sampleDB(data).close();
  run([cli, 'create']);
  const [original] = backups();
  const rotated = { ACCOUNT_ENCRYPTION_KEY: randomBytes(32).toString('hex'), OKX_BACKUP_KEEP: '1' };
  run([cli, 'auto'], rotated);
  assert.equal(backups().length, 2);
  run([cli, 'create'], rotated);
  assert.equal(backups().length, 2);
  run([cli, 'verify', original]);
  run([cli, 'verify', original], rotated, false);
});

test('只轮换已完成的备份，失败及并发时保留原件，缺少数据库时不建空库', t => {
  const { data, dir, run, backups } = fixture(t);
  run([cli, 'create'], {}, false);
  assert.equal(fs.existsSync(path.join(data, 'app.db')), false);
  sampleDB(data).close();
  run([cli, 'create']);
  const [first] = backups();
  const foreign = path.join(dir, 'manual.okxbak');
  fs.writeFileSync(foreign, 'keep');
  run([cli, 'create']);
  run([cli, 'create']);
  const saved = backups();
  assert.equal(saved.length, 2);
  assert.ok(!fs.existsSync(first));
  const lock = new DatabaseSync(path.join(data, '.backup.lock'));
  try {
    lock.exec('BEGIN EXCLUSIVE');
    run([cli, 'create'], {}, false);
  } finally { lock.close(); }
  run([cli, 'create'], { OKX_BACKUP_KEEP: '0' }, false);
  fs.writeFileSync(path.join(data, 'accounts.json'), '[{"apiSecret":"test-only"}]');
  run([cli, 'create'], {}, false);
  assert.deepEqual(backups(), saved);
  assert.equal(fs.readFileSync(foreign, 'utf8'), 'keep');
  assert.ok(!fs.readdirSync(dir).some(name => name.endsWith('.partial')));
  assert.ok(!fs.readdirSync(data).some(name => name.startsWith('.backup-')));
});
