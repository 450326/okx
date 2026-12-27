import { HttpException, HttpStatus, Injectable } from '@nestjs/common';

interface Attempt {
  count: number;
  expiresAt: number;
}

const WINDOW_MS = 10 * 60 * 1000;
const BLOCK_MS = 15 * 60 * 1000;
const MAX_EMAIL_FAILURES = 5;
const MAX_IP_FAILURES = 30;

function emailKey(email: string): string {
  return 'email:' + email.trim().toLowerCase();
}

@Injectable()
export class LoginThrottleService {
  private readonly attempts = new Map<string, Attempt>();
  private nextSweep = 0;
  private readonly pending = new Map<string, number>();

  // Reserve both quotas before yielding to asynchronous password verification.
  reserve(ip: string, email: string): () => void {
    this.check(ip, email);
    const keys = ['ip:' + ip, emailKey(email)];
    for (const key of keys) this.pending.set(key, (this.pending.get(key) ?? 0) + 1);
    return () => {
      for (const key of keys) {
        const remaining = (this.pending.get(key) ?? 1) - 1;
        if (remaining) this.pending.set(key, remaining);
        else this.pending.delete(key);
      }
    };
  }

  checkOtp(ip: string, userId: string): void {
    const now = Date.now();
    this.assertKey('otp-ip:' + ip, MAX_IP_FAILURES, now);
    this.assertKey('otp-user:' + userId, MAX_EMAIL_FAILURES, now);
  }

  failOtp(ip: string, userId: string): void {
    const now = Date.now();
    this.sweep(now);
    this.bump('otp-ip:' + ip, MAX_IP_FAILURES, now);
    this.bump('otp-user:' + userId, MAX_EMAIL_FAILURES, now);
    this.checkOtp(ip, userId);
  }

  clearOtp(userId: string): void {
    this.attempts.delete('otp-user:' + userId);
  }

  check(ip: string, email: string): void {
    const now = Date.now();
    this.assertKey('ip:' + ip, MAX_IP_FAILURES, now);
    this.assertKey(emailKey(email), MAX_EMAIL_FAILURES, now);
  }

  recordFailure(ip: string, email: string): void {
    const now = Date.now();
    this.sweep(now);
    this.bump('ip:' + ip, MAX_IP_FAILURES, now);
    this.bump(emailKey(email), MAX_EMAIL_FAILURES, now);
  }

  private sweep(now: number): void {
    // Reclaim expired keys even when that address or account never returns.
    if (now >= this.nextSweep) {
      for (const [key, attempt] of this.attempts) {
        if (attempt.expiresAt <= now) this.attempts.delete(key);
      }
      this.nextSweep = now + 60_000;
    }
  }

  clearEmail(email: string): void {
    // A successful login must not reset the IP quota shared by other accounts.
    this.attempts.delete(emailKey(email));
  }

  private assertKey(key: string, max: number, now: number): void {
    const attempt = this.attempts.get(key);
    const failures = attempt && attempt.expiresAt > now ? attempt.count : 0;
    if (failures + (this.pending.get(key) ?? 0) >= max) {
      throw new HttpException('登录尝试过于频繁，请稍后再试', HttpStatus.TOO_MANY_REQUESTS);
    }
  }

  private bump(key: string, max: number, now: number): void {
    const attempt = this.attempts.get(key);
    if (!attempt || attempt.expiresAt <= now) {
      this.attempts.set(key, { count: 1, expiresAt: now + WINDOW_MS });
      return;
    }
    attempt.count += 1;
    if (attempt.count === max) attempt.expiresAt = now + BLOCK_MS;
  }
}
