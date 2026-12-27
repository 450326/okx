'use strict';

// Exercise the actual Nest routes and Engine.IO upgrade on an ephemeral loopback listener.
// No account, mail transport, market API or credentials from the developer environment.
const { before, after, test } = require('node:test');
const assert = require('node:assert/strict');
const { randomUUID, randomBytes } = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const WebSocket = require('ws');
const { Test } = require('@nestjs/testing');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'okx-api-test-'));
const origin = 'https://client.example.invalid';
Object.assign(process.env, {
  OKX_DATA_DIR: dir, OKX_DESKTOP: '1', CORS_ORIGINS: origin, OKX_BACKUP_ENABLED: 'false',
  OKX_SEED_DEMO_ACCOUNTS: 'false', OKX_SUPER_EMAIL: '', AUTH_JWT_SECRET: randomUUID(),
  ACCOUNT_ENCRYPTION_KEY: randomBytes(32).toString('hex'), NODE_ENV: 'test',
  AUTH_REQUIRE_EMAIL_VERIFICATION: 'false', SMTP_HOST: '', SMTP_FROM: '', HTTPS_PROXY: '', HTTP_PROXY: '',
});
const { AppModule } = require('../dist/app.module');
const { requestValidation } = require('../dist/common/request-validation');
const { AuthStore } = require('../dist/modules/auth/auth.store');
const { GuestCleanupService } = require('../dist/modules/auth/guest-cleanup.service');
const { RequestContextService } = require('../dist/modules/auth/request-context.service');
const { CurrentUserService } = require('../dist/modules/auth/current-user.service');
const { SimulationRepository } = require('../dist/modules/simulation/simulation.repository');
const { SimulationState } = require('../dist/modules/simulation/simulation-state');
const { NotificationService } = require('../dist/modules/notifications/notification.service');
const { NotificationStore } = require('../dist/modules/notifications/notification.store');
const { AccountModeStore } = require('../dist/modules/account/account-mode.store');
const { AccountStore } = require('../dist/modules/account/account-store');
const { MarketService } = require('../dist/modules/market/market.service');
const { PolymarketService } = require('../dist/modules/prediction/polymarket.service');
const { AuthService } = require('../dist/modules/auth/auth.service');
let app, url, session;
const seen = [];
const request = (route, token, body, method = body ? 'POST' : 'GET') =>
  fetch(url + '/api/v1' + route, {
    method,
    headers: {
      ...(token ? { authorization: 'Bearer ' + token } : {}),
      ...(body ? { 'content-type': 'application/json' } : {}),
    },
    body: body ? JSON.stringify(body) : undefined,
  });
before(async () => {
  fs.writeFileSync(path.join(dir, 'accounts.json'), JSON.stringify([{
    id: 'legacy', apiKey: 'local-only', apiSecret: randomUUID(), passphrase: randomUUID(),
  }]));
  const module = await Test.createTestingModule({ imports: [AppModule] })
    .overrideProvider(MarketService).useValue({ getKlines: async (...args) => { seen.push(args); return []; } })
    .overrideProvider(PolymarketService).useValue({ listMarkets: async options => options })
    .compile();
  app = module.createNestApplication();
  app.setGlobalPrefix('api/v1');
  app.useGlobalPipes(requestValidation());
  await app.listen(0, '127.0.0.1');
  url = await app.getUrl();
  session = await app.get(AuthService).guest();
});

after(async () => {
  if (app) {
    const databases = [AuthStore, GuestCleanupService, SimulationRepository].map(T => app.get(T).db);
    await app.close();
    for (const db of databases) if (db.isOpen !== false) db.close();
  }
  fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
});

test('missing context never reads or writes a demo profile', () => {
  const unauthorized = err => err.getStatus?.() === 401;
  for (const operation of [
    () => app.get(RequestContextService).userId(),
    () => app.get(CurrentUserService).resolve(),
    () => app.get(CurrentUserService).resolve('invalid'),
    () => app.get(SimulationState).getPredictionOrders(),
    () => app.get(SimulationState).reset(),
    () => app.get(NotificationService).markAllRead(),
    () => app.get(NotificationService).list(),
    () => app.get(AccountModeStore).getState(),
    () => app.get(AccountStore).getAll(),
    () => app.get(AccountStore).delete('missing'),
  ]) assert.throws(operation, unauthorized);
  assert.deepEqual(app.get(SimulationRepository).listUserIds(), []);
});

test('an unassigned legacy account stays encrypted and inaccessible to demo and new users', () => {
  const accounts = app.get(AccountStore);
  assert.deepEqual(accounts.getAll('u_demo'), []);
  assert.deepEqual(accounts.getAll(session.user.id), []);
  const [saved] = JSON.parse(fs.readFileSync(path.join(dir, 'accounts.json'), 'utf8'));
  assert.equal(saved.id, 'legacy');
  assert.equal(saved.userId, undefined);
  for (const key of ['apiKey', 'apiSecret', 'passphrase']) {
    assert.ok(!(key in saved));
    assert.match(saved[key + 'Cipher'], /^v1:/);
  }
});

test('anonymous, invalid and concurrent authenticated requests remain isolated', async () => {
  assert.equal((await request('/health')).status, 200);
  assert.equal((await request('/health', 'invalid')).status, 401);
  assert.equal((await request('/notifications')).status, 401);
  assert.equal((await request('/notifications/read-all', 'invalid', {})).status, 401);
  const second = await app.get(AuthService).guest();
  app.get(NotificationStore).add(session.user.id, { title: 'private', message: 'one', type: 'risk', severity: 'info' });
  const [first, other] = await Promise.all([session, second].map(async s => {
    const response = await request('/notifications', s.accessToken);
    assert.equal(response.status, 200);
    return (await response.json()).data.list;
  }));
  assert.equal(first.length, 1);
  assert.equal(other.length, 0);
  assert.equal((await request('/account/equity-history?mode=simulation&range=1d', session.accessToken)).status, 200);
  assert.deepEqual(app.get(SimulationRepository).listUserIds(), [session.user.id]);
});

test('validation rejects unknown fields, wrong primitives and out-of-range paging before services run', async () => {
  const credentials = { email: 'sample@example.invalid', password: randomUUID() };
  for (const body of [{ ...credentials, extra: 1 }, { ...credentials, password: 1 }, { ...credentials, email: 'a@' }]) {
    assert.equal((await request('/auth/register', null, body)).status, 400);
  }
  for (const query of ['limit=0', 'offset=-1', 'limit=101', 'limit=2.1', 'offset=10001', 'limit=1&limit=2', 'other=3']) {
    assert.equal((await request('/prediction/markets?' + query)).status, 400, query);
  }
  const page = await request('/prediction/markets?offset=10000&limit=100');
  assert.equal(page.status, 200);
  assert.equal((await page.json()).data.offset, 10000);
  assert.equal((await request('/market/klines?limit=1501')).status, 400);
  assert.equal((await request('/market/klines?limit=1500')).status, 200);
  assert.deepEqual(seen, [['BTC-USDT-SWAP', '5m', 'okx', 1500]]);
  assert.equal((await request('/notifications?limit=201', session.accessToken)).status, 400);
  const order = { symbol: 'BTC-USDT-SWAP', qty: '0.1', side: 'long', action: 'open', orderType: 'market' };
  for (const fields of [{ qty: -1 }, { qty: true }, { qty: ['2'] }, { leverage: 2001 }, { reduceOnly: 'false' },
    { orderType: 'limit' }, { highLeverage: 1 }, { admin: true }]) {
    assert.equal((await request('/orders/preview', session.accessToken, { ...order, ...fields })).status, 400);
  }
});

test('native order payloads keep decimal strings, numeric values and nullable stops', async () => {
  const dto = require('../dist/common/trading.dto');
  const validate = (metatype, data) => requestValidation().transform(data, { type: 'body', metatype });
  const order = { symbol: 'ETH-USDT-SWAP', mode: 'simulation', side: 'long', orderType: 'market',
    action: 'open', qty: '0.1', marginMode: 'isolated', leverage: 2000, highLeverage: true,
    price: null, takeProfitPrice: '4000', stopLossPrice: null };
  assert.deepEqual({ ...await validate(dto.FuturesOrderDto, order) }, order);
  await validate(dto.ClosePositionDto, { qty: 0.1, mode: 'simulation' });
  await validate(dto.SpotOrderDto, { symbol: 'XABC-USDT', side: 'buy', qty: '0.2' });
  await validate(dto.RiskDto, { takeProfitPrice: null, stopLossPrice: 10 });
  await assert.rejects(validate(dto.ExchangeAccountDto, { apiKey: 'x', apiSecret: 'x', passphrase: 'x', isTestnet: 'false' }));
  await assert.rejects(validate(dto.ConfirmationDto, { confirm: 'false' }));
});

function handshake(namespace, { auth = {}, headers = {}, query = '' } = {}) {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(url.replace('http:', 'ws:') + '/socket.io/?EIO=4&transport=websocket' + query, { headers });
    const timeout = setTimeout(() => { socket.terminate(); reject(new Error('handshake timed out')); }, 4000);
    const finish = result => { clearTimeout(timeout); socket.close(); resolve(result); };
    socket.on('error', err => { clearTimeout(timeout); reject(err); });
    socket.on('unexpected-response', (_, response) => {
      clearTimeout(timeout);
      response.resume();
      resolve(response.statusCode);
    });
    socket.on('message', buffer => {
      const message = buffer.toString();
      if (message.startsWith('0')) socket.send('40/' + namespace + ',' + JSON.stringify(auth));
      if (message.startsWith('40/' + namespace + ',')) finish('connected');
      if (message.startsWith('44/' + namespace + ',')) finish('denied');
    });
  });
}

test('real Socket.IO upgrades enforce Origin and reject query credentials', async () => {
  const token = session.accessToken;
  // Engine.IO abortUpgrade responds with 400, while a polling handshake uses 403.
  const polling = url + '/socket.io/?EIO=4&transport=polling';
  assert.equal((await fetch(polling, { headers: { origin: 'https://denied.example.invalid' } })).status, 403);
  assert.equal((await fetch(polling + '&token=invalid')).status, 403);
  for (const namespace of ['market', 'account', 'notifications']) {
    assert.equal(await handshake(namespace, { headers: { origin: 'https://denied.example.invalid' } }), 400);
    assert.equal(await handshake(namespace, { auth: { token }, query: '&token=invalid' }), 400);
    assert.equal(await handshake(namespace, { auth: { token: 'invalid' } }), 'denied');
    assert.equal(await handshake(namespace, { auth: { token }, headers: { origin } }), 'connected');
    assert.equal(await handshake(namespace, { headers: { authorization: 'Bearer ' + token } }), 'connected');
    assert.equal(await handshake(namespace), namespace === 'market' ? 'connected' : 'denied');
  }
  const old = await app.get(AuthService).guest();
  app.get(AuthService).logout(old.refreshToken, old.user.id);
  assert.equal(await handshake('account', { auth: { token: old.accessToken } }), 'denied');
});
