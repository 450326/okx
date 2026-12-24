import { Injectable, Logger, OnApplicationBootstrap, OnModuleDestroy } from '@nestjs/common';
import { execFile } from 'node:child_process';
import * as path from 'node:path';
import { promisify } from 'node:util';
import { DATA_DIR } from '../common/data-dir';
import { backupDir, intervalMs, keepCount, nextDelay } from './config';

const run = promisify(execFile);
const RETRY_MS = 10 * 60_000;

@Injectable()
export class BackupService implements OnApplicationBootstrap, OnModuleDestroy {
  private readonly logger = new Logger(BackupService.name);
  private timer?: NodeJS.Timeout;
  private stopped = false;

  onApplicationBootstrap() {
    // 桌面端是单文件打包，数据与密钥由桌面壳管理。
    if (process.env.OKX_DESKTOP === '1') return;
    const enabled = process.env.OKX_BACKUP_ENABLED;
    if (enabled === 'false' || (enabled !== 'true' && process.env.NODE_ENV !== 'production')) return;
    void this.schedule();
  }

  private async schedule() {
    let delay = RETRY_MS;
    try {
      keepCount();
      delay = await nextDelay(backupDir());
      if (!delay && !this.stopped) {
        // VACUUM、完整性检查、压缩和验证均在子进程完成，不占用交易事件循环。
        const result = await run(process.execPath, [path.join(__dirname, 'cli.js'), 'auto'], {
          env: { ...process.env, OKX_DATA_DIR: DATA_DIR },
          timeout: 60 * 60_000,
          windowsHide: true,
        });
        if (result.stdout) this.logger.log(result.stdout.trim());
        delay = intervalMs();
      }
    } catch (error) {
      delay = RETRY_MS;
      this.logger.error(`自动备份失败，10 分钟后重试：${error.message}`);
    }
    if (!this.stopped) {
      this.timer = setTimeout(() => void this.schedule(), delay);
      this.timer.unref();
    }
  }

  onModuleDestroy() {
    this.stopped = true;
    clearTimeout(this.timer);
  }
}
