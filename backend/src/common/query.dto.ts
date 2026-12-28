import { Transform } from 'class-transformer';
import { IsIn, IsInt, IsOptional, IsString, Length, Matches, Max, Min } from 'class-validator';

// Explicit conversion keeps empty, fractional, repeated and non-decimal query values invalid.
const QueryInteger = () => Transform(({ value }) =>
  typeof value === 'string' && /^\d+$/.test(value) ? Number(value) : value,
);

export class SymbolQuery {
  @IsOptional() @IsString() @Matches(/^\S{1,128}$/) symbol?: string;
}

export class ExchangeQuery {
  @IsOptional() @IsIn(['okx', 'binance', 'coinbase', 'uniswap']) exchange?: string;
}

export class TickersQuery extends ExchangeQuery {
  @IsOptional() @IsString() @Length(1, 8192) symbols?: string;
}

export class MarketQuery extends ExchangeQuery {
  @IsOptional() @IsString() @Matches(/^\S{1,128}$/) symbol?: string;
}

export class CandlesQuery extends MarketQuery {
  @IsOptional() @IsString() @Matches(/^[1-9]\d{0,3}[smhHdDwWM](?:utc)?$/) interval?: string;
  @IsOptional() @QueryInteger() @IsInt() @Min(1) @Max(1500) limit?: number;
}

export class AccountQuery {
  @IsOptional() @IsIn(['simulation']) mode?: string;
}

export class EquityQuery extends AccountQuery {
  @IsOptional() @IsIn(['1d', '7d', '30d', '90d', '1y']) range?: string;
}

export class EventsQuery {
  @IsOptional() @QueryInteger() @IsInt() @Min(1) @Max(200) limit?: number;
}

export class AllEventsQuery {
  @IsOptional() @QueryInteger() @IsInt() @Min(1) @Max(500) limit?: number;
}

export class PredictionLimitQuery {
  @IsOptional() @QueryInteger() @IsInt() @Min(1) @Max(100) limit?: number;
}

export class PredictionListQuery extends PredictionLimitQuery {
  @IsOptional() @QueryInteger() @IsInt() @Min(0) @Max(10000) offset?: number;
  @IsOptional() @IsIn(['volume', 'ending', 'newest', 'liquidity']) sort?: string;
  @IsOptional() @IsString() @Length(1, 256) keyword?: string;
}

export class PredictionHistoryQuery {
  @IsOptional() @IsIn(['1d', '1w', '1m', 'max']) interval?: string;
}

export class PredictionBookQuery {
  @IsOptional() @QueryInteger() @IsInt() @Min(1) @Max(100) depth?: number;
}

export class PredictionSlugQuery {
  @IsOptional() @IsString() @Matches(/^\S{1,256}$/) slug?: string;
}
