import * as fs from 'node:fs';
import * as path from 'node:path';
import { createCipheriv, createDecipheriv, hkdfSync, randomBytes } from 'node:crypto';
import { pipeline } from 'node:stream/promises';
import { createGunzip, createGzip } from 'node:zlib';
import { DatabaseSync } from 'node:sqlite';
import { decodeAccountKey } from '../common/account-key';

// 文件布局：版本标识、12 字节随机 IV、加密的 gzip 快照、16 字节 GCM 标签。
const MAGIC = Buffer.from('OKXBAK1\n');
const HEADER = MAGIC.length + 12;
const TAG = 16;
const FILE = /^(accounts|account-mode(?:-[A-Za-z0-9_-]+)?|notifications-[A-Za-z0-9_-]+)\.json$/;

function backupKey() {
  const key = decodeAccountKey(process.env.ACCOUNT_ENCRYPTION_KEY || '');
  return Buffer.from(hkdfSync('sha256', key, MAGIC, 'okx/sqlite-backup', 32));
}

function checkDatabase(db: DatabaseSync) {
  const results = db.prepare('PRAGMA integrity_check').all();
  if (results.length !== 1 || results[0].integrity_check !== 'ok') {
    throw new Error('SQLite 完整性检查未通过');
  }
  // 空库或其他 SQLite 文件也可能通过 integrity_check。
  for (const table of ['users', 'refresh_tokens', 'live_orders', 'sim_accounts', 'sim_ledger']) {
    db.prepare(`SELECT 1 FROM ${table} LIMIT 0`).get();
  }
}

function checkJson(name: string, content: string) {
  if (!FILE.test(name)) throw new Error('备份中包含不支持的文件名');
  let value;
  try {
    value = JSON.parse(content);
  } catch {
    throw new Error(`无法解析 ${name}`);
  }
  if (name === 'accounts.json') {
    if (!Array.isArray(value) || value.some(item => !item?.apiKeyCipher || !item.apiSecretCipher ||
        !item.passphraseCipher || 'apiKey' in item || 'apiSecret' in item || 'passphrase' in item)) {
      throw new Error('账户文件未完成加密迁移，请先检查 accounts.json');
    }
  } else if (!value || typeof value !== 'object' || Array.isArray(value)) {
    throw new Error(`无效的 ${name}`);
  }
}

function snapshot(data: string, file: string) {
  const source = path.join(data, 'app.db');
  if (!fs.lstatSync(source).isFile()) throw new Error('app.db 不是普通文件');
  const live = new DatabaseSync(source, { readOnly: true });
  try {
    // SQLite 在线快照包含已提交到 WAL 的数据。整个操作只在独立进程执行。
    live.exec('PRAGMA busy_timeout = 5000');
    live.prepare('VACUUM INTO ?').run(file);
  } finally {
    live.close();
  }

  // 附件表只建在快照中。恢复时重新核对文件白名单并移除此表。
  const db = new DatabaseSync(file);
  try {
    db.exec('PRAGMA journal_mode = DELETE; BEGIN; CREATE TABLE _okx_backup_files (name TEXT PRIMARY KEY, content TEXT NOT NULL)');
    const add = db.prepare('INSERT INTO _okx_backup_files VALUES (?, ?)');
    for (const entry of fs.readdirSync(data, { withFileTypes: true })) {
      if (!FILE.test(entry.name)) continue;
      if (!entry.isFile()) throw new Error(`拒绝非普通文件 ${entry.name}`);
      const content = fs.readFileSync(path.join(data, entry.name), 'utf8');
      checkJson(entry.name, content);
      add.run(entry.name, content);
    }
    db.exec('COMMIT');
    checkDatabase(db);
  } finally {
    db.close();
  }
}

export async function writeArchive(data: string, destination: string) {
  const key = backupKey();
  const scratch = fs.mkdtempSync(path.join(data, '.backup-'));
  try {
    const file = path.join(scratch, 'app.db');
    snapshot(data, file);
    const iv = randomBytes(12);
    const cipher = createCipheriv('aes-256-gcm', key, iv);
    cipher.setAAD(MAGIC);
    fs.writeFileSync(destination, Buffer.concat([MAGIC, iv]), { flag: 'wx', mode: 0o600 });
    await pipeline(fs.createReadStream(file), createGzip(), cipher,
      fs.createWriteStream(destination, { flags: 'a' }));
    fs.appendFileSync(destination, cipher.getAuthTag(), { flush: true });
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
}

function readMetadata(archive: string) {
  const header = Buffer.alloc(HEADER);
  const tag = Buffer.alloc(TAG);
  const fd = fs.openSync(archive, 'r');
  try {
    const end = fs.fstatSync(fd).size - TAG;
    if (end <= HEADER || fs.readSync(fd, header, 0, HEADER, 0) !== HEADER ||
        !header.subarray(0, MAGIC.length).equals(MAGIC) || fs.readSync(fd, tag, 0, TAG, end) !== TAG) {
      throw new Error('无效或不完整的备份');
    }
    return { iv: header.subarray(MAGIC.length), tag, end };
  } finally {
    fs.closeSync(fd);
  }
}

// 仅在身份验证、SQLite 检查和所有附件校验完成后才发布新目录。
export async function readArchive(archive: string, parent: string, target?: string) {
  if (target && fs.existsSync(target)) throw new Error('目标已存在，请使用新的恢复目录');
  const { iv, tag, end } = readMetadata(archive);
  const decipher = createDecipheriv('aes-256-gcm', backupKey(), iv);
  decipher.setAAD(MAGIC);
  decipher.setAuthTag(tag);
  const scratch = fs.mkdtempSync(path.join(parent, '.restore-'));
  try {
    const file = path.join(scratch, 'app.db');
    const compressed = path.join(scratch, 'snapshot.gz');
    // 先校验认证标签再解压，损坏或密钥不匹配的归档不会被 SQLite 打开。
    await pipeline(fs.createReadStream(archive, { start: HEADER, end: end - 1 }), decipher,
      fs.createWriteStream(compressed, { flags: 'wx', mode: 0o600 }));
    await pipeline(fs.createReadStream(compressed), createGunzip(),
      fs.createWriteStream(file, { flags: 'wx', mode: 0o600 }));
    fs.unlinkSync(compressed);

    const db = new DatabaseSync(file);
    try {
      checkDatabase(db);
      for (const row of db.prepare('SELECT name, content FROM _okx_backup_files').iterate()) {
        const name = String(row.name);
        const content = String(row.content);
        checkJson(name, content);
        if (target) fs.writeFileSync(path.join(scratch, name), content, { flag: 'wx', mode: 0o600 });
      }
      if (target) db.exec('DROP TABLE _okx_backup_files');
    } finally {
      db.close();
    }
    if (target) fs.renameSync(scratch, target);
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
}
