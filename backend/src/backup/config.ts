import * as fs from 'node:fs';
import * as path from 'node:path';
import { createHmac } from 'node:crypto';
import { decodeAccountKey } from '../common/account-key';
import { DATA_DIR } from '../common/data-dir';

export function backupDir(): string {
  return path.resolve(process.env.OKX_BACKUP_DIR || path.join(DATA_DIR, 'backups'));
}

function setting(name: string, fallback: number, max: number): number {
  const value = Number(process.env[name] || fallback);
  if (!Number.isInteger(value) || value < 1 || value > max) {
    throw new Error(`${name} 必须是 1 到 ${max} 的整数`);
  }
  return value;
}

export const keepCount = () => setting('OKX_BACKUP_KEEP', 28, 3650);
export const intervalMs = () => setting('OKX_BACKUP_INTERVAL_HOURS', 6, 168) * 3600_000;

// 密钥轮换或配置错误时，不允许新密钥下的任务删除旧密钥对应的备份。
export function archivePrefix(): string {
  const key = decodeAccountKey(process.env.ACCOUNT_ENCRYPTION_KEY || '');
  const id = createHmac('sha256', key).update('okx/backup-key-id/v1').digest('hex').slice(0, 16);
  return `okx-${id}-`;
}

export async function archives(dir: string): Promise<string[]> {
  const prefix = archivePrefix();
  const entries = await fs.promises.readdir(dir, { withFileTypes: true });
  return entries.filter(entry => entry.isFile() && entry.name.startsWith(prefix) &&
    /^\d{4}-\d\d-\d\dT\d\d-\d\d-\d\d\.\d{3}Z-[0-9a-f]{12}\.okxbak$/.test(entry.name.slice(prefix.length)))
    .map(entry => path.join(dir, entry.name)).sort().reverse();
}

export async function nextDelay(dir: string): Promise<number> {
  const interval = intervalMs();
  try {
    const [latest] = await archives(dir);
    if (!latest) return 0;
    const age = Date.now() - (await fs.promises.stat(latest)).mtimeMs;
    return age < 0 ? 0 : Math.max(0, interval - age);
  } catch (error) {
    if (error.code === 'ENOENT') return 0;
    throw error;
  }
}
