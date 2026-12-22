import * as assert from 'node:assert/strict';
import { test } from 'node:test';
import { ExchangeWsService } from '../src/modules/ws/exchange-ws.service';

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
