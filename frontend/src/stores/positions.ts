// 导入 Vue 响应式 API
import { ref } from 'vue';
// 导入 Pinia 状态管理
import { defineStore } from 'pinia';
// 导入持仓 API
import { newClientOrderId } from '../utils/client-order-id';
import { $t } from '../utils/i18n';
import { ApiError } from '../api/http';
import { orderApi, positionApi } from '../api/services';
// 导入持仓条目及交易模式类型
import type { PositionItem, TradeMode } from '../api/types';

// 持仓状态 store
export const usePositionStore = defineStore('positions', () => {
  // 持仓列表
  const positions = ref<PositionItem[]>([]);
  // 加载状态
  const loading = ref(false);
  // 错误信息
  const error = ref('');
  // 快速切换品种/交易所时丢弃过期响应，避免旧持仓覆盖新数据
  let requestSeq = 0;

  // 获取指定模式的持仓数据，可按交易对筛选
  async function fetchPositions(mode: TradeMode, symbol?: string) {
    const seq = ++requestSeq;
    loading.value = true;
    error.value = '';

    try {
      const data = await positionApi.getPositions(mode, symbol);
      if (seq !== requestSeq) return positions.value;
      positions.value = data.list;
      return positions.value;
    } catch (err) {
      if (seq !== requestSeq) return positions.value;
      error.value = (err as Error).message || '获取持仓失败';
      positions.value = [];
      return [];
    } finally {
      if (seq === requestSeq) loading.value = false;
    }
  }

  // 快捷平仓重试时复用订单号，防止响应丢失后再次创建市价单。
  const closeKeys = new Map<string, string>();
  async function closePosition(item: PositionItem, mode: TradeMode) {
    if ((item.source === 'okx') !== (mode === 'live')) {
      throw new Error($t('positions.refreshBeforeTrade'));
    }
    if (mode === 'simulation') return positionApi.closePosition(item.id, { mode, symbol: item.symbol });
    const action = $t(item.side === 'long' ? 'positions.closeLong' : 'positions.closeShort');
    if (!window.confirm([$t('orderConfirm.warnLive'), item.symbol + ' · ' + action + ' · ' + item.qty,
      $t('orderConfirm.warnMarket')].join('\n'))) return null;

    const key = JSON.stringify([item.id, item.side, item.qty, item.leverage]);
    const prior = closeKeys.get(key);
    const clientOrderId = prior ?? newClientOrderId();
    closeKeys.set(key, clientOrderId);
    try {
      // 先核对上次结果。若请求未到服务端，只允许携带原编号重试。
      if (prior) {
        try {
          const previous = await orderApi.syncLiveOrder(prior);
          if (['filled', 'cancelled', 'rejected'].includes(previous.status)) closeKeys.delete(key);
          return previous;
        } catch (err) {
          if (!(err instanceof ApiError) || err.reason !== 'live_order_not_found') throw err;
        }
      }
      const result = await positionApi.closePosition(item.id, {
        mode, symbol: item.symbol, side: item.side, qty: item.qty, leverage: item.leverage, clientOrderId,
      });
      if (['cancelled', 'rejected', 'filled'].includes(result.status)) closeKeys.delete(key);
      return result;
    } catch (err) {
      if (err instanceof ApiError && err.reason === 'live_order_rejected') closeKeys.delete(key);
      throw err;
    }
  }

  // 导出 store 状态与方法
  return {
    positions,
    loading,
    error,
    fetchPositions,
    closePosition,
  };
});
