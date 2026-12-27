// Run against compiled services with an isolated SQLite database and a fake mail transport.
const assert = require('node:assert/strict');
const { test, after } = require('node:test');
const { randomUUID } = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'okx-mail-'));
Object.assign(process.env, {
  OKX_DATA_DIR: dir, OKX_SEED_DEMO_ACCOUNTS: 'false', OKX_SUPER_EMAIL: '',
  ACCOUNT_ENCRYPTION_KEY: require('node:crypto').randomBytes(32).toString('hex'),
  AUTH_JWT_SECRET: randomUUID(), AUTH_REQUIRE_EMAIL_VERIFICATION: 'true',
  AUTH_EXPOSE_DEV_TOKENS: 'true', NODE_ENV: 'production',
  SMTP_HOST: '', SMTP_PORT: '465', SMTP_FROM: '', SMTP_USER: '', SMTP_PASS: '',
});
const nodemailer = require('nodemailer');
const { AuthService } = require('../dist/modules/auth/auth.service');
const { AuthStore } = require('../dist/modules/auth/auth.store');
const { EmailService } = require('../dist/modules/auth/email.service');
const { LoginThrottleService } = require('../dist/modules/auth/login-throttle.service');
const store = new AuthStore();
after(() => {
  store.db.close();
  fs.rmSync(dir, { recursive: true, force: true });
});
function setup(t, fail = false) {
  const messages = [];
  Object.assign(process.env, {
    SMTP_HOST: 'smtp.example.invalid', SMTP_PORT: '587', SMTP_USER: 'test',
    SMTP_PASS: randomUUID(), SMTP_FROM: 'no-reply@example.invalid',
    AUTH_REQUIRE_EMAIL_VERIFICATION: 'true',
  });
  t.mock.method(nodemailer, 'createTransport', options => {
    assert.equal(options.requireTLS, true);
    assert.equal(options.secure, options.port === 465);
    return {
      async sendMail(message) {
        if (fail) throw new Error('mock delivery failure');
        messages.push(message);
        return { accepted: [message.to.address] };
      },
      close() {},
    };
  });
  const mail = new EmailService();
  const auth = new AuthService(store, mail, new LoginThrottleService());
  return { auth, mail, messages };
}
test('verification, reset, refresh and sign-out never contact an external service', async t => {
  const { auth, mail, messages } = setup(t);
  const email = 'test@example.invalid';
  const password = randomUUID();
  const registration = await auth.register(email, password);
  assert.equal(registration.verificationRequired, true);
  assert.equal(registration.devVerificationToken, undefined);
  assert.equal(messages[0].to.address, email);
  await assert.rejects(auth.login(email, password), /请先完成邮箱验证/);
  await auth.verifyEmail(messages[0].text.split('\n\n')[1]);
  const session = await auth.login(email, password);
  assert.equal(session.user.emailVerified, true);
  const refreshed = auth.refresh(session.refreshToken);
  assert.equal(refreshed.user.id, session.user.id);
  auth.logout(refreshed.refreshToken, refreshed.user.id);
  assert.throws(() => auth.verifyAccessToken(refreshed.accessToken));
  process.env.SMTP_PORT = '465';
  const reset = await auth.forgotPassword(email);
  assert.deepEqual(reset, { sent: true });
  assert.deepEqual(await auth.forgotPassword('missing@example.invalid'), reset);
  assert.equal(messages.length, 2);
  const newPassword = randomUUID();
  await auth.resetPassword(messages[1].text.split('\n\n')[1], newPassword);
  assert.equal((await auth.login(email, newPassword)).user.id, session.user.id);
  await assert.rejects(mail.sendVerification(email, 'example'), err => err.getStatus() === 429);
  await assert.rejects(mail.sendVerification('bad,email@example.invalid', 'example'), /有效邮箱/);
});
test('SMTP failures do not leave an unverified account or expose transport diagnostics', async t => {
  const { auth } = setup(t, true);
  const address = 'failure@example.invalid';
  await assert.rejects(auth.register(address, randomUUID()), /邮件服务暂不可用/);
  assert.equal(store.findByEmail(address), null);
});
test('missing mail configuration is explicit and optional verification still allows login', async t => {
  const { auth, mail, messages } = setup(t);
  process.env.SMTP_HOST = '';
  assert.equal(mail.isDevExposeTokens(), false);
  await assert.rejects(auth.register('blocked@example.invalid', randomUUID()), /邮件服务暂不可用/);
  await assert.rejects(auth.forgotPassword('unknown@example.invalid'), /邮件服务暂不可用/);
  process.env.AUTH_REQUIRE_EMAIL_VERIFICATION = 'false';
  const password = randomUUID();
  const registration = await auth.register('local@example.invalid', password);
  assert.equal(registration.verificationRequired, false);
  assert.equal((await auth.login(registration.email, password)).user.email, registration.email);
  assert.equal(messages.length, 0);
});
