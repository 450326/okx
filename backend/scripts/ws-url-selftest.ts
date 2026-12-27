import * as assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { test } from 'node:test';
import { ExchangeWsService } from '../src/modules/ws/exchange-ws.service';
import { WsGateway } from '../src/modules/ws/ws.gateway';

// Only exercise the URL builder. No account store, network access or credentials.
const getWsUrl = ExchangeWsService.prototype['getWsUrl'];

for (const [channel, auth, path] of [
  ['tickers', false, 'public'],
  ['candle1m', false, 'business'],
  ['orders', true, 'private'],
] as const) {
  test(`OKX production ${path} uses the default WSS port`, () => {
    assert.equal(getWsUrl('okx', auth, false, channel), `wss://ws.okx.com/ws/v5/${path}`);
  });
  test(`OKX demo ${path} keeps its broker ID on the default WSS port`, () => {
    assert.equal(getWsUrl('okx', auth, true, channel), `wss://wspap.okx.com/ws/v5/${path}?brokerId=9999`);
  });
}

test('OKX without an account uses production public data', () => {
  assert.equal(getWsUrl('okx'), 'wss://ws.okx.com/ws/v5/public');
});

test('Binance keeps its own futures endpoint', () => {
  assert.equal(getWsUrl('binance'), 'wss://fstream.binance.com/ws');
});

class FakeSocket extends EventEmitter {
  closed = false;
  send(data: any) {
    void data;
  }
  close() {
    this.closed = true;
    this.emit('close', 1000, Buffer.alloc(0));
  }
}

function subscriptionHarness(userId = 'user:1') {
  const sockets: FakeSocket[] = [];
  const accounts = {
    getActiveOkx: (id: string | undefined) => (id === userId ? { apiKey: 'fake' } : undefined),
  };
  const service = new ExchangeWsService(accounts as any);
  (service as any).createSocket = () => {
    const socket = new FakeSocket();
    sockets.push(socket);
    return socket;
  };
  const auth = { verifyAccessToken: () => ({ id: userId }) };
  const gateway = new WsGateway(service, auth as any);
  const client: any = {
    id: 'socket-1',
    data: {},
    handshake: { auth: { token: 'test-token' }, query: {}, headers: {} },
    emit: () => undefined,
  };
  gateway.afterInit({ use(middleware: any) {
    middleware(client, (error: unknown) => assert.ifError(error));
  } } as any);
  gateway.handleConnection(client);
  const connections: Map<string, any> = (service as any).connections;
  return { gateway, client, connections, sockets };
}

for (const scenario of ['unsubscribe', 'disconnect'] as const) {
  test(`private subscription ${scenario} releases the upstream connection`, () => {
    const { gateway, client, connections, sockets } = subscriptionHarness();
    gateway.handleSubscribe(client, {
      exchange: 'okx',
      channel: 'positions',
      symbol: 'BTC-USDT-SWAP',
    });
    assert.equal(connections.size, 1);
    const connection = [...connections.values()][0];
    assert.equal(connection.refCount, 1);
    assert.equal(connection.callbacks.size, 1);
    if (scenario === 'unsubscribe') {
      gateway.handleUnsubscribe(client, {
        exchange: 'okx',
        channel: 'positions',
        symbol: 'BTC-USDT-SWAP',
      });
    } else {
      gateway.handleDisconnect(client);
    }
    assert.equal(connections.size, 0);
    assert.equal(sockets[0].closed, true);
  });
}

test('duplicate subscription is idempotent and one unsubscribe closes the connection', () => {
  const { gateway, client, connections, sockets } = subscriptionHarness();
  const payload = { exchange: 'okx', channel: 'orders', symbol: 'ETH-USDT-SWAP' };
  gateway.handleSubscribe(client, payload);
  gateway.handleSubscribe(client, payload);
  assert.equal(connections.size, 1);
  const connection = [...connections.values()][0];
  assert.equal(connection.refCount, 1);
  assert.equal(connection.callbacks.size, 1);
  gateway.handleUnsubscribe(client, payload);
  assert.equal(connections.size, 0);
  assert.equal(sockets[0].closed, true);
});
