'use strict';

const { test, after } = require('node:test');
const assert = require('node:assert/strict');
const { randomUUID } = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { Test } = require('@nestjs/testing');

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'okx-login-'));
Object.assign(process.env, {
  OKX_DATA_DIR: dir, OKX_SEED_DEMO_ACCOUNTS: 'false', OKX_SUPER_EMAIL: '',
  AUTH_JWT_SECRET: randomUUID(), AUTH_REQUIRE_EMAIL_VERIFICATION: 'false',
  NODE_ENV: 'test', SMTP_HOST: '', SMTP_FROM: '',
});
const { AuthController } = require('../dist/modules/auth/auth.controller');
const { AuthService } = require('../dist/modules/auth/auth.service');
const { AuthStore } = require('../dist/modules/auth/auth.store');
const { EmailService } = require('../dist/modules/auth/email.service');
const { LoginThrottleService } = require('../dist/modules/auth/login-throttle.service');
const { proxyTrust, clientIp } = require('../dist/common/client-ip');
const { ApiExceptionFilter } = require('../dist/common/api-exception.filter');

const store = new AuthStore();
after(() => {
  store.db.close();
  fs.rmSync(dir, { recursive: true, force: true });
});

// Bind only to loopback. Use the real HTTP adapter, auth controller, SQLite and error filter.
async function fixture(t, proxy = '') {
  const module = await Test.createTestingModule({
    controllers: [AuthController],
    providers: [
      AuthService, LoginThrottleService,
      { provide: AuthStore, useValue: store },
      { provide: EmailService, useValue: {} },
    ],
  }).compile();
  const app = module.createNestApplication();
  t.after(() => app.close());
  app.set('trust proxy', proxyTrust(proxy));
  app.setGlobalPrefix('api/v1');
  app.useGlobalFilters(new ApiExceptionFilter());
  app.useGlobalPipes(require('../dist/common/request-validation').requestValidation());
  await app.listen(0, '127.0.0.1');
  const url = await app.getUrl();
  const login = async (email, forwarded, password = 'wrong') => {
    const headers = { 'content-type': 'application/json' };
    if (forwarded) headers['x-forwarded-for'] = forwarded;
    const response = await fetch(url + '/api/v1/auth/login', {
      method: 'POST', headers, body: JSON.stringify({ email, password }),
    });
    const body = await response.json();
    if (response.status === 429) {
      assert.equal(body.code, 4290);
      assert.equal(body.reason, 'rate_limited');
    }
    return response.status;
  };
  return { login, url, throttle: app.get(LoginThrottleService) };
}

test('direct login ignores forwarded addresses and enforces the email limit', async t => {
  const { login } = await fixture(t);
  const email = 'local@example.invalid';
  await store.createUser({ email, password: randomUUID(), nickname: 'Local', emailVerified: true });
  for (let i = 1; i <= 5; i++) {
    assert.equal(await login(i % 2 ? email : '  LOCAL@EXAMPLE.INVALID ', '192.0.2.' + i), 401);
  }
  assert.equal(await login(email, '192.0.2.6'), 429);
  assert.equal(await login(email), 429);
});

test('different emails still share the direct client IP quota', async t => {
  const { login } = await fixture(t);
  for (let i = 1; i <= 30; i++) {
    assert.equal(await login('test' + i + '@example.invalid', '192.0.2.' + i), 401);
  }
  assert.equal(await login('other@example.invalid', '192.0.2.31'), 429);
});

test('the same email is limited across distinct source addresses', () => {
  const throttle = new LoginThrottleService();
  for (let i = 1; i <= 5; i++) throttle.recordFailure('192.0.2.' + i, 'a@example.invalid');
  assert.throws(() => throttle.check('192.0.2.6', 'A@EXAMPLE.INVALID'), err => err.getStatus() === 429);
  assert.doesNotThrow(() => throttle.check('192.0.2.6', 'b@example.invalid'));
});

test('one email reaches HTTP 429 even when a trusted proxy reports different clients', async t => {
  const { login } = await fixture(t, '127.0.0.1');
  const email = 'cross-ip@example.invalid';
  for (let i = 1; i <= 5; i++) {
    assert.equal(await login(email, '192.0.2.' + i), 401);
  }
  assert.equal(await login(email.toUpperCase(), '192.0.2.6'), 429);
  assert.equal(await login('unrelated@example.invalid', '192.0.2.6'), 401);
});

test('trust is opt-in, exact and restricted to the immediate proxy', () => {
  for (const value of [undefined, '', 'false', '0']) assert.equal(proxyTrust(value), false);
  for (const value of ['true', '*', '0.0.0.0/0', 'localhost', '127.0.0.1,']) {
    assert.throws(() => proxyTrust(value), /TRUST_PROXY/);
  }
  const local = proxyTrust('1');
  assert.equal(local('::ffff:127.0.0.1', 0), true);
  assert.equal(local('::1', 0), true);
  assert.equal(local('192.0.2.1', 0), false);
  assert.equal(local('127.0.0.1', 1), false);
  assert.equal(proxyTrust('192.0.2.1, 2001:db8::1')('2001:0db8::1', 0), true);
  assert.equal(clientIp({ ip: '::ffff:c000:201' }), '192.0.2.1');
  assert.equal(clientIp({ ip: 'not an address', socket: { remoteAddress: '::1' } }), '::1');
});

test('an unlisted peer cannot supply a forwarded address even when a proxy is configured', async t => {
  const { login, throttle } = await fixture(t, '192.0.2.50');
  const check = t.mock.method(throttle, 'check');
  assert.equal(await login('missing@example.invalid', '192.0.2.1'), 401);
  assert.equal(check.mock.calls[0].arguments[0], '127.0.0.1');
});

test('one trusted hop selects the nearest address and keeps separate IP quotas', async t => {
  const { login, throttle } = await fixture(t, '127.0.0.1');
  const check = t.mock.method(throttle, 'check');
  for (let i = 0; i < 30; i++) throttle.recordFailure('192.0.2.1', 'test' + i + '@example.invalid');
  assert.equal(await login('a@example.invalid', '192.0.2.99, ::ffff:192.0.2.1'), 429);
  assert.equal(await login('b@example.invalid', '192.0.2.2'), 401);
  assert.equal(await login('c@example.invalid', '192.0.2.99, invalid'), 401);
  assert.equal(await login('d@example.invalid', '192.0.2.99, 127.0.0.1'), 401);
  assert.deepEqual(check.mock.calls.map(c => c.arguments[0]), [
    '192.0.2.1', '192.0.2.2', '127.0.0.1', '127.0.0.1',
  ]);
});

test('the observation window expires and a block lasts 15 minutes from the fifth failure', t => {
  const throttle = new LoginThrottleService();
  const minute = 60_000;
  let now = 0;
  t.mock.method(Date, 'now', () => now);
  const ip = '192.0.2.1', email = 'window@example.invalid';
  for (let i = 0; i < 4; i++) throttle.recordFailure(ip, email);
  now = 10 * minute;
  throttle.recordFailure(ip, email);
  assert.doesNotThrow(() => throttle.check(ip, email));
  now += 9 * minute;
  for (let i = 0; i < 4; i++) throttle.recordFailure(ip, email);
  now += 15 * minute - 1;
  assert.throws(() => throttle.check(ip, email), err => err.getStatus() === 429);
  now++;
  assert.doesNotThrow(() => throttle.check(ip, email));
  throttle.recordFailure(ip, email);
  assert.doesNotThrow(() => throttle.check(ip, email));
});

test('valid credentials clear only that email, never the shared IP quota', async t => {
  const { login, throttle } = await fixture(t);
  const email = 'success@example.invalid', password = randomUUID(), ip = '127.0.0.1';
  await store.createUser({ email, password, nickname: 'Test', emailVerified: true });
  for (let i = 0; i < 4; i++) throttle.recordFailure('192.0.2.1', email);
  for (let i = 0; i < 29; i++) throttle.recordFailure(ip, 'test' + i + '@example.invalid');
  assert.equal(await login(email, undefined, password), 201);
  throttle.recordFailure(ip, email);
  assert.doesNotThrow(() => throttle.check('192.0.2.3', email));
  assert.throws(() => throttle.check(ip, 'another@example.invalid'), err => err.getStatus() === 429);
});

// Optional real proxy smoke test. Run with CADDY_BIN pointing to a local Caddy 2 executable.
test('Caddy forwards a normal login and isolates other clients on the same proxy', {
  skip: !process.env.CADDY_BIN && 'Set CADDY_BIN for the real reverse proxy test',
  timeout: 20_000,
}, async t => {
  const { spawn } = require('node:child_process');
  const { once } = require('node:events');
  const http = require('node:http');
  const { setTimeout: delay } = require('node:timers/promises');
  const { throttle, url } = await fixture(t, '127.0.0.1');
  const check = t.mock.method(throttle, 'check');
  const email = 'proxy@example.invalid', password = randomUUID();
  await store.createUser({ email, password, nickname: 'Caddy', emailVerified: true });

  // Keep the repository's actual route matcher and proxy, but use only loopback
  // HTTP on temporary ports. No certificate requests or admin endpoint.
  const reserve = http.createServer();
  await new Promise((resolve, reject) => reserve.on('error', reject).listen(0, '127.0.0.1', resolve));
  const origin = 'http://127.0.0.1:' + reserve.address().port;
  await new Promise(resolve => reserve.close(resolve));
  const template = fs.readFileSync(path.join(__dirname, '../../deploy/https/Caddyfile'), 'utf8');
  const config = template.replace('{$OKX_DOMAIN}', origin).replace('127.0.0.1:3000', new URL(url).host);
  assert.ok(config.includes(origin) && config.includes(new URL(url).host));
  fs.writeFileSync(path.join(dir, 'Caddyfile'), '{\n admin off\n auto_https off\n persist_config off\n}\n' + config);
  const caddy = spawn(process.env.CADDY_BIN, ['run', '--config', 'Caddyfile'], {
    cwd: dir, windowsHide: true, stdio: ['ignore', 'ignore', 'pipe'],
    env: { SYSTEMROOT: process.env.SYSTEMROOT, HOME: dir, USERPROFILE: dir, TEMP: dir, TMP: dir,
      APPDATA: dir, LOCALAPPDATA: dir, XDG_CONFIG_HOME: dir, XDG_DATA_HOME: dir },
  });
  let diagnostics = '';
  caddy.stderr.on('data', data => { diagnostics += data; });
  const closed = once(caddy, 'close');
  t.after(async () => {
    if (caddy.exitCode === null) caddy.kill();
    await closed;
  });
  await once(caddy, 'spawn');
  let ready = false;
  for (let i = 0; i < 100; i++) {
    if (caddy.exitCode !== null) assert.fail(diagnostics);
    const response = await fetch(origin + '/health', { signal: AbortSignal.timeout(500) }).catch(() => null);
    if (response) {
      assert.equal(response.status, 404); // production path matcher rejects non-API URLs
      await response.body?.cancel();
      ready = true;
      break;
    }
    await delay(50);
  }

  assert.ok(ready, 'Caddy did not start in time. ' + diagnostics);
  const submit = localAddress => new Promise((resolve, reject) => {
    const req = http.request(origin + '/api/v1/auth/login', {
      localAddress, method: 'POST', agent: false, headers: { 'content-type': 'application/json' },
    }, res => {
      res.resume();
      res.on('end', () => resolve(res.statusCode));
    });
    req.on('error', reject);
    req.end(JSON.stringify({ email, password }));
  });
  for (let i = 0; i < 30; i++) throttle.recordFailure('127.0.0.1', 'test' + i + '@example.invalid');
  assert.equal(await submit('127.0.0.1'), 429);
  assert.equal(await submit('127.0.0.2'), 201);
  assert.deepEqual(check.mock.calls.map(c => c.arguments[0]), ['127.0.0.1', '127.0.0.2']);
});
