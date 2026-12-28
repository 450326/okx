import { ExchangeQuery, TickersQuery, CandlesQuery, MarketQuery } from '../../common/query.dto';
// 引入 NestJS 控制器相关装饰器
import { Controller, Get, Query } from '@nestjs/common';
// 引入统一响应成功方法
import { ok } from '../../common/api-response';
// 引入行情数据服务
import { MarketService } from './market.service';
import { Public } from '../auth/public.decorator';

// 行情数据控制器
@Public()
@Controller('market')
export class MarketController {
  constructor(private readonly marketService: MarketService) {}

  // 获取指定交易所支持的交易品种列表
  @Get('symbols')
  async getSymbols(@Query() { exchange = 'okx' }: ExchangeQuery) {
    const list = await this.marketService.getSymbols(exchange);
    return ok({ list });
  }

  // 获取行情 ticker 数据，支持按交易对过滤
  @Get('tickers')
  async getTickers(@Query() { symbols, exchange = 'okx' }: TickersQuery) {
    const requestedSymbols = symbols?.split(',').filter(Boolean);
    const list = await this.marketService.getTickers(requestedSymbols, exchange);
    return ok({ list });
  }

  // 获取 K 线数据，支持指定周期、交易所和历史根数
  @Get('klines')
  async getKlines(
    @Query() { symbol = 'BTC-USDT-SWAP', interval = '5m', exchange = 'okx', limit }: CandlesQuery,
  ) {
    const list = await this.marketService.getKlines(
      symbol,
      interval,
      exchange,
      limit,
    );
    return ok({ symbol, interval, list });
  }

  // 获取订单簿深度数据
  @Get('depth')
  async getDepth(@Query() { symbol = 'BTC-USDT-SWAP', exchange = 'okx' }: MarketQuery) {
    const result = await this.marketService.getDepth(symbol, 20, exchange);
    if (result) return ok(result);
    return ok({ symbol, bids: [], asks: [] });
  }

  // 获取最新成交记录
  @Get('trades')
  async getTrades(@Query() { symbol = 'BTC-USDT-SWAP', exchange = 'okx' }: MarketQuery) {
    const list = await this.marketService.getTrades(symbol, exchange);
    return ok({ symbol, list });
  }
}
