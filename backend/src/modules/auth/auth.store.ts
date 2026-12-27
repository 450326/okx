import { DATA_DIR } from '../../common/data-dir';
import { ConflictException, Injectable, Logger, OnModuleInit } from '@nestjs/common';
import * as crypto from 'crypto';
import { promisify } from 'node:util';
import { AccountCryptoService } from '../account/account-crypto.service';
import { matchedTotpStep } from './totp.util';
import * as fs from 'fs';
import * as path from 'path';
import { requireNodeSqlite } from '../../common/node-runtime';

// 旧版 Node 上给出可读提示，而不是裸的 "Cannot find module 'node:sqlite'"
const { DatabaseSync } = requireNodeSqlite();

export interface AuthUser {
  id: string;
  email: string;
  nickname: string;
  isGuest: boolean;
  isSuper: boolean;
  emailVerified: boolean;
  totpEnabled: boolean;
  tokenVersion: number;
  guestExpiresAt: string | null;
  createdAt: string;
}

interface StoredUserRow {
  id: string;
  email: string;
  nickname: string;
  password_hash: string | null;
  is_guest: number;
  is_super: number;
  email_verified: number;
  totp_enabled: number;
  token_version: number;
  guest_expires_at: string | null;
  created_at: string;
}

function randomId(prefix: string): string {
  return `${prefix}${crypto.randomBytes(12).toString('hex')}`;
}

const scrypt = promisify(crypto.scrypt);

async function hashPassword(password: string): Promise<string> {
  const salt = crypto.randomBytes(16).toString('hex');
  const hash = await scrypt(password, salt, 64) as Buffer;
  return `${salt}:${hash.toString('hex')}`;
}

async function verifyPassword(password: string, stored: string | null): Promise<boolean> {
  if (!stored) return false;
  const [salt, expected] = stored.split(':');
  if (!salt || !expected) return false;
  const actual = await scrypt(password, salt, 64) as Buffer;
  const hash = Buffer.from(expected, 'hex');
  return actual.length === hash.length && crypto.timingSafeEqual(actual, hash);
}

@Injectable()
export class AuthStore implements OnModuleInit {
  private readonly logger = new Logger(AuthStore.name);
  private readonly db: any;
  private readonly filePath: string;

  constructor(private readonly secrets: AccountCryptoService = new AccountCryptoService()) {
    this.filePath = path.join(DATA_DIR, 'app.db');
    const dir = path.dirname(this.filePath);
    if (!fs.existsSync(dir)) fs.mkdirSync(dir, { recursive: true });
    this.db = new DatabaseSync(this.filePath);
    this.db.exec('PRAGMA journal_mode = WAL');
    this.db.exec('PRAGMA busy_timeout = 5000');
    this.db.exec('PRAGMA foreign_keys = ON');
    this.migrate();
  }

  async onModuleInit(): Promise<void> {
    await this.seedDemoAccount();
    await this.seedSuperAccount();
    await this.retireLegacyDefaultAccounts();
  }

  private migrate(): void {
    this.db.exec(`
      CREATE TABLE IF NOT EXISTS users (
        id TEXT PRIMARY KEY,
        email TEXT NOT NULL UNIQUE COLLATE NOCASE,
        nickname TEXT NOT NULL,
        password_hash TEXT,
        is_guest INTEGER NOT NULL DEFAULT 0,
        is_super INTEGER NOT NULL DEFAULT 0,
        email_verified INTEGER NOT NULL DEFAULT 0,
        email_verification_token_hash TEXT,
        email_verification_expires_at TEXT,
        password_reset_token_hash TEXT,
        password_reset_expires_at TEXT,
        totp_secret TEXT,
        totp_enabled INTEGER NOT NULL DEFAULT 0,
        token_version INTEGER NOT NULL DEFAULT 0,
        guest_expires_at TEXT,
        last_login_at TEXT,
        created_at TEXT NOT NULL
      );
      CREATE TABLE IF NOT EXISTS refresh_tokens (
        id TEXT PRIMARY KEY,
        user_id TEXT NOT NULL,
        token_hash TEXT NOT NULL UNIQUE,
        expires_at TEXT NOT NULL,
        revoked INTEGER NOT NULL DEFAULT 0,
        replaced_by TEXT,
        created_at TEXT NOT NULL,
        FOREIGN KEY (user_id) REFERENCES users(id)
      );
      CREATE TABLE IF NOT EXISTS totp_challenges (
        id TEXT PRIMARY KEY,
        user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        expires_at INTEGER NOT NULL,
        failures INTEGER NOT NULL DEFAULT 0
      );
      CREATE INDEX IF NOT EXISTS idx_totp_expiry ON totp_challenges(expires_at);
      CREATE INDEX IF NOT EXISTS idx_totp_user ON totp_challenges(user_id);
      CREATE INDEX IF NOT EXISTS idx_refresh_user ON refresh_tokens(user_id);
    `);

    // 兼容上一版 app.db：逐列补齐，避免用户升级时丢数据。
    this.ensureColumn('users', 'email_verified', 'INTEGER NOT NULL DEFAULT 0');
    this.ensureColumn('users', 'email_verification_token_hash', 'TEXT');
    this.ensureColumn('users', 'email_verification_expires_at', 'TEXT');
    this.ensureColumn('users', 'password_reset_token_hash', 'TEXT');
    this.ensureColumn('users', 'password_reset_expires_at', 'TEXT');
    this.ensureColumn('users', 'totp_secret', 'TEXT');
    this.ensureColumn('users', 'totp_enabled', 'INTEGER NOT NULL DEFAULT 0');
    this.ensureColumn('users', 'token_version', 'INTEGER NOT NULL DEFAULT 0');
    this.ensureColumn('users', 'guest_expires_at', 'TEXT');
    this.ensureColumn('users', 'last_login_at', 'TEXT');

    this.ensureColumn('users', 'totp_last_step', 'INTEGER');
    // Legacy keys are base32. Never re-encrypt a damaged or unknown ciphertext as plaintext.
    this.db.exec('BEGIN IMMEDIATE');
    try {
      const rows = this.db.prepare(
        'SELECT id, totp_secret FROM users WHERE totp_secret IS NOT NULL',
      ).all() as { id: string; totp_secret: string }[];
      for (const { id, totp_secret: secret } of rows) {
        if (secret.startsWith('v1:')) {
          this.secrets.decrypt(secret, this.totpAad(id));
          continue;
        }
        if (!/^[A-Z2-7]{16,128}={0,6}$/i.test(secret)) throw new Error('无法识别两步验证密钥格式');
        this.db.prepare('UPDATE users SET totp_secret = ? WHERE id = ?')
          .run(this.secrets.encrypt(secret, this.totpAad(id)), id);
      }
      this.db.prepare('DELETE FROM totp_challenges WHERE expires_at <= ?').run(Date.now());
      this.db.exec('COMMIT');
    } catch (error) {
      this.db.exec('ROLLBACK');
      throw error;
    }

    const legacyGuests = this.db
      .prepare("SELECT id, created_at FROM users WHERE is_guest = 1 AND guest_expires_at IS NULL")
      .all() as { id: string; created_at: string }[];
    for (const guest of legacyGuests) {
      const created = new Date(guest.created_at).getTime();
      const expires = new Date((Number.isFinite(created) ? created : Date.now()) + 7 * 24 * 60 * 60 * 1000);
      this.db.prepare('UPDATE users SET guest_expires_at = ? WHERE id = ?').run(expires.toISOString(), guest.id);
    }
  }

  private ensureColumn(table: string, column: string, definition: string): void {
    const columns = this.db.prepare(`PRAGMA table_info(${table})`).all() as { name: string }[];
    if (columns.some((item) => item.name === column)) return;
    this.db.exec(`ALTER TABLE ${table} ADD COLUMN ${column} ${definition}`);
  }

  /**
   * 服务端不再内置任何共享账号。
   *
   * - 演示账号：只有显式设置 OKX_SEED_DEMO_ACCOUNTS=true 才创建（本地演示/自测用）。
   * - 超级账号：只有同时设置 OKX_SUPER_EMAIL / OKX_SUPER_PASSWORD 才创建或提升，
   *   仓库里不再出现任何写死的超管密码。
   */
  private async seedDemoAccount(): Promise<void> {
    if (process.env.OKX_SEED_DEMO_ACCOUNTS !== 'true') return;
    if (process.env.NODE_ENV === 'production') {
      this.logger.warn('生产环境忽略 OKX_SEED_DEMO_ACCOUNTS，请改用 OKX_SUPER_EMAIL / OKX_SUPER_PASSWORD 创建管理员账号');
      return;
    }
    const email = (process.env.OKX_DEMO_EMAIL || 'demo@test.com').trim().toLowerCase();
    const password = process.env.OKX_DEMO_PASSWORD || 'demo';
    if (this.findByEmail(email)) return;
    await this.createUser({ email, nickname: 'Demo User', password, emailVerified: true });
    this.logger.warn(`已按 OKX_SEED_DEMO_ACCOUNTS 创建演示账号 ${email}（仅限本地使用）`);
  }

  private async seedSuperAccount(): Promise<void> {
    const email = (process.env.OKX_SUPER_EMAIL || '').trim().toLowerCase();
    const password = process.env.OKX_SUPER_PASSWORD || '';
    if (!email) return;
    if (password.length < 12) {
      this.logger.warn('OKX_SUPER_PASSWORD 长度不足 12 位，已跳过超级账号初始化');
      return;
    }

    const existing = this.findByEmail(email);
    if (existing) {
      if (!existing.isSuper) {
        this.db
          .prepare('UPDATE users SET is_super = 1, email_verified = 1 WHERE id = ?')
          .run(existing.id);
        this.logger.warn(`已将 ${email} 提升为超级账号（来自 OKX_SUPER_EMAIL）`);
      }
      return;
    }

    await this.createUser({
      email,
      nickname: 'Super Admin',
      password,
      isSuper: true,
      emailVerified: true,
    });
    this.logger.warn(`已按 OKX_SUPER_EMAIL 创建超级账号 ${email}`);
  }

  /**
   * 旧版本会内置 demo/demo 与 super/super。生产环境（NODE_ENV=production）启动时，
   * 若这些账号仍在使用公开的默认密码，直接禁用登录并撤销超级权限，避免默认后门。
   */
  private async retireLegacyDefaultAccounts(): Promise<void> {
    if (process.env.NODE_ENV !== 'production') return;
    const legacyAccounts = [
      { email: 'demo@test.com', password: 'demo', label: '演示账号' },
      { email: 'super@test.com', password: 'super', label: '超级账号' },
    ];
    for (const item of legacyAccounts) {
      const row = this.db
        .prepare('SELECT * FROM users WHERE email = ? COLLATE NOCASE')
        .get(item.email) as StoredUserRow | undefined;
      if (!row || !row.password_hash || !(await verifyPassword(item.password, row.password_hash))) continue;
      this.db
        .prepare(
          'UPDATE users SET password_hash = NULL, is_super = 0, token_version = token_version + 1 WHERE id = ?',
        )
        .run(row.id);
      this.db.prepare('DELETE FROM refresh_tokens WHERE user_id = ?').run(row.id);
      this.logger.warn(`已禁用仍使用默认密码的${item.label} ${item.email}，请改用显式创建的管理员账号`);
    }
  }

  findByEmail(email: string): (AuthUser & { passwordHash: string | null }) | null {
    const row = this.db.prepare('SELECT * FROM users WHERE email = ? COLLATE NOCASE').get(email) as StoredUserRow | undefined;
    return row ? this.withPassword(row) : null;
  }

  findById(id: string): AuthUser | null {
    const row = this.db.prepare('SELECT * FROM users WHERE id = ?').get(id) as StoredUserRow | undefined;
    return row ? this.toUser(row) : null;
  }

  async createUser(input: {
    email: string;
    nickname: string;
    password?: string;
    isGuest?: boolean;
    isSuper?: boolean;
    emailVerified?: boolean;
  }): Promise<AuthUser> {
    const passwordHash = input.password ? await hashPassword(input.password) : null;
    const now = new Date().toISOString();
    const id = randomId(input.isGuest ? 'u_guest_' : 'u_');
    const guestExpiresAt = input.isGuest
      ? new Date(Date.now() + 7 * 24 * 60 * 60 * 1000).toISOString()
      : null;
    const inserted = this.db
      .prepare(
        `INSERT INTO users (id,email,nickname,password_hash,is_guest,is_super,email_verified,guest_expires_at,created_at)
         VALUES (?,?,?,?,?,?,?,?,?) ON CONFLICT(email) DO NOTHING`,
      )
      .run(
        id,
        input.email,
        input.nickname,
        passwordHash,
        input.isGuest ? 1 : 0,
        input.isSuper ? 1 : 0,
        input.emailVerified ? 1 : 0,
        guestExpiresAt,
        now,
      );
    if (!inserted.changes) throw new ConflictException('该邮箱已注册');
    return this.findById(id)!;
  }

  async verifyLogin(email: string, password: string): Promise<AuthUser | null> {
    const user = this.findByEmail(email);
    if (!user || !(await verifyPassword(password, user.passwordHash))) return null;
    // A reset or logout may have invalidated the credentials while scrypt ran.
    const row = this.db.prepare(
      'UPDATE users SET last_login_at = ? WHERE id = ? AND password_hash = ? AND token_version = ? RETURNING *',
    ).get(new Date().toISOString(), user.id, user.passwordHash, user.tokenVersion);
    return row ? this.toUser(row) : null;
  }

  setVerificationToken(userId: string, hash: string, expiresAt: string): void {
    this.db
      .prepare('UPDATE users SET email_verification_token_hash = ?, email_verification_expires_at = ? WHERE id = ?')
      .run(hash, expiresAt, userId);
  }

  findByVerificationToken(hash: string): AuthUser | null {
    const row = this.db
      .prepare(
        'SELECT * FROM users WHERE email_verification_token_hash = ? AND email_verification_expires_at > ?',
      )
      .get(hash, new Date().toISOString()) as StoredUserRow | undefined;
    return row ? this.toUser(row) : null;
  }

  markEmailVerified(userId: string): AuthUser | null {
    this.db
      .prepare(
        'UPDATE users SET email_verified = 1, email_verification_token_hash = NULL, email_verification_expires_at = NULL WHERE id = ?',
      )
      .run(userId);
    return this.findById(userId);
  }

  setPasswordResetToken(userId: string, hash: string, expiresAt: string): void {
    this.db
      .prepare('UPDATE users SET password_reset_token_hash = ?, password_reset_expires_at = ? WHERE id = ?')
      .run(hash, expiresAt, userId);
  }

  findByPasswordResetToken(hash: string): AuthUser | null {
    const row = this.db
      .prepare(
        'SELECT * FROM users WHERE password_reset_token_hash = ? AND password_reset_expires_at > ?',
      )
      .get(hash, new Date().toISOString()) as StoredUserRow | undefined;
    return row ? this.toUser(row) : null;
  }

  async resetPassword(userId: string, password: string, resetHash: string): Promise<boolean> {
    const passwordHash = await hashPassword(password);
    const result = this.db.prepare(
      `UPDATE users SET password_hash = ?, password_reset_token_hash = NULL,
       password_reset_expires_at = NULL, token_version = token_version + 1
       WHERE id = ? AND password_reset_token_hash = ? AND password_reset_expires_at > ?`,
    ).run(passwordHash, userId, resetHash, new Date().toISOString());
    return result.changes === 1;
  }

  private totpAad(id: string): string {
    return 'auth:totp:' + id;
  }

  setTotpSecret(userId: string, secret: string): void {
    const encrypted = this.secrets.encrypt(secret, this.totpAad(userId));
    this.db.prepare('UPDATE users SET totp_secret = ?, totp_last_step = NULL WHERE id = ? AND totp_enabled = 0')
      .run(encrypted, userId);
  }

  createChallenge(userId: string, id: string, expiresAt: number): void {
    this.db.prepare('DELETE FROM totp_challenges WHERE expires_at <= ?').run(Date.now());
    this.db.prepare('INSERT INTO totp_challenges (id, user_id, expires_at) VALUES (?,?,?)')
      .run(id, userId, expiresAt);
  }

  // Hold one SQLite write transaction across lookup, comparison, step and challenge consumption.
  verifyFactor(userId: string, code: string, action: 'enable' | 'disable' | 'login',
    challenge?: { id: string; version: number }): 'ok' | 'invalid' | 'expired' | 'locked' {
    this.db.exec('BEGIN IMMEDIATE');
    try {
      const now = Date.now();
      const row = this.db.prepare(
        'SELECT totp_secret, totp_enabled, totp_last_step, token_version FROM users WHERE id = ?',
      ).get(userId);
      const ticket = challenge && this.db.prepare(
        'SELECT failures FROM totp_challenges WHERE id = ? AND user_id = ? AND expires_at > ?',
      ).get(challenge.id, userId, now);
      if (!row?.totp_secret || Boolean(row.totp_enabled) !== (action !== 'enable')
        || (action === 'login' && (!ticket || row.token_version !== challenge?.version))) {
        this.db.exec('COMMIT');
        return 'expired';
      }
      const secret = this.secrets.decrypt(row.totp_secret, this.totpAad(userId));
      const step = matchedTotpStep(secret, code, now);
      const valid = step !== null && (row.totp_last_step === null || step > row.totp_last_step);
      const locked = !valid && ticket && ticket.failures + 1 >= 5;
      if (challenge) {
        this.db.prepare(valid || locked
          ? 'DELETE FROM totp_challenges WHERE id = ?'
          : 'UPDATE totp_challenges SET failures = failures + 1 WHERE id = ?').run(challenge.id);
      }
      if (valid) {
        if (action === 'disable') {
          this.db.prepare('DELETE FROM totp_challenges WHERE user_id = ?').run(userId);
          this.db.prepare('UPDATE users SET totp_secret = NULL, totp_enabled = 0, totp_last_step = NULL WHERE id = ?')
            .run(userId);
        } else {
          this.db.prepare('UPDATE users SET totp_enabled = 1, totp_last_step = ? WHERE id = ?')
            .run(step, userId);
        }
      }
      this.db.exec('COMMIT');
      return valid ? 'ok' : locked ? 'locked' : 'invalid';
    } catch (error) {
      this.db.exec('ROLLBACK');
      throw error;
    }
  }

  bumpTokenVersion(userId: string): AuthUser | null {
    this.db.prepare('UPDATE users SET token_version = token_version + 1 WHERE id = ?').run(userId);
    return this.findById(userId);
  }

  revokeAllForUser(userId: string): void {
    this.db.prepare('UPDATE refresh_tokens SET revoked = 1 WHERE user_id = ?').run(userId);
  }

  listExpiredGuests(now = new Date()): string[] {
    const rows = this.db
      .prepare('SELECT id FROM users WHERE is_guest = 1 AND guest_expires_at IS NOT NULL AND guest_expires_at <= ?')
      .all(now.toISOString()) as { id: string }[];
    return rows.map((row) => row.id);
  }

  deleteUser(userId: string): void {
    this.db.prepare('DELETE FROM refresh_tokens WHERE user_id = ?').run(userId);
    this.db.prepare('DELETE FROM users WHERE id = ?').run(userId);
  }

  createRefreshToken(userId: string, tokenHash: string, expiresAt: string): string {
    const id = randomId('rt_');
    this.db
      .prepare(
        `INSERT INTO refresh_tokens (id,user_id,token_hash,expires_at,revoked,created_at)
         VALUES (?,?,?,?,0,?)`,
      )
      .run(id, userId, tokenHash, expiresAt, new Date().toISOString());
    return id;
  }

  consumeRefreshToken(tokenHash: string): { user: AuthUser; tokenId: string } | null {
    const row = this.db
      .prepare(
        `SELECT * FROM refresh_tokens WHERE token_hash = ? AND revoked = 0 AND expires_at > ?`,
      )
      .get(tokenHash, new Date().toISOString()) as
      | { id: string; user_id: string }
      | undefined;
    if (!row) return null;
    const user = this.findById(row.user_id);
    if (!user) return null;
    this.db.prepare('UPDATE refresh_tokens SET revoked = 1 WHERE id = ?').run(row.id);
    return { user, tokenId: row.id };
  }

  revokeRefreshToken(tokenHash: string): void {
    this.db.prepare('UPDATE refresh_tokens SET revoked = 1 WHERE token_hash = ?').run(tokenHash);
  }

  private withPassword(row: StoredUserRow): AuthUser & { passwordHash: string | null } {
    return {
      ...this.toUser(row),
      passwordHash: row.password_hash,
    };
  }

  private toUser(row: StoredUserRow): AuthUser {
    return {
      id: row.id,
      email: row.email,
      nickname: row.nickname,
      isGuest: Boolean(row.is_guest),
      isSuper: Boolean(row.is_super),
      emailVerified: Boolean(row.email_verified),
      totpEnabled: Boolean(row.totp_enabled),
      tokenVersion: Number(row.token_version) || 0,
      guestExpiresAt: row.guest_expires_at || null,
      createdAt: row.created_at,
    };
  }
}
