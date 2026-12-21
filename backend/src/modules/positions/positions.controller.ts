import { Body, Controller, ForbiddenException, Get, Headers, Param, Post, Put, Query } from '@nestjs/common';
import { ok } from '../../common/api-response';
import { SimulationState } from '../simulation/simulation-state';
import { SIM_ERROR, SimulationError } from '../simulation/simulation.types';
import { CapabilityService } from '../account/capability.service';
import { LiveTradingService, LiveOrderError, LIVE_ORDER_ERROR } from '../account/live-trading.service';
import { LiveAccountService } from '../account/live-account.service';

@Controller('positions')
export class PositionsController {
  constructor(
    private readonly sim: SimulationState,
    private readonly capabilities: CapabilityService,
    private readonly live: LiveAccountService,
    private readonly trading: LiveTradingService,
  ) {}

  @Get()
  async getPositions(
    @Query('symbol') symbol?: string,
    @Headers('authorization') authorization?: string,
    @Headers('x-simulation-overlay') overlay?: string,
  ) {
    const capability = this.capabilities.assert('futuresPositions', authorization, overlay);
    if (capability.source === 'okx') {
      return ok({ mode: 'live', source: 'okx', list: await this.live.getPositions(symbol) });
    }

    const list = await this.sim.getPositions();
    const filtered = symbol ? list.filter((item) => item.symbol === symbol) : list;
    return ok({ mode: 'simulation', source: 'simulation', list: filtered });
  }

  @Put(':id/risk')
  updateRisk(
    @Param('id') id: string,
    @Body() body: { takeProfitPrice?: string | null; stopLossPrice?: string | null },
    @Headers('authorization') authorization?: string,
    @Headers('x-simulation-overlay') overlay?: string,
  ) {
    if (this.capabilities.assert('futuresTrade', authorization, overlay).source === 'okx') {
      throw new ForbiddenException('暂不支持修改实盘止盈止损，请在 OKX 操作');
    }
    try {
      return ok(this.sim.updatePositionRisk(id, body.takeProfitPrice, body.stopLossPrice));
    } catch (error) {
      if (error instanceof SimulationError && error.code === SIM_ERROR.POSITION_NOT_FOUND) {
        throw new ForbiddenException('无权访问该持仓');
      }
      throw error;
    }
  }

  @Post(':id/margin')
  async addMargin(
    @Param('id') id: string,
    @Body() body: { mode?: string; amount?: string | number },
    @Headers('authorization') authorization?: string,
    @Headers('x-simulation-overlay') overlay?: string,
  ) {
    if (this.capabilities.assertTrade(body?.mode, authorization, overlay).source === 'okx') {
      if (body?.mode !== 'live') throw new ForbiddenException('请重新确认实盘追加保证金');
      return ok(await this.trading.addMargin(id, body.amount));
    }
    try {
      return ok(this.sim.addPositionMargin(id, body?.amount ?? 0));
    } catch (error) {
      if (error instanceof SimulationError && error.code === SIM_ERROR.POSITION_NOT_FOUND) {
        throw new ForbiddenException('无权访问该持仓');
      }
      throw error;
    }
  }

  @Post(':id/close')
  async closePosition(
    @Param('id') id: string,
    @Body() body: {
      mode?: string; qty?: string; symbol?: string; side?: 'long' | 'short';
      clientOrderId?: string; leverage?: number;
    },
    @Headers('authorization') authorization?: string,
    @Headers('x-simulation-overlay') overlay?: string,
  ) {
    if (this.capabilities.assertTrade(body?.mode, authorization, overlay).source === 'okx') {
      if (body?.mode !== 'live' || !body.symbol || !body.side || !body.qty) {
        throw new LiveOrderError('请刷新并确认实盘仓位、方向和数量', LIVE_ORDER_ERROR.INVALID);
      }
      return ok(await this.trading.place({
        symbol: body.symbol, side: body.side, action: 'close', orderType: 'market',
        qty: body.qty, leverage: body.leverage, reduceOnly: true,
        positionId: id, clientOrderId: body.clientOrderId,
      }));
    }
    try {
      const result = await this.sim.closePosition(id, body?.qty, body?.symbol);
      return ok(result);
    } catch (error) {
      if (error instanceof SimulationError && error.code === SIM_ERROR.POSITION_NOT_FOUND) {
        throw new ForbiddenException('无权访问该持仓');
      }
      throw error;
    }
  }
}
