import { Injectable } from '@nestjs/common';
import * as crypto from 'crypto';
import { AccountModeStore } from './account-mode.store';
import { AccountStore, StoredAccount } from './account-store';
import { OkxApiService } from './okx-api.service';
import { OkxInstrumentService, OkxInstrument } from './okx-instrument.service';
import { OkxPosition, positionId, positionSide } from './live-position';
import { LiveOrderRecord, LiveOrderStore } from './live-order.store';
import { SimulationOrderInput } from '../simulation/simulation.types';
import { RequestContextService } from '../auth/request-context.service';
import { ERROR_CODES } from '../../common/error-codes';
import { BusinessError } from '../../common/business-error';

export const LIVE_ORDER_ERROR = {
  ID_CONFLICT: ERROR_CODES.CLIENT_ORDER_ID_CONFLICT,
  REJECTED: ERROR_CODES.LIVE_ORDER_REJECTED,
  UNKNOWN: ERROR_CODES.LIVE_ORDER_UNKNOWN,
  NOT_FOUND: ERROR_CODES.LIVE_ORDER_NOT_FOUND,
  INVALID: ERROR_CODES.LIVE_ORDER_INVALID,
  EXCHANGE_UNAVAILABLE: ERROR_CODES.EXCHANGE_UNAVAILABLE,
} as const;

export class LiveOrderError extends BusinessError {
  constructor(
    message: string,
    code: number,
    readonly clientOrderId?: string,
  ) {
    super(code, message, { clientOrderId: clientOrderId ?? null });
  }
}

type LiveOrderInput = SimulationOrderInput & { positionId?: string };

const TAKER_FEE_RATE = 0.0005;
const SLIPPAGE_RATE = 0.0002;

function num(value: unknown): number {
  const parsed = Number(value);
  return Number.isFinite(parsed) ? parsed : 0;
}

/** 品种参数比对：交易所返回值可能带极小的表示差异，用相对误差判断 */
function sameNumber(a: number, b: number): boolean {
  return Math.abs(a - b) <= 1e-12 * Math.max(1, Math.abs(a), Math.abs(b));
}

@Injectable()
export class LiveTradingService {
  constructor(
    private readonly accountStore: AccountStore,
    private readonly okxApi: OkxApiService,
    private readonly instruments: OkxInstrumentService,
    private readonly orders: LiveOrderStore,
    private readonly context: RequestContextService,
    private readonly mode: AccountModeStore,
  ) {}

  async preview(input: SimulationOrderInput): Promise<Record<string, unknown>> {
    const { payload } = await this.buildPreview(input);
    return payload;
  }

  /** 试算并保留本次使用的品种快照，place() 用它和下单前的实时参数做二次比对 */
  private async buildPreview(
    input: LiveOrderInput,
    account = this.requireAccount(),
  ): Promise<{
    payload: Record<string, unknown>;
    instrument: OkxInstrument;
    position?: OkxPosition;
    contracts: number;
  }> {
    const symbol = this.parseSymbol(input.symbol);
    const instrument = await this.instruments.get(symbol);
    if (instrument.state !== 'live') {
      throw new LiveOrderError(
        `${symbol} 当前状态为 ${instrument.state}，暂不可下单`,
        LIVE_ORDER_ERROR.INVALID,
      );
    }
    const ticker = await this.okxApi.getTicker(symbol);
    const quote = ticker?.data?.[0];
    const last = num(quote?.last);
    const bid = num(quote?.bidPx) || last;
    const ask = num(quote?.askPx) || last;
    if (!last) throw new LiveOrderError('OKX 行情暂不可用', LIVE_ORDER_ERROR.EXCHANGE_UNAVAILABLE);

    if (!['long', 'short'].includes(input.side) || !['open', 'close'].includes(input.action)
      || !['market', 'limit'].includes(input.orderType)) {
      throw new LiveOrderError('下单方向、开平仓或订单类型无效', LIVE_ORDER_ERROR.INVALID);
    }
    const { side, action, orderType } = input;
    const marginMode: 'cross' | 'isolated' =
      input.marginMode === 'cross' ? 'cross' : 'isolated';
    const leverage = Math.max(1, Math.round(Number(input.leverage) || 10));
    if (action === 'open' && leverage > instrument.maxLeverage) {
      throw new LiveOrderError(`杠杆超过 ${symbol} 最大限制 ${instrument.maxLeverage}x`, LIVE_ORDER_ERROR.INVALID);
    }

    const position = action === 'close'
      ? await this.findPosition(account, { symbol, side, id: input.positionId, marginMode })
      : undefined;
    const effectiveMarginMode = position?.mgnMode ?? marginMode;
    const positionQty = position
      ? this.instruments.contractsToQty(Math.abs(num(position.pos)), instrument)
      : 0;
    const qty = input.qty === undefined || input.qty === '' ? positionQty : Number(input.qty);
    if (!Number.isFinite(qty) || qty <= 0) {
      throw new LiveOrderError('下单数量必须大于 0', LIVE_ORDER_ERROR.INVALID);
    }
    if (position && qty > positionQty && !sameNumber(qty, positionQty)) {
      throw new LiveOrderError('平仓数量超过当前持仓，请刷新后确认', LIVE_ORDER_ERROR.INVALID);
    }

    const price =
      orderType === 'limit'
        ? this.instruments.priceToTick(Number(input.price), instrument)
        : action === 'open'
          ? side === 'long'
            ? ask * (1 + SLIPPAGE_RATE)
            : bid * (1 - SLIPPAGE_RATE)
          : side === 'long'
            ? bid * (1 - SLIPPAGE_RATE)
            : ask * (1 + SLIPPAGE_RATE);
    if (!Number.isFinite(price) || price <= 0) {
      throw new LiveOrderError('委托价格必须大于 0', LIVE_ORDER_ERROR.INVALID);
    }

    // 整仓平仓直接使用交易所张数，避免“张数 → 币数 → 向下取整”损失一档。
    const contracts = position && sameNumber(qty, positionQty)
      ? Math.abs(num(position.pos))
      : this.instruments.qtyToContracts(qty, instrument);
    if (contracts < instrument.minSz) {
      throw new LiveOrderError(
        `数量低于 ${symbol} 最小下单量 ${instrument.minSz * instrument.ctVal}`,
        LIVE_ORDER_ERROR.INVALID,
      );
    }

    const balance = await this.getAvailableBalance(account);
    const notional = qty * price;
    const margin = action === 'open' ? notional / leverage : 0;
    const fee = notional * TAKER_FEE_RATE;
    const maxQty =
      action === 'close'
        ? positionQty
        : (() => {
            const baseStep = Math.max(instrument.lotSz * instrument.ctVal, 1e-12);
            const raw = balance / (price / leverage + price * TAKER_FEE_RATE);
            return Math.max(0, Math.floor(raw / baseStep) * baseStep);
          })();

    return {
      payload: {
        symbol,
        side,
        action,
        orderType,
        leverage,
        marginMode: effectiveMarginMode,
        qty: String(qty),
        markPrice: String(last),
        price: String(price),
        estimatedNotional: String(notional),
        estimatedMargin: String(margin),
        estimatedFee: String(fee),
        estimatedLiquidationPrice: String(this.liquidationPrice(side, price, leverage)),
        maxQty: String(maxQty),
        availableBalance: String(balance),
      },
      instrument,
      position,
      contracts,
    };
  }

  async place(input: LiveOrderInput): Promise<Record<string, unknown>> {
    const account = this.requireAccount();
    const symbol = this.parseSymbol(input.symbol);
    const clientOrderId = String(input.clientOrderId || '').trim();
    if (!/^[A-Za-z0-9]{1,32}$/.test(clientOrderId)) {
      throw new LiveOrderError('实盘下单必须提供合法的 clientOrderId', LIVE_ORDER_ERROR.INVALID);
    }
    if (input.takeProfitPrice || input.stopLossPrice) {
      throw new LiveOrderError('实盘下单暂不支持同时设置止盈止损，请先下主单', LIVE_ORDER_ERROR.INVALID);
    }

    const requestHash = this.hashRequest(input, symbol);
    const userId = this.context.userId();
    const existing = this.orders.get(clientOrderId, userId);
    if (existing) return this.replay(existing, requestHash, account);

    const { payload: preview, instrument: previewInstrument, position, contracts } = await this.buildPreview(input, account);
    // 二次品种校验：试算到真正下单之间，交易所侧的合约参数可能已经变化
    // （ctVal/lotSz/minSz/tickSz 调整、暂停交易、最大杠杆下调）。
    // 这里强制回源一次，任何一项不一致都要求重新试算，避免按用户没看到的参数下单。
    const instrument = await this.instruments.get(symbol, { fresh: true });
    this.assertInstrumentUnchanged(symbol, previewInstrument, instrument);

    const qty = Number(preview.qty);
    if (!(contracts > 0) || contracts < instrument.minSz) {
      throw new LiveOrderError(
        `数量低于 ${symbol} 最小下单量 ${instrument.minSz * instrument.ctVal}`,
        LIVE_ORDER_ERROR.INVALID,
        clientOrderId,
      );
    }
    const { side, action, orderType } = input;
    const marginMode: 'cross' | 'isolated' =
      preview.marginMode === 'cross' ? 'cross' : 'isolated';
    const leverage = Number(preview.leverage) || 10;
    if (action === 'open' && leverage > instrument.maxLeverage) {
      throw new LiveOrderError(
        `杠杆超过 ${symbol} 最大限制 ${instrument.maxLeverage}x`,
        LIVE_ORDER_ERROR.INVALID,
        clientOrderId,
      );
    }
    const orderSide =
      action === 'open'
        ? side === 'long'
          ? 'buy'
          : 'sell'
        : side === 'long'
          ? 'sell'
          : 'buy';

    const now = new Date().toISOString();
    const record: LiveOrderRecord = {
      userId,
      accountId: account.id,
      clientOrderId,
      requestHash,
      instId: symbol,
      side,
      action,
      orderType,
      marginMode,
      qty: String(qty),
      price: orderType === 'limit' ? String(preview.price) : null,
      leverage: Number(preview.leverage),
      exchangeOrderId: null,
      localStatus: 'submitting',
      exchangeStatus: null,
      errorMessage: null,
      createdAt: now,
      updatedAt: now,
    };
    this.assertTradingAccount(account);
    if (!this.orders.reserve(record)) {
      return this.replay(this.orders.get(clientOrderId, userId)!, requestHash, account);
    }

    // 先持久化占位，再执行任何有副作用的交易所请求。
    if (action === 'open') {
      const leverageResult = await this.okxApi.setLeverage(account, {
        instId: symbol, lever: String(leverage), mgnMode: marginMode, posSide: side,
      }).catch(() => null);
      if (leverageResult?.code !== '0') {
        this.reject(record, leverageResult?.msg || 'OKX 设置杠杆失败，未提交订单');
      }
    }

    const payload: Parameters<OkxApiService['placeOrder']>[1] = {
      instId: symbol,
      tdMode: marginMode,
      side: orderSide,
      posSide: position?.posSide ?? side,
      ...(position?.posSide === 'net' ? { reduceOnly: true } : {}),
      ordType: orderType,
      sz: this.formatNumber(contracts, instrument.lotSz),
      clOrdId: clientOrderId,
    };
    if (orderType === 'limit') {
      payload.px = this.formatNumber(Number(preview.price), instrument.tickSz);
    }

    if (!this.canStillTrade(account)) {
      this.reject(record, '交易模式或账户已变更，未提交订单');
    }
    // clOrdId 只在挂单中唯一。丢失回执时再次 POST 可能创建第二笔已成交订单。
    const response = await this.okxApi.placeOrder(account, payload).catch(() => null);
    const item = response?.data?.[0];
    if (response?.code === '0' && item?.sCode === '0' && item.ordId) {
      return this.resultOf(this.orders.saveStatus({
        ...record, exchangeOrderId: item.ordId, localStatus: 'pending', exchangeStatus: 'pending',
      }));
    }
    if (this.ambiguous(response) || this.isDuplicateClientOrderId(response)) {
      const found = await this.lookup(account, symbol, { clOrdId: clientOrderId });
      if (found) return this.resultOf(this.reconcile(record, found));

      const saved = this.orders.saveStatus({
        ...record, localStatus: 'unknown', errorMessage: '下单结果未知，请按原订单号同步，勿重复下单',
      });
      return this.replay(saved, requestHash, account);
    }
    this.reject(record, item?.sMsg || response?.msg || 'OKX 拒单');
  }

  /** 仅在预期的成功回执校验未通过时调用。 */
  private ambiguous(response: any): boolean {
    const code = response?.code;
    const itemCode = response?.data?.[0]?.sCode;
    return !code || [code, itemCode].some((v) => ['50004', '50013', '51149'].includes(v))
      || (code === '0' && (!itemCode || itemCode === '0'));
  }

  private reject(record: LiveOrderRecord, message: string): never {
    this.orders.saveStatus({
      ...record, localStatus: 'rejected', exchangeStatus: 'rejected', errorMessage: message,
    });
    throw new LiveOrderError(message, LIVE_ORDER_ERROR.REJECTED, record.clientOrderId);
  }

  private replay(record: LiveOrderRecord, hash: string, account: StoredAccount) {
    if (record.requestHash !== hash || (record.accountId && record.accountId !== account.id)) {
      throw new LiveOrderError('clientOrderId 已用于另一笔订单', LIVE_ORDER_ERROR.ID_CONFLICT);
    }
    if (record.localStatus === 'rejected') {
      throw new LiveOrderError(record.errorMessage || '订单已拒绝', LIVE_ORDER_ERROR.REJECTED, record.clientOrderId);
    }
    if (['submitting', 'unknown'].includes(record.localStatus)) {
      throw new LiveOrderError(
        record.errorMessage || '订单正在确认，请按原订单号同步，勿重复下单',
        LIVE_ORDER_ERROR.UNKNOWN,
        record.clientOrderId,
      );
    }
    return this.resultOf(record);
  }

  async cancel(orderId: string, symbol?: string): Promise<Record<string, unknown>> {
    const account = this.requireAccount();
    const record = this.orders.findByExchangeOrderId(orderId, this.context.userId());
    const instId = record?.instId ?? symbol;
    if (!instId || (record && symbol && record.instId !== symbol)
      || (record?.accountId && record.accountId !== account.id)) {
      throw new LiveOrderError('请核对交易账户和待撤订单的交易对', LIVE_ORDER_ERROR.NOT_FOUND);
    }
    this.assertTradingAccount(account);
    const response = await this.okxApi.cancelOrder(account, { instId, ordId: orderId }).catch(() => null);
    const item = response?.data?.[0];
    const accepted = response?.code === '0' && item?.sCode === '0';
    if (!accepted && !this.ambiguous(response)) {
      throw new LiveOrderError(item?.sMsg || response?.msg || 'OKX 撤单失败', LIVE_ORDER_ERROR.REJECTED);
    }
    // 撤单受理并非终态。即使交易所先成交再处理撤单，也以查询结果为准。
    const pending = record && this.orders.saveStatus({ ...record, localStatus: 'cancel_pending' });
    const found = await this.lookup(account, instId, { ordId: orderId });
    if (found && pending) return this.resultOf(this.reconcile(pending, found));
    const status = found ? this.mapExchangeStatus(found.state) : null;
    return {
      orderId,
      status: status === 'filled' || status === 'cancelled' ? status : pending?.localStatus ?? 'cancel_pending',
      exchangeStatus: status,
      source: 'okx',
    };
  }

  listOrders(): Record<string, unknown>[] {
    const account = this.requireAccount();
    return this.orders.list(this.context.userId(), account.id)
      .map((order) => this.resultOf(order));
  }

  async sync(clientOrderId: string): Promise<Record<string, unknown>> {
    const record = this.orders.get(clientOrderId, this.context.userId());
    const account = this.requireAccount();
    if (!record || (record.accountId && record.accountId !== account.id)) {
      throw new LiveOrderError('当前实盘账户没有此订单', LIVE_ORDER_ERROR.NOT_FOUND, clientOrderId);
    }
    const order = await this.lookup(account, record.instId,
      record.exchangeOrderId ? { ordId: record.exchangeOrderId } : { clOrdId: clientOrderId });
    if (!order) {
      throw new LiveOrderError('尚未查到订单最新状态，请稍后同步', LIVE_ORDER_ERROR.UNKNOWN, clientOrderId);
    }
    return this.resultOf(this.reconcile(record, order));
  }

  private reconcile(record: LiveOrderRecord, order: { state: string; ordId: string }) {
    const status = this.mapExchangeStatus(order.state);
    const cancelling = record.localStatus === 'cancel_pending'
      && (status === 'pending' || status === 'partially_filled');
    return this.orders.saveStatus({
      ...record,
      exchangeOrderId: order.ordId,
      localStatus: cancelling ? 'cancel_pending' : status,
      exchangeStatus: status,
      errorMessage: null,
    });
  }

  /**
   * 下单前比对「试算时的品种快照」与「下单前实时拉取的品种参数」。
   * 任何一项不一致都拒绝发单，让用户重新试算，而不是按没看到的参数成交。
   */
  private assertInstrumentUnchanged(
    symbol: string,
    snapshot: OkxInstrument,
    current: OkxInstrument,
  ): void {
    if (current.state !== 'live') {
      throw new LiveOrderError(
        `${symbol} 当前状态为 ${current.state}，暂不可下单`,
        LIVE_ORDER_ERROR.INVALID,
      );
    }
    const changed = (['ctVal', 'lotSz', 'minSz', 'tickSz'] as const).filter(
      (field) => !sameNumber(snapshot[field], current[field]),
    );
    if (changed.length) {
      throw new LiveOrderError(
        `${symbol} 的 ${changed.join(' / ')} 在试算后发生变化，请重新试算后再下单`,
        LIVE_ORDER_ERROR.INVALID,
      );
    }
  }

  private resultOf(record: LiveOrderRecord): Record<string, unknown> {
    return {
      orderId: record.exchangeOrderId || record.clientOrderId,
      clientOrderId: record.clientOrderId,
      exchangeOrderId: record.exchangeOrderId,
      status: record.localStatus,
      localStatus: record.localStatus,
      exchangeStatus: record.exchangeStatus,
      mismatch: Boolean(
        record.exchangeStatus &&
          !['unknown', 'cancel_pending'].includes(record.localStatus) &&
          record.localStatus !== record.exchangeStatus,
      ),
      symbol: record.instId,
      side: record.side,
      action: record.action,
      orderType: record.orderType,
      marginMode: record.marginMode || 'isolated',
      qty: record.qty,
      price: record.price,
      leverage: record.leverage,
      errorMessage: record.errorMessage,
      createdAt: record.createdAt,
      updatedAt: record.updatedAt,
    };
  }

  private canStillTrade(account: StoredAccount): boolean {
    return this.mode.getState() === 'live_trading' && this.accountStore.getActiveOkx()?.id === account.id;
  }

  private assertTradingAccount(account: StoredAccount) {
    if (!this.canStillTrade(account)) {
      throw new LiveOrderError('交易模式或账户已变更，请刷新后重新确认', ERROR_CODES.CAPABILITY_DISABLED);
    }
  }

  private requireAccount(): StoredAccount {
    const account = this.accountStore.getActiveOkx();
    if (!account) {
      throw new LiveOrderError('未找到已激活的 OKX API 账户', ERROR_CODES.LIVE_ACCOUNT_REQUIRED);
    }
    return account;
  }

  private isDuplicateClientOrderId(response: any): boolean {
    const code = String(response?.code || '');
    const item = response?.data?.[0];
    const sCode = String(item?.sCode || '');
    const text = `${response?.msg || ''} ${item?.sMsg || ''}`;
    return code === '51016' || sCode === '51016' || /duplicat|clOrdId/i.test(text);
  }

  private async lookup(
    account: StoredAccount,
    instId: string,
    key: { ordId: string } | { clOrdId: string },
  ): Promise<{ state: string; ordId: string } | null> {
    try {
      const result = await this.okxApi.getOrder(account, { instId, ...key });
      const order = result?.data?.[0];
      if (result?.code !== '0' || !order?.ordId || !order.state) return null;
      if (order.instId && order.instId !== instId) return null;
      if ('ordId' in key && order.ordId !== key.ordId) return null;
      if ('clOrdId' in key && order.clOrdId && order.clOrdId !== key.clOrdId) return null;
      return order;
    } catch {
      return null;
    }
  }

  private async getAvailableBalance(account: StoredAccount): Promise<number> {
    const result = await this.okxApi.getBalance(account);
    if (!result || result.code !== '0') {
      throw new LiveOrderError(result?.msg || 'OKX 余额读取失败', LIVE_ORDER_ERROR.EXCHANGE_UNAVAILABLE);
    }
    const usdt = result.data?.[0]?.details?.find((detail: any) => detail.ccy === 'USDT');
    return num(usdt?.availBal ?? usdt?.eq);
  }

  private async findPosition(
    account: StoredAccount,
    expected: { id?: string; symbol?: string; side?: 'long' | 'short'; marginMode?: string },
  ): Promise<OkxPosition> {
    const result = await this.okxApi.getPositions(account, 'SWAP');
    if (result?.code !== '0') {
      throw new LiveOrderError(result?.msg || 'OKX 持仓读取失败', LIVE_ORDER_ERROR.EXCHANGE_UNAVAILABLE);
    }
    let matches = (result.data as OkxPosition[] || []).filter((item) =>
      Math.abs(num(item.pos)) > 0 && item.instId.endsWith('-USDT-SWAP')
      && ['long', 'short', 'net'].includes(item.posSide)
      && ['isolated', 'cross'].includes(item.mgnMode)
      && (!expected.id || positionId(item) === expected.id)
      && (!expected.symbol || item.instId === expected.symbol)
      && (!expected.side || positionSide(item) === expected.side),
    );
    if (matches.length > 1 && expected.marginMode) {
      matches = matches.filter((item) => item.mgnMode === expected.marginMode);
    }
    if (matches.length !== 1) {
      throw new LiveOrderError('无法唯一匹配 OKX 持仓，请刷新仓位后重试', LIVE_ORDER_ERROR.INVALID);
    }
    return matches[0];
  }

  async addMargin(id: string, amount?: string | number) {
    const amt = String(amount ?? '').trim();
    if (!id || !/^\d+(?:\.\d+)?$/.test(amt) || !(num(amt) > 0)) {
      throw new LiveOrderError('请输入大于零的保证金金额', LIVE_ORDER_ERROR.INVALID);
    }
    const account = this.requireAccount();
    const position = await this.findPosition(account, { id });
    if (position.mgnMode !== 'isolated') {
      throw new LiveOrderError('只有逐仓持仓可以追加保证金', LIVE_ORDER_ERROR.INVALID);
    }
    this.assertTradingAccount(account);
    const result = await this.okxApi.addPositionMargin(account, {
      instId: position.instId, posSide: position.posSide, amt,
    }).catch(() => null);
    if (result?.code === '0' && result.data?.[0]?.type === 'add') {
      return { id, source: 'okx', status: 'accepted' };
    }
    if (this.ambiguous(result)) {
      throw new LiveOrderError('追加结果未知，请先在 OKX 核对保证金，勿重复追加', LIVE_ORDER_ERROR.UNKNOWN);
    }
    throw new LiveOrderError(result?.msg || 'OKX 追加保证金失败', LIVE_ORDER_ERROR.REJECTED);
  }

  private parseSymbol(symbol: string): string {
    const value = String(symbol || '').trim().toUpperCase();
    if (!value.endsWith('-USDT-SWAP')) {
      throw new LiveOrderError('实盘下单目前只支持 USDT 永续合约', LIVE_ORDER_ERROR.INVALID);
    }
    return value;
  }

  private hashRequest(input: LiveOrderInput, symbol: string): string {
    return crypto
      .createHash('sha256')
      .update(
        JSON.stringify({
          symbol,
          positionId: input.positionId,
          side: input.side,
          action: input.action,
          orderType: input.orderType,
          leverage: input.leverage,
          marginMode: input.marginMode ?? 'isolated',
          qty: input.qty,
          price: input.price ?? null,
          reduceOnly: input.reduceOnly ?? input.action === 'close',
          takeProfitPrice: input.takeProfitPrice ?? null,
          stopLossPrice: input.stopLossPrice ?? null,
        }),
      )
      .digest('hex');
  }

  private liquidationPrice(side: 'long' | 'short', entryPrice: number, leverage: number): number {
    const factor = side === 'long' ? 1 - 1 / leverage + 0.005 : 1 + 1 / leverage - 0.005;
    return Math.max(0, entryPrice * factor);
  }

  private mapExchangeStatus(state: string): string {
    const map: Record<string, string> = {
      live: 'pending',
      partially_filled: 'partially_filled',
      filled: 'filled',
      canceled: 'cancelled',
      mmp_canceled: 'cancelled',
    };
    return map[state] || state || 'unknown';
  }

  private formatNumber(value: number, step: number): string {
    const decimals = Math.max(0, (String(step).split('.')[1] || '').length);
    const fixed = value.toFixed(decimals);
    return fixed.includes('.') ? fixed.replace(/0+$/, '').replace(/\.$/, '') : fixed;
  }
}
