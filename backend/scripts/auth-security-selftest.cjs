'use strict';

const { test, after } = require('node:test');
const assert = require('node:assert/strict');
const { randomUUID, randomBytes } = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'okx-factor-'));
Object.assign(process.env, {
  OKX_DATA_DIR: dir, OKX_SEED_DEMO_ACCOUNTS: 'false', OKX_SUPER_EMAIL: '',
  AUTH_JWT_SECRET: '', AUTH_REQUIRE_EMAIL_VERIFICATION: 'false', NODE_ENV: 'test',
  ACCOUNT_ENCRYPTION_KEY: randomBytes(32).toString('hex'),
});
const { AuthService } = require('../dist/modules/auth/auth.service');
const { AuthStore } = require('../dist/modules/auth/auth.store');
const { LoginThrottleService } = require('../dist/modules/auth/login-throttle.service');
const { totpCode } = require('../dist/modules/auth/totp.util');
let store = new AuthStore();
const service = () => new AuthService(store, { configured: () => false }, new LoginThrottleService());
const status = expected => error => error.getStatus?.() === expected;
const ip = '192.0.2.2';
after(() => {
  store.db.close();
  fs.rmSync(dir, { recursive: true, force: true });
});

async function account(t) {
  let now = 1800000000000;
  t.mock.method(Date, 'now', () => now);
  const auth = service();
  const email = randomUUID() + '@example.invalid', password = randomUUID();
  const user = await store.createUser({ email, password, nickname: 'test', emailVerified: true });
  const { secret } = auth.setupTotp(user.id);
  auth.enableTotp(user.id, totpCode(secret), ip);
  const advance = (seconds = 30) => { now += seconds * 1000; };
  advance();
  const login = async () => (await auth.login(email, password, ip)).challengeToken;
  const code = () => totpCode(secret);
  const wrong = () => {
    const codes = [-1, 0, 1].map(step => totpCode(secret, now + step * 30000));
    return ['010101', '020202', '030303', '040404'].find(value => !codes.includes(value));
  };
  return { auth, user, login, code, wrong, advance, secret };
}

test('login consumes the challenge and step, including across a database reopen', async t => {
  const { auth, login, code, advance, user } = await account(t);
  const first = await login(), second = await login();
  assert.notEqual(first, second);
  assert.equal(auth.verifyTwoFactor(first, code(), ip).user.id, user.id);
  store.db.close();
  store = new AuthStore();
  const restarted = service();
  assert.throws(() => restarted.verifyTwoFactor(first, code(), ip), status(401));
  assert.throws(() => restarted.verifyTwoFactor(second, code(), ip), status(401));
  advance();
  assert.throws(() => restarted.verifyTwoFactor(first, code(), ip), status(401));
  assert.equal(restarted.verifyTwoFactor(second, code(), ip).user.id, user.id);
});

test('fifth failure locks the user, drops the challenge and survives a change of IP', async t => {
  const { auth, login, wrong, code } = await account(t);
  const ticket = await login();
  for (let i = 1; i < 5; i++) {
    assert.throws(() => auth.verifyTwoFactor(ticket, wrong(), '192.0.2.' + i), status(401));
  }
  assert.throws(() => auth.verifyTwoFactor(ticket, wrong(), ip), status(429));
  const next = await login();
  assert.throws(() => auth.verifyTwoFactor(next, code(), '192.0.2.10'), status(429));
  assert.throws(() => service().verifyTwoFactor(ticket, code(), ip), status(401));
});

test('a fresh challenge cannot reset the account budget or re-use an accepted setup code', async t => {
  const { auth, login, wrong, code, advance } = await account(t);
  advance(-30);
  const setupTicket = await login();
  assert.throws(() => auth.verifyTwoFactor(setupTicket, code(), ip), status(401));
  for (let i = 0; i < 4; i++) {
    const next = await login();
    assert.throws(() => auth.verifyTwoFactor(next, wrong(), ip), status(i === 3 ? 429 : 401));
  }
  advance(901);
  const recovered = await login();
  assert.ok(auth.verifyTwoFactor(recovered, code(), ip).accessToken);
});

test('second factor failures also share an IP budget across accounts', () => {
  const throttle = new LoginThrottleService();
  for (let i = 1; i < 30; i++) throttle.failOtp(ip, 'test-' + i);
  assert.throws(() => throttle.failOtp(ip, 'last'), status(429));
  assert.throws(() => throttle.checkOtp(ip, 'new'), status(429));
  assert.doesNotThrow(() => throttle.checkOtp('192.0.2.20', 'new'));
});

test('expired, signed-out and previously disabled factors cannot issue sessions', async t => {
  const { auth, login, code, advance, user } = await account(t);
  const old = await login();
  advance(300);
  assert.throws(() => auth.verifyTwoFactor(old, code(), ip), status(401));
  const next = await login();
  auth.logout(undefined, user.id);
  assert.throws(() => auth.verifyTwoFactor(next, code(), ip), status(401));
  const last = await login();
  auth.disableTotp(user.id, code(), ip);
  assert.throws(() => auth.verifyTwoFactor(last, code(), ip), status(401));
});

test('legacy TOTP is migrated once without losing the factor or changing the signing key', async t => {
  const { user, secret, code, login } = await account(t);
  const stored = () => store.db.prepare('SELECT totp_secret AS value FROM users WHERE id = ?').get(user.id).value;
  assert.match(stored(), /^v1:/);
  assert.ok(!stored().includes(secret));
  const challenge = await login();
  store.db.prepare('UPDATE users SET totp_secret = ? WHERE id = ?').run(secret, user.id);
  store.db.close();
  store = new AuthStore();
  const encrypted = stored();
  assert.match(encrypted, /^v1:/);
  store.db.close();
  store = new AuthStore();
  assert.equal(stored(), encrypted);
  assert.equal(service().verifyTwoFactor(challenge, code(), ip).user.id, user.id);
});

test('auth signing key is private on creation and existing POSIX permissions are corrected', () => {
  const file = path.join(dir, 'auth-secret.key');
  service();
  assert.ok(fs.statSync(file).size > 0);
  if (process.platform === 'win32') return;
  assert.equal(fs.statSync(file).mode & 0o777, 0o600);
  fs.chmodSync(file, 0o644);
  service();
  assert.equal(fs.statSync(file).mode & 0o777, 0o600);
});

test('a pending password check reserves capacity and releases it on completion', async () => {
  let finish;
  const gate = new Promise(resolve => { finish = resolve; });
  const auth = new AuthService({ verifyLogin: () => gate }, {}, new LoginThrottleService());
  const email = 'pending@example.invalid';
  const pending = Array.from({ length: 5 }, () => assert.rejects(auth.login(email, 'bad', ip), status(401)));
  await assert.rejects(auth.login(email, 'bad', ip), status(429));
  finish(null);
  await Promise.all(pending);
  await assert.rejects(auth.login(email, 'bad', ip), status(429));
});

test('new account validation and asynchronous resets reject a reused token', async () => {
  const auth = service();
  const email = randomUUID() + '@example.invalid';
  await assert.rejects(auth.register('not-an-email', randomUUID()), status(409));
  await assert.rejects(auth.register(email, 'short'), status(409));
  const user = await store.createUser({ email, password: randomUUID(), nickname: 'test' });
  const token = randomUUID();
  const hash = require('node:crypto').createHash('sha256').update(token).digest('hex');
  store.setPasswordResetToken(user.id, hash, new Date(Date.now() + 60000).toISOString());
  const attempts = await Promise.allSettled([auth.resetPassword(token, randomUUID()), auth.resetPassword(token, randomUUID())]);
  assert.equal(attempts.filter(result => result.status === 'fulfilled').length, 1);
  assert.equal(attempts.filter(result => result.status === 'rejected' && status(401)(result.reason)).length, 1);
});
