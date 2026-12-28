import {
  IsBoolean, IsIn, IsInt, IsOptional, IsString, Length, Matches, Max, Min, ValidateBy, ValidateIf,
} from 'class-validator';
import type { PredictionOrderInput, SimulationOrderInput, SpotTradeInput } from '../modules/simulation/simulation.types';

// Missing fields can use a default. Null is only meaningful for cleared stops,
// a market price or a full-position close.
const IfPresent = () => ValidateIf((_, value) => value !== undefined);
const PositiveDecimal = () => ValidateBy({
  name: 'positiveDecimal',
  validator: {
    validate(value: unknown) {
      if (typeof value === 'number') return Number.isFinite(value) && value > 0;
      return typeof value === 'string' && value.length <= 64
        && /^(?:\d+(?:\.\d+)?|\.\d+)$/.test(value) && Number(value) > 0;
    },
    defaultMessage: () => '$property 必须是正数',
  },
});

class ModeDto {
  @IfPresent() @IsIn(['simulation', 'live']) mode?: string;
}

export class AccountModeDto {
  @IsIn(['simulation', 'live', 'live_readonly', 'live_trading']) mode: string;
  @IfPresent() @IsString() @Length(1, 256) reason?: string;
}

export class ConfirmationDto {
  @IsBoolean() confirm: boolean;
}

export class ExchangeAccountDto {
  @IfPresent() @IsIn(['okx']) exchange?: string;
  @IfPresent() @IsString() @Length(1, 80) label?: string;
  @IsString() @Length(1, 512) apiKey: string;
  @IsString() @Length(1, 512) apiSecret: string;
  @IsString() @Length(1, 512) passphrase: string;
  @IfPresent() @IsBoolean() isTestnet?: boolean;
}

export class RiskDto {
  @IsOptional() @PositiveDecimal() takeProfitPrice?: string | number | null;
  @IsOptional() @PositiveDecimal() stopLossPrice?: string | number | null;
}

export class FuturesOrderDto extends RiskDto implements SimulationOrderInput {
  @IfPresent() @IsIn(['simulation', 'live']) mode?: string;
  @IsString() @Matches(/^\S{1,128}$/) symbol: string;
  @IsIn(['long', 'short']) side: 'long' | 'short';
  @IsIn(['open', 'close']) action: 'open' | 'close';
  @IsIn(['market', 'limit']) orderType: 'market' | 'limit';
  @PositiveDecimal() qty: string | number;
  @IfPresent() @IsInt() @Min(1) @Max(2000) leverage?: number;
  @IfPresent() @IsIn(['cross', 'isolated']) marginMode?: 'cross' | 'isolated';
  @IfPresent() @IsBoolean() highLeverage?: boolean;
  @ValidateIf((order, value) => order.orderType === 'limit' || value != null)
  @PositiveDecimal() price?: string | number | null;
  @IfPresent() @IsBoolean() reduceOnly?: boolean;
  @IfPresent() @IsString() @Length(1, 64) clientOrderId?: string;
}

export class SpotOrderDto extends ModeDto implements SpotTradeInput {
  @IsString() @Matches(/^\S{1,128}$/) symbol: string;
  @IsIn(['buy', 'sell']) side: 'buy' | 'sell';
  @PositiveDecimal() qty: string | number;
}

export class PredictionOrderDto extends ModeDto implements PredictionOrderInput {
  @IsString() @Matches(/^\S{1,256}$/) slug: string;
  @IsIn(['yes', 'no']) outcome: 'yes' | 'no';
  @IsIn(['buy', 'sell']) action: 'buy' | 'sell';
  @PositiveDecimal() qty: string | number;
}

export class CancelOrderDto extends ModeDto {
  @IfPresent() @IsString() @Matches(/^\S{1,128}$/) symbol?: string;
}

export class MarginDto extends ModeDto {
  @PositiveDecimal() amount: string | number;
}

export class ClosePredictionDto {
  @IsOptional() @PositiveDecimal() qty?: string | number;
}

export class ClosePositionDto extends CancelOrderDto {
  @IsOptional() @PositiveDecimal() qty?: string | number;
  @IfPresent() @IsIn(['long', 'short']) side?: 'long' | 'short';
  @IfPresent() @IsInt() @Min(1) @Max(2000) leverage?: number;
  @IfPresent() @IsString() @Length(1, 64) clientOrderId?: string;
}
