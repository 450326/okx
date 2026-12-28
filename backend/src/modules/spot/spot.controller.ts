import { ExchangeQuery, TickersQuery, CandlesQuery, SymbolQuery } from '../../common/query.dto';
import { SpotOrderDto } from '../../common/trading.dto';
import { Body, Controller, Get, Headers, Post, Query } from '@nestjs/common';
import { ok } from '../../common/api-response';
import { MarketService } from '../market/market.service';
import { SimulationState } from '../simulation/simulation-state';
import { CapabilityService } from '../account/capability.service';
import { Public } from '../auth/public.decorator';

// 现货行情 + 现货模拟交易
@Controller('spot')
export class SpotController {
  constructor(
    private readonly market: MarketService,
    private readonly sim: SimulationState,
    private readonly capabilities: CapabilityService,
  ) {}

  @Public()
  @Get('markets')
  async getMarkets(@Query() { exchange = 'okx' }: ExchangeQuery) {
    const list = await this.market.getSpotSymbols(exchange);
    return ok({ exchange, list });
  }

  @Public()
  @Get('tickers')
  async getTickers(
    @Query() { symbols, exchange = 'okx' }: TickersQuery,
  ) {
    const list = await this.market.getSpotTickers(
      symbols?.split(',').filter(Boolean),
      exchange,
    );
    return ok({ exchange, list });
  }

  @Public()
  @Get('klines')
  async getKlines(
    @Query() { symbol = 'BTC-USDT', interval = '5m', exchange = 'okx', limit }: CandlesQuery,
  ) {
    const list = await this.market.getSpotKlines(
      symbol,
      interval,
      exchange,
      limit ?? 1000,
    );
    return ok({ symbol, interval, list });
  }

  @Get('holdings')
  async getHoldings(
    @Headers('authorization') authorization?: string,
    @Headers('x-simulation-overlay') overlay?: string,
  ) {
    const capability = this.capabilities.assert('spotHoldings', authorization, overlay);
    const matrix = this.capabilities.getMatrix(authorization, overlay);
    const list = await this.sim.getSpotHoldings();
    return ok({
      mode: matrix.state === 'simulation' ? 'simulation' : 'live',
      source: capability.source,
      overlay: matrix.overlayEnabled,
      list,
    });
  }

  @Get('orders')
  getOrders(
    @Query() { symbol }: SymbolQuery,
    @Headers('authorization') authorization?: string,
    @Headers('x-simulation-overlay') overlay?: string,
  ) {
    const capability = this.capabilities.assert('spotHoldings', authorization, overlay);
    const matrix = this.capabilities.getMatrix(authorization, overlay);
    return ok({
      mode: matrix.state === 'simulation' ? 'simulation' : 'live',
      source: capability.source,
      overlay: matrix.overlayEnabled,
      list: this.sim.getSpotOrders(symbol),
    });
  }

  @Post('orders')
  async placeOrder(
    @Body() body: SpotOrderDto,
    @Headers('authorization') authorization?: string,
    @Headers('x-simulation-overlay') overlay?: string,
  ) {
    this.capabilities.assert('spotTrade', authorization, overlay);
    return ok(await this.sim.placeSpotOrder(body));
  }
}
