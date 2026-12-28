import { PredictionListQuery, PredictionHistoryQuery, PredictionBookQuery, PredictionLimitQuery, PredictionSlugQuery } from '../../common/query.dto';
import { PredictionOrderDto, ClosePredictionDto } from '../../common/trading.dto';
import { Body, Controller, ForbiddenException, Get, Headers, NotFoundException, Param, Post, Query } from '@nestjs/common';
import { ok } from '../../common/api-response';
import { SIM_ERROR, SimulationError } from '../simulation/simulation.types';
import { CapabilityService } from '../account/capability.service';
import { Public } from '../auth/public.decorator';
import { PolymarketService } from './polymarket.service';
import { PredictionTradingService } from './prediction-trading.service';

// 预测市场控制器：独立于合约行情 /market，使用 /prediction 前缀
@Controller('prediction')
export class PredictionController {
  constructor(
    private readonly polymarketService: PolymarketService,
    private readonly trading: PredictionTradingService,
    private readonly capabilities: CapabilityService,
  ) {}

  // 市场列表：支持分页、排序和关键词搜索
  @Public()
  @Get('markets')
  async getMarkets(
    @Query() { limit, offset, sort, keyword }: PredictionListQuery,
  ) {
    const result = await this.polymarketService.listMarkets({
      limit: limit ?? 24,
      offset: offset ?? 0,
      sort,
      keyword,
    });
    return ok(result);
  }

  // 市场详情：问题、概率、盘口摘要、相关市场
  @Public()
  @Get('markets/:slug')
  async getMarket(@Param('slug') slug: string) {
    const detail = await this.polymarketService.getMarketDetail(slug);
    if (!detail) throw new NotFoundException('预测市场不存在');
    return ok(detail);
  }

  // YES 概率走势
  @Public()
  @Get('markets/:slug/history')
  async getHistory(@Param('slug') slug: string, @Query() { interval = '1w' }: PredictionHistoryQuery) {
    const history = await this.polymarketService.getHistory(slug, interval);
    if (!history) throw new NotFoundException('预测市场不存在');
    return ok(history);
  }

  // YES 代币订单簿
  @Public()
  @Get('markets/:slug/orderbook')
  async getOrderBook(@Param('slug') slug: string, @Query() { depth }: PredictionBookQuery) {
    const book = await this.polymarketService.getOrderBook(slug, depth ?? 20);
    if (!book) throw new NotFoundException('预测市场不存在');
    return ok(book);
  }

  // 最近成交
  @Public()
  @Get('markets/:slug/trades')
  async getTrades(@Param('slug') slug: string, @Query() { limit }: PredictionLimitQuery) {
    const trades = await this.polymarketService.getTrades(slug, limit ?? 50);
    if (trades === null) {
      throw new NotFoundException('预测市场不存在');
    }
    return ok({ slug, list: trades });
  }

  // ---- 模拟交易（与合约模拟盘共用同一份钱包）----

  // 当前预测持仓
  @Get('positions')
  async getPositions(
    @Headers('authorization') authorization?: string,
    @Headers('x-simulation-overlay') overlay?: string,
  ) {
    const capability = this.capabilities.assert('predictionPositions', authorization, overlay);
    const matrix = this.capabilities.getMatrix(authorization, overlay);
    const list = await this.trading.getPositions();
    return ok({
      mode: matrix.state === 'simulation' ? 'simulation' : 'live',
      source: capability.source,
      overlay: matrix.overlayEnabled,
      list,
    });
  }

  // 预测成交记录
  @Get('orders')
  getOrders(
    @Query() { slug }: PredictionSlugQuery,
    @Headers('authorization') authorization?: string,
    @Headers('x-simulation-overlay') overlay?: string,
  ) {
    const capability = this.capabilities.assert('predictionPositions', authorization, overlay);
    const matrix = this.capabilities.getMatrix(authorization, overlay);
    return ok({
      mode: matrix.state === 'simulation' ? 'simulation' : 'live',
      source: capability.source,
      overlay: matrix.overlayEnabled,
      list: this.trading.getOrders(slug),
    });
  }

  // 买入/卖出预测份额（市价成交）
  @Post('orders')
  async placeOrder(
    @Body() body: PredictionOrderDto,
    @Headers('authorization') authorization?: string,
    @Headers('x-simulation-overlay') overlay?: string,
  ) {
    this.capabilities.assert('predictionTrade', authorization, overlay);
    return ok(await this.trading.placeOrder(body));
  }

  // 按持仓 id 平仓（qty 不传表示全部卖出）
  @Post('positions/:id/close')
  async closePosition(
    @Param('id') id: string,
    @Body() body: ClosePredictionDto,
    @Headers('authorization') authorization?: string,
    @Headers('x-simulation-overlay') overlay?: string,
  ) {
    this.capabilities.assert('predictionTrade', authorization, overlay);
    try {
      return ok(await this.trading.closePosition(id, body?.qty));
    } catch (error) {
      if (error instanceof SimulationError && error.code === SIM_ERROR.POSITION_NOT_FOUND) {
        throw new ForbiddenException('无权访问该预测持仓');
      }
      throw error;
    }
  }
}
