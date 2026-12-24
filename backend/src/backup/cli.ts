import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { randomBytes } from 'node:crypto';
import { DatabaseSync } from 'node:sqlite';
import { DATA_DIR } from '../common/data-dir';
import { archivePrefix, archives, backupDir, keepCount, nextDelay } from './config';
import { readArchive, writeArchive } from './archive';

async function create(automatic: boolean) {
  const dir = backupDir();
  const keep = keepCount();
  if (!fs.existsSync(path.join(DATA_DIR, 'app.db'))) throw new Error('未找到 app.db，请核对 OKX_DATA_DIR');
  // 使用单独的 SQLite 文件作为跨进程锁。进程退出即释放，不锁交易数据库。
  const lock = new DatabaseSync(path.join(DATA_DIR, '.backup.lock'));
  try {
    lock.exec('BEGIN EXCLUSIVE');
    if (automatic && await nextDelay(dir) > 0) return;
    fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
    const stamp = new Date().toISOString().replace(/:/g, '-');
    const file = path.join(dir, `${archivePrefix()}${stamp}-${randomBytes(6).toString('hex')}.okxbak`);
    const temp = file + '.partial';
    try {
      await writeArchive(DATA_DIR, temp);
      // 发布前完整试解密、解压和查库，失败时不轮换旧备份。
      await readArchive(temp, DATA_DIR);
      fs.renameSync(temp, file);
    } finally {
      fs.rmSync(temp, { force: true });
    }
    console.log(`已生成并验证备份 ${file}`);
    const previous = (await archives(dir)).filter(name => name !== file);
    for (const expired of previous.slice(keep - 1)) fs.unlinkSync(expired);
  } finally {
    lock.close();
  }
}

async function main() {
  process.umask(0o077);
  const [action, ...args] = process.argv.slice(2);
  if ((action === 'create' || action === 'auto') && !args.length) return create(action === 'auto');
  if (action === 'verify' && args.length === 1) {
    await readArchive(args[0], os.tmpdir());
    console.log('备份解密和完整性检查通过');
    return;
  }
  if (action === 'restore' && args.length === 2) {
    const target = path.resolve(args[1]);
    await readArchive(args[0], path.dirname(target), target);
    console.log(`已恢复到新目录 ${target}，未切换运行中的后端`);
    return;
  }
  throw new Error('用法：node dist/backup/cli.js create | verify <备份> | restore <备份> <新目录>');
}

main().catch(error => {
  console.error('备份操作失败：', error.message);
  process.exitCode = 1;
});
