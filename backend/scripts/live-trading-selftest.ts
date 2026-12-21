import * as assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { test } from 'node:test';
import { CapabilityService } from '../src/modules/account/capability.service';
import { LiveAccountService } from '../src/modules/account/live-account.service';
import { LiveOrderStore } from '../src/modules/account/live-order.store';
import { LiveTradingService, LIVE_ORDER_ERROR } from '../src/modules/account/live-trading.service';
import { OkxInstrumentService } from '../src/modules/account/okx-instrument.service';
import { PositionsController } from '../src/modules/positions/positions.controller';
import { OrdersController } from '../src/modules/orders/orders.controller';

const symbol = 'BTC-USDT-SWAP';
const input = {
  mode: 'live', clientOrderId: 'liveTest1', symbol, action: 'open', side: 'long',
  qty: '0.02', orderType: 'market', leverage: 5,
} as const;
const position = {
  instId: symbol, posSide: 'long', mgnMode: 'isolated', posId: '11', pos: '2', lever: '5', margin: '100',
};
const ok = (item: object) => ({ code: '0', data: [item] });
const ack = ok({ sCode: '0', ordId: '123' });

function fixture() {
  const state = { mode: 'live_trading', user: 'a', account: 'A', order: 'live' };
  const accounts = { getActiveOkx: () => ({ id: state.account }) };
  const calls = { leverage: 0, orders: [] as any[], lookup: [] as any[], margins: [] as any[] };
  // 纯替身，无 HTTP 客户端、真实凭证或磁盘账本。
  const api = {
    getTicker: async () => ok({ last: '50000' }),
    getBalance: async () => ok({ details: [{ ccy: 'USDT', availBal: '9999' }] }),
    getPositions: async () => ok(position),
    setLeverage: async () => { calls.leverage++; return ok({}); },
    placeOrder: async (_account: unknown, payload: any): Promise<any> => {
      calls.orders.push(payload);
      return ack;
    },
    getOrder: async (_account: unknown, query: any): Promise<any> => {
      calls.lookup.push(query);
      return state.order ? ok({ ordId: '123', state: state.order }) : null;
    },
    cancelOrder: async (): Promise<any> => ack,
    addPositionMargin: async (_account: unknown, payload: any) => {
      calls.margins.push(payload);
      return ok({ type: 'add' });
    },
  };
  const instruments = new OkxInstrumentService();
  instruments.get = async () => ({
    instId: symbol, state: 'live', ctVal: 0.01, ctValCcy: 'BTC', ctType: 'linear',
    lotSz: 1, tickSz: 0.1, minSz: 1, maxLeverage: 100,
  });
  const db = new LiveOrderStore(':memory:');
  const caps = new CapabilityService(
    { getState: () => state.mode } as any, accounts as any, { resolve: () => ({ isSuper: false }) } as any,
  );
  const trading = new LiveTradingService(
    accounts as any, api as any, instruments, db, { userId: () => state.user } as any,
    { getState: () => state.mode } as any,
  );
  const live = new LiveAccountService(accounts as any, api as any, instruments);
  const simulation = {
    closePosition: () => 'sim-close',
    addPositionMargin: () => 'sim-margin',
    updatePositionRisk: () => 'sim-risk',
  } as any;
  const positions = new PositionsController(simulation, caps, live, trading);
  const orders = new OrdersController(simulation, caps, live, trading);
  return { db, calls, api, state, trading, positions, orders, live };
}

test('同号并发请求只设置一次杠杆、只提交一笔，异参和跨账户复用被拒绝', async () => {
  const { trading, db, calls, state } = fixture();
  const results = await Promise.allSettled(Array.from({ length: 8 }, () => trading.place(input)));
  assert.ok(results.some((r) => r.status === 'fulfilled'));
  for (const result of results) {
    if (result.status === 'rejected') assert.equal(result.reason.code, LIVE_ORDER_ERROR.UNKNOWN);
  }
  assert.equal((await trading.place(input)).orderId, '123');
  assert.equal(calls.leverage, 1);
  assert.equal(calls.orders.length, 1);
  assert.equal(db.list('a').length, 1);
  await assert.rejects(trading.place({ ...input, qty: '1' }), { code: LIVE_ORDER_ERROR.ID_CONFLICT });
  state.account = 'B';
  assert.equal(trading.listOrders().length, 0);
  await assert.rejects(trading.place(input), { code: LIVE_ORDER_ERROR.ID_CONFLICT });
  await assert.rejects(trading.sync(input.clientOrderId), { code: LIVE_ORDER_ERROR.NOT_FOUND });
});

test('下单回执丢失时只查单，找回成交状态和交易所订单号', async () => {
  const { trading, api, calls, state } = fixture();
  state.order = 'filled';
  api.placeOrder = async (_, payload) => { calls.orders.push(payload); throw Error('timeout'); };
  const result = await trading.place(input);
  assert.equal(result.status, 'filled');
  assert.equal(result.exchangeOrderId, '123');
  assert.deepEqual(calls.lookup, [{ instId: symbol, clOrdId: input.clientOrderId }]);
  assert.equal(calls.orders.length, 1);
});

test('超时或重复编号且查不到时保留 unknown，重新同步后可撤单', async () => {
  for (const response of [null, { code: '50004' }, { code: '1', data: [{ sCode: '51016' }] }]) {
    const { trading, db, state, api, calls } = fixture();
    state.order = '';
    api.placeOrder = async (_, payload) => { calls.orders.push(payload); return response; };
    await assert.rejects(trading.place(input), { code: LIVE_ORDER_ERROR.UNKNOWN });
    await assert.rejects(trading.place(input), { code: LIVE_ORDER_ERROR.UNKNOWN });
    assert.equal(calls.orders.length, 1);
    assert.equal(db.get(input.clientOrderId, 'a')?.localStatus, 'unknown');
    state.order = 'partially_filled';
    const synced = await trading.sync(input.clientOrderId);
    assert.equal(synced.orderId, '123');
    assert.equal(synced.localStatus, 'partially_filled');
    state.order = 'canceled';
    assert.equal((await trading.cancel('123')).status, 'cancelled');
  }
});

test('拒单重放仍是拒单，不能显示为下单成功', async () => {
  const { api, trading, calls } = fixture();
  api.placeOrder = async () => ok({ sCode: '51008', sMsg: 'insufficient' });
  await assert.rejects(trading.place(input), { code: LIVE_ORDER_ERROR.REJECTED });
  await assert.rejects(trading.place(input), { code: LIVE_ORDER_ERROR.REJECTED });
  assert.equal(calls.leverage, 1);
});

test('撤单受理后保持待确认，成交终态不被过期挂单回执覆盖', async () => {
  const { trading, state, db } = fixture();
  await trading.place(input);
  const stale = db.get(input.clientOrderId, 'a')!;
  assert.equal((await trading.cancel('123')).status, 'cancel_pending');
  state.order = 'filled';
  const result = await trading.sync(input.clientOrderId);
  assert.equal(result.status, 'filled');
  assert.equal(result.localStatus, result.exchangeStatus);
  assert.equal(db.saveStatus(stale).localStatus, 'filled');
});

test('撤单检查逐笔拒绝码，撤单回执与成交竞态以查询结果为准', async () => {
  const { trading, state, api } = fixture();
  await trading.place(input);
  api.cancelOrder = async () => ok({ sCode: '51400' });
  await assert.rejects(trading.cancel('123'), { code: LIVE_ORDER_ERROR.REJECTED });
  api.cancelOrder = async () => ack;
  state.order = 'filled';
  assert.equal((await trading.cancel('123')).status, 'filled');
  state.order = '';
  assert.equal((await trading.cancel('external', symbol)).status, 'cancel_pending');
});

test('列表按用户限制终态记录，保留在途订单和历史幂等键', async () => {
  const { trading, db } = fixture();
  await trading.place(input);
  const row = db.get(input.clientOrderId, 'a')!;
  for (const userId of ['a', 'b']) {
    for (let n = 0; n < 1001; n++) {
      assert.ok(db.reserve({ ...row, userId, clientOrderId: String(n), localStatus: 'filled' }));
    }
    assert.equal(db.get('0', userId)?.localStatus, 'filled');
  }
  assert.equal(db.list('b').length, 1000);
  assert.equal(db.list('a').length, 1001);
  assert.ok(db.list('a').some((r) => r.clientOrderId === input.clientOrderId));
  assert.equal(db.reserve(row), false);
});

test('实盘快捷平仓验证仓位和方向，按真实逐仓模式卖出两张', async () => {
  const { positions, live, calls, api } = fixture();
  api.getPositions = async () => ({
    code: '0', data: [{ ...position, mgnMode: 'cross', posId: '12' }, position],
  });
  const [cross, isolated] = await live.getPositions();
  assert.notEqual(cross.id, isolated.id);
  const id = String(isolated.id);
  assert.equal(isolated.marginMode, 'isolated');
  await assert.rejects(positions.closePosition('stale', input), { code: LIVE_ORDER_ERROR.INVALID });
  await assert.rejects(positions.closePosition(id, { ...input, side: 'short' }), { code: LIVE_ORDER_ERROR.INVALID });
  await assert.rejects(positions.closePosition(id, { ...input, qty: '1' }), { code: LIVE_ORDER_ERROR.INVALID });
  await positions.closePosition(id, input);
  await positions.closePosition(id, input);
  assert.equal(calls.leverage, 0);
  assert.deepEqual(calls.orders, [{
    instId: symbol, tdMode: 'isolated', side: 'sell', posSide: 'long',
    ordType: 'market', sz: '2', clOrdId: input.clientOrderId,
  }]);
});

test('净持仓空单买入平仓携带 reduceOnly，全仓不可追加保证金', async () => {
  const { api, positions, calls, live } = fixture();
  api.getPositions = async () => ok({ ...position, mgnMode: 'cross', posSide: 'net', pos: '-2' });
  const [item] = await live.getPositions();
  const id = String(item.id);
  await positions.closePosition(id, { ...input, side: 'short' });
  assert.equal(calls.orders[0].side, 'buy');
  assert.equal(calls.orders[0].posSide, 'net');
  assert.equal(calls.orders[0].reduceOnly, true);
  assert.equal(calls.orders[0].tdMode, 'cross');
  await assert.rejects(positions.addMargin(id, { mode: 'live', amount: 5 }), { code: LIVE_ORDER_ERROR.INVALID });
  assert.equal(calls.margins.length, 0);
});

test('实盘追加仅限当前逐仓，实盘止盈止损不进入模拟账本', async () => {
  const { positions, calls, live } = fixture();
  const id = String((await live.getPositions())[0].id);
  await assert.rejects(positions.addMargin(id, { mode: 'live', amount: '-5' }));
  await assert.rejects(positions.addMargin(id, { amount: 5 }));
  await assert.rejects(positions.addMargin('stale', { mode: 'live', amount: 5 }));
  await positions.addMargin(id, { mode: 'live', amount: '5.1' });
  assert.deepEqual(calls.margins, [{ instId: symbol, posSide: 'long', amt: '5.1' }]);
  assert.throws(() => positions.updateRisk(id, {}));
});

test('实盘只读拒绝写入，过期页面不能跨模式操作，模拟盘原路径可用', async () => {
  const { state, positions, orders, calls } = fixture();
  state.mode = 'live_readonly';
  await assert.rejects(positions.addMargin('1', { mode: 'live', amount: 5 }));
  await assert.rejects(positions.closePosition('1', input));
  state.mode = 'simulation';
  await assert.rejects(positions.closePosition('1', input));
  await assert.rejects(orders.createOrder(input));
  assert.throws(() => orders.getLiveOrders());
  await assert.rejects(orders.syncLiveOrder(input.clientOrderId));
  assert.equal((await positions.closePosition('1', {})).data, 'sim-close');
  assert.equal((await positions.addMargin('1', { amount: 5 })).data, 'sim-margin');
  assert.equal(positions.updateRisk('1', {}).data, 'sim-risk');
  state.mode = 'live_trading';
  await assert.rejects(orders.createOrder({ ...input, mode: 'simulation' }));
  assert.equal(calls.orders.length + calls.margins.length, 0);
});

test('预检期间切换账户，或者设置杠杆期间切回只读，均不会发单', async () => {
  const { api, state, calls, trading } = fixture();
  const balance = api.getBalance;
  api.getBalance = async () => { state.account = 'B'; return balance(); };
  await assert.rejects(trading.place(input), /账户已变更/);
  assert.equal(calls.leverage, 0);
  api.setLeverage = async () => { state.mode = 'live_readonly'; return ok({}); };
  await assert.rejects(trading.place(input), /未提交订单/);
  assert.equal(calls.orders.length, 0);
});

test('完整平仓沿用原始张数，避免 0.29 / 0.01 被截为 28 张', async () => {
  const { api, positions, calls, live } = fixture();
  api.getPositions = async () => ok({ ...position, pos: '29' });
  const id = String((await live.getPositions())[0].id);
  await positions.closePosition(id, { ...input, qty: '0.29' });
  assert.equal(calls.orders[0].sz, '29');
});

test('旧表升级后双连接争用同一订单号，重启仍保留映射', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'okx-orders-'));
  const file = path.join(dir, 'orders.db');
  const stores: LiveOrderStore[] = [];
  try {
    const old = new DatabaseSync(file);
    try {
      old.exec(`CREATE TABLE live_orders (
        user_id TEXT, client_order_id TEXT, request_hash TEXT, inst_id TEXT,
        side TEXT, action TEXT, order_type TEXT, margin_mode TEXT, qty TEXT, price TEXT,
        leverage REAL, exchange_order_id TEXT, local_status TEXT, exchange_status TEXT,
        error_message TEXT, created_at TEXT, updated_at TEXT, PRIMARY KEY(user_id, client_order_id)
      );
      INSERT INTO live_orders VALUES (
        'a', 'old', 'h', 'BTC-USDT-SWAP', 'long', 'open', 'market', 'cross', '1', NULL, 5,
        '123', 'pending', 'pending', NULL, '2025-01-01', '2025-01-01'
      );`);
    } finally {
      old.close();
    }
    const first = new LiveOrderStore(file);
    stores.push(first);
    const second = new LiveOrderStore(file);
    stores.push(second);
    const oldRow = first.get('old', 'a')!;
    assert.equal(oldRow.exchangeOrderId, '123');
    assert.equal(oldRow.accountId, undefined);
    const next = { ...oldRow, clientOrderId: 'new', accountId: 'A', exchangeOrderId: null };
    assert.equal(first.reserve(next), true);
    assert.equal(second.reserve({ ...next, requestHash: 'conflict' }), false);
    while (stores.length) stores.pop()!.onModuleDestroy();
    const reopened = new LiveOrderStore(file);
    stores.push(reopened);
    assert.equal(reopened.get('new', 'a')?.requestHash, next.requestHash);
    assert.equal(reopened.get('new', 'a')?.accountId, 'A');
    assert.equal(reopened.reserve(next), false);
  } finally {
    while (stores.length) stores.pop()!.onModuleDestroy();
    for (const suffix of ['', '-wal', '-shm', '-journal']) {
      if (fs.existsSync(file + suffix)) fs.unlinkSync(file + suffix);
    }
    fs.rmdirSync(dir);
  }
});
