/** OKX 可同时存在同品种、同方向的全仓和逐仓仓位。 */
export interface OkxPosition {
  instId: string;
  posId?: string;
  posSide: 'long' | 'short' | 'net';
  pos: string;
  mgnMode: 'cross' | 'isolated';
  avgPx?: string;
}

export function positionId(item: OkxPosition): string {
  return [item.instId, item.posSide, item.mgnMode, item.posId].filter(Boolean).join(':');
}

export function positionSide(item: OkxPosition): 'long' | 'short' {
  return item.posSide === 'net' ? (Number(item.pos) < 0 ? 'short' : 'long') : item.posSide;
}
