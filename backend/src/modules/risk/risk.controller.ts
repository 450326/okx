import { EventsQuery, AllEventsQuery } from '../../common/query.dto';
import { Controller, ForbiddenException, Get, Query } from '@nestjs/common';
import { ok } from '../../common/api-response';
import { RequestContextService } from '../auth/request-context.service';
import { SimulationRepository } from '../simulation/simulation.repository';

@Controller('risk')
export class RiskController {
  constructor(
    private readonly repository: SimulationRepository,
    private readonly context: RequestContextService,
  ) {}

  @Get('events')
  events(@Query() { limit }: EventsQuery) {
    return ok({
      list: this.repository.listRiskEvents(
        this.context.userId(),
        limit ?? 50,
      ),
    });
  }

  @Get('stats')
  stats() {
    if (!this.context.isSuper()) {
      throw new ForbiddenException('仅超级管理员可查看风控统计');
    }
    return ok(this.repository.riskStats());
  }

  @Get('events/all')
  allEvents(@Query() { limit }: AllEventsQuery) {
    if (!this.context.isSuper()) {
      throw new ForbiddenException('仅超级管理员可查看全部风控事件');
    }
    return ok({
      list: this.repository.listAllRiskEvents(
        limit ?? 200,
      ),
    });
  }
}
