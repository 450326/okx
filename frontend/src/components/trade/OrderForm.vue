<template>
  <section class="card order-panel">
    <div class="order-head">
      <h2 class="section-title">{{ $t('order.title') }}</h2>
    </div>

    <div class="trade-action-toggle">
      <button :class="['toggle-chip', { active: form.action === 'open' }]" @click="form.action = 'open'">{{ $t('order.open') }}</button>
      <button :class="['toggle-chip', { active: form.action === 'close' }]" @click="form.action = 'close'">{{ $t('order.close') }}</button>
      <button class="toggle-chip static-chip" disabled>{{ $t('order.isolated') }}</button>
      <button
        v-if="modeStore.mode === 'simulation'"
        :class="['danger-leverage-btn', { active: dangerMode }]"
        type="button"
        :title="$t('order.dangerLeverageHint')"
        @click="toggleDangerLeverage"
      >
        {{ $t('order.dangerLeverage') }}
      </button>
    </div>

    <div class="trade-action-toggle side-toggle">
      <span class="side-label">{{ $t('summary.direction') }}</span>
      <button :class="['toggle-chip', { active: form.side === 'long' }]" @click="form.side = 'long'">{{ $t('positions.long') }}</button>
      <button :class="['toggle-chip', { active: form.side === 'short' }]" @click="form.side = 'short'">{{ $t('positions.short') }}</button>
    </div>

    <div class="compact-form">
      <div class="field-row">
        <div class="field">
          <select v-model="form.orderType">
            <option value="market">{{ $t('order.market') }}</option>
            <option value="limit">{{ $t('order.limit') }}</option>
          </select>
        </div>
        <div class="field">
          <select v-model.number="form.leverage">
            <option v-for="option in leverageOptions" :key="option" :value="option">{{ option }}x</option>
          </select>
        </div>
        <div class="field">
          <select v-model="form.marginMode" :disabled="form.action === 'close'">
            <option value="isolated">{{ $t('order.marginModeIsolated') }}</option>
            <option value="cross">{{ $t('order.marginModeCross') }}</option>
          </select>
        </div>
      </div>

      <div v-if="dangerMode" class="danger-leverage-hint">
        {{ $t('order.dangerLeverageHint') }}
      </div>

      <div v-if="form.orderType === 'limit'" class="field">
        <input v-model="form.price" :placeholder="$t('order.price')" @blur="normalizePrice" />
        <div v-if="priceError" class="input-error">{{ priceError }}</div>
      </div>

      <div class="field">
        <div class="qty-input-row">
          <input v-model="form.qty" placeholder="数量" @blur="normalizeQty" />
          <div class="qty-presets">
            <button class="preset-btn max-preset" type="button" @click="applyMaxQty">{{ $t('order.maxQty') }}</button>
            <button v-for="preset in qtyPresets" :key="preset" class="preset-btn" type="button" @click="applyQtyPreset(preset)">{{ preset }}%</button>
          </div>
        </div>
        <div v-if="qtyError" class="input-error">{{ qtyError }}</div>
      </div>

      <div v-if="instrumentMeta?.assetClass === 'stock'" class="stock-token-hint">
        {{ $t('order.stockTokenHint') }}
      </div>
      <div v-if="leverageError" class="input-error">{{ leverageError }}</div>

      <div v-if="modeStore.mode === 'simulation'" class="field-row">
        <div class="field">
          <input v-model="form.takeProfitPrice" :placeholder="$t('order.takeProfit')" />
        </div>
        <div class="field">
          <input v-model="form.stopLossPrice" :placeholder="$t('order.stopLoss')" />
        </div>
      </div>
    </div>

    <div class="panel-actions preview-actions">
      <button class="ghost-btn" :disabled="orderStore.submitting" @click="handlePreview()">{{ $t('order.preview') }}</button>
      <span class="status-text">
        {{ $t('order.maxQty') }}：{{ orderStore.preview?.maxQty ?? '--' }}
        <template v-if="orderStore.preview?.availableBalance">
          · {{ $t('order.available') }}：{{ orderStore.preview.availableBalance }}
        </template>
      </span>
      <button v-if="showPreview" class="ghost-btn" @click="showPreview = false">收起</button>
    </div>

    <div v-if="showPreview" class="preview-head">
      {{ form.side === 'long' ? $t('positions.long') : $t('positions.short') }}
      · {{ form.action === 'open' ? $t('order.open') : $t('order.close') }}
      · {{ form.orderType === 'limit' ? $t('order.limit') : $t('order.market') }}
    </div>

    <div v-if="showPreview" class="preview-grid">
      <div class="preview-item">
        <span class="preview-label">{{ $t('order.estimatedMargin') }}</span>
        <span class="preview-value">{{ orderStore.preview?.estimatedMargin || '--' }}</span>
      </div>
      <div class="preview-item">
        <span class="preview-label">{{ $t('order.estimatedFee') }}</span>
        <span class="preview-value">{{ orderStore.preview?.estimatedFee || '--' }}</span>
      </div>
      <div class="preview-item">
        <span class="preview-label">{{ $t('order.estimatedNotional') }}</span>
        <span class="preview-value">{{ orderStore.preview?.estimatedNotional || '--' }}</span>
      </div>
      <div class="preview-item">
        <span class="preview-label">{{ $t('order.estimatedLiqPrice') }}</span>
        <span class="preview-value">{{ orderStore.preview?.estimatedLiquidationPrice || '--' }}</span>
      </div>
    </div>

    <div class="panel-actions submit-actions">
      <button class="primary-btn" :disabled="orderStore.submitting" @click="handleSubmit('long')">{{ longActionText }}</button>
      <button class="danger-btn" :disabled="orderStore.submitting" @click="handleSubmit('short')">{{ shortActionText }}</button>
    </div>

    <div v-if="localMessage || orderStore.error" class="status-text order-msg">{{ localMessage || orderStore.error }}</div>

    <button class="account-mode-entry" type="button" @click="accountModeOpen = true">
      <span class="account-mode-entry-icon">◈</span>
      <span class="account-mode-entry-copy">
        <span class="account-mode-entry-label">{{ $t('accountMode.title') }}</span>
        <span class="account-mode-entry-value">{{ accountModeLabel }}</span>
      </span>
      <span class="account-mode-entry-arrow">›</span>
    </button>

    <AccountModeModal
      :open="accountModeOpen"
      :current-mode="accountModeLabel"
      @close="accountModeOpen = false"
    />

    <OrderConfirmModal
      :open="confirmOpen"
      :payload="pendingPayload"
      :preview="pendingPreview"
      :risk-level="pendingRiskLevel"
      :distance="pendingDistance"
      :live="isLiveTrading"
      :warnings="pendingWarnings"
      :loading="orderStore.submitting"
      @confirm="confirmOrder"
      @cancel="cancelConfirm"
    />
  </section>
</template>

<script setup lang="ts">
// 导入 Vue 响应式工具
import { computed, onMounted, reactive, ref, watch } from 'vue';
import { $t } from '../../utils/i18n';
// 导入交易模式和订单状态管理
import { useModeStore } from '../../stores/mode';
import { useOrderStore } from '../../stores/orders';
import { useMarketStore } from '../../stores/market';
// 导入订单相关类型定义
import type { OrderPayload, OrderPreviewPayload, OrderPreviewResult } from '../../api/types';
import { newClientOrderId } from '../../utils/client-order-id';
import { formatOrderId, formatOrderStatus } from '../../utils/format';
import OrderConfirmModal from './OrderConfirmModal.vue';
import AccountModeModal from './AccountModeModal.vue';
import {
  liquidationDistance,
  riskLevelFromDistance,
  type RiskLevel,
} from '../../utils/risk';

// 定义 props：当前交易对、K 线价格（用于填充限价单价格）
const props = defineProps<{
  symbol: string;
  klinePrice?: number | null;
}>();

// 定义事件：订单提交成功
const emit = defineEmits<{
  submitted: [];
}>();

// 获取交易模式 store 实例
const modeStore = useModeStore();
// 获取订单 store 实例
const orderStore = useOrderStore();
const marketStore = useMarketStore();
// 快捷数量百分比预设值
const qtyPresets = [25, 50, 75, 100];
const dangerMode = ref(false);
const accountModeOpen = ref(false);
// 模拟盘和实盘共用同一套合约账户模式说明，不展示具体交易模式。
const accountModeLabel = computed(() => $t('accountMode.futuresTitle'));
const normalLeverageOptions = [1, 5, 10, 20, 50];
const highLeverageOptions = [100, 500, 1000, 2000];
const leverageOptions = computed(() =>
  dangerMode.value
    ? [...normalLeverageOptions, ...highLeverageOptions]
    : normalLeverageOptions,
);

// 下单表单响应式数据
const form = reactive({
  action: 'open' as 'open' | 'close',
  side: 'long' as 'long' | 'short',
  orderType: 'market' as 'market' | 'limit',
  leverage: 10,
  marginMode: 'isolated' as 'cross' | 'isolated',
  price: '',
  qty: '0.02',
  takeProfitPrice: '',
  stopLossPrice: '',
});

// 本地消息文本
const localMessage = ref('');
// 实盘幂等键：同一笔失败/未知订单重试时复用，避免重复下单
const pendingClientOrderId = ref('');
const pendingSignature = ref('');
// 试算结果展开状态
const showPreview = ref(false);

function toggleDangerLeverage(): void {
  dangerMode.value = !dangerMode.value;
  if (dangerMode.value) {
    form.leverage = 100;
  } else if (!normalLeverageOptions.includes(form.leverage)) {
    form.leverage = 10;
  }
}

watch(
  () => modeStore.mode,
  (mode) => {
    if (mode !== 'simulation') {
      dangerMode.value = false;
      if (!normalLeverageOptions.includes(form.leverage)) form.leverage = 10;
    }
  },
);
// 下单确认弹窗状态
const confirmOpen = ref(false);
const pendingPayload = ref<OrderPayload | null>(null);
const pendingPreview = ref<OrderPreviewResult | null>(null);
const pendingRiskLevel = ref<RiskLevel>('unknown');
const pendingDistance = ref<number | null>(null);
const pendingWarnings = ref<Array<{ level: RiskLevel; text: string }>>([]);
// 做多按钮文本：开仓/平多
const longActionText = computed(() => form.action === 'open' ? $t('order.openLong') : $t('order.closeLong'));
// 做空按钮文本：开空/平空
const shortActionText = computed(() => form.action === 'open' ? $t('order.openShort') : $t('order.closeShort'));
const isLiveTrading = computed(() => modeStore.state === 'live_trading');
const instrumentMeta = computed(() =>
  [...marketStore.symbols, ...marketStore.stockSymbols].find((item) => item.symbol === props.symbol),
);
const qtyPrecision = computed(() => Math.max(0, Number(instrumentMeta.value?.qtyPrecision) || 0));
const pricePrecision = computed(() => Math.max(0, Number(instrumentMeta.value?.pricePrecision) || 0));
const minQty = computed(() => Math.max(0, Number(instrumentMeta.value?.minQty) || 0));

function decimalPlaces(value: string | number): number {
  const text = String(value ?? '').trim().toLowerCase();
  if (!text) return 0;
  if (text.includes('e')) {
    const [mantissa, exponent] = text.split('e');
    return Math.max(0, (mantissa.split('.')[1] || '').length - Number(exponent));
  }
  return (text.split('.')[1] || '').length;
}

const qtyError = computed(() => {
  if (!form.qty || Number(form.qty) <= 0 || !instrumentMeta.value) return '';
  if (decimalPlaces(form.qty) > qtyPrecision.value) {
    return $t('order.qtyPrecision').replace('{precision}', String(qtyPrecision.value));
  }
  if (minQty.value > 0 && Number(form.qty) < minQty.value) {
    return $t('order.qtyTooSmall').replace('{min}', String(minQty.value));
  }
  return notionalError.value;
});

const referencePrice = computed(() => {
  if (form.orderType === 'limit') return Number(form.price);
  return Number(props.klinePrice || marketStore.tickerMap[props.symbol]?.lastPrice || 0);
});

const notionalError = computed(() => {
  const meta = instrumentMeta.value;
  const qty = Number(form.qty);
  const price = referencePrice.value;
  if (!meta || !Number.isFinite(qty) || qty <= 0 || !Number.isFinite(price) || price <= 0) return '';
  const minNotional = Math.max(Number(meta.minNotional) || 0, minQty.value * price);
  if (minNotional > 0 && qty * price < minNotional) {
    return $t('order.minNotionalError')
      .replace('{notional}', (qty * price).toFixed(2))
      .replace('{min}', minNotional.toFixed(2));
  }
  return '';
});

const priceError = computed(() => {
  if (form.orderType !== 'limit' || !form.price || !instrumentMeta.value) return '';
  if (decimalPlaces(form.price) > pricePrecision.value) {
    return $t('order.pricePrecision').replace('{precision}', String(pricePrecision.value));
  }
  return '';
});

const leverageError = computed(() => {
  const maxLeverage = dangerMode.value
    ? 2000
    : Number(instrumentMeta.value?.maxLeverage || 0);
  if (maxLeverage > 0 && form.leverage > maxLeverage) {
    return $t('order.leverageLimit').replace('{max}', String(maxLeverage));
  }
  return '';
});

function trimDecimal(value: string, precision: number): string {
  const number = Number(value);
  if (!Number.isFinite(number)) return value;
  const fixed = number.toFixed(precision);
  return fixed.includes('.') ? fixed.replace(/\.?0+$/, '') : fixed;
}

function normalizeQty() {
  if (form.qty) form.qty = trimDecimal(floorDecimal(form.qty, qtyPrecision.value), qtyPrecision.value);
}

function floorDecimal(value: string, precision: number): string {
  const number = Number(value);
  if (!Number.isFinite(number)) return value;
  const factor = 10 ** precision;
  return (Math.floor(number * factor) / factor).toFixed(precision);
}

function normalizePrice() {
  if (form.price) form.price = trimDecimal(form.price, pricePrecision.value);
}

async function applyMaxQty() {
  if (!orderStore.preview?.maxQty) await refreshPreview();
  const max = Number(orderStore.preview?.maxQty);
  if (!Number.isFinite(max) || max <= 0) return;
  form.qty = trimDecimal(floorDecimal(String(max), qtyPrecision.value), qtyPrecision.value);
}

// 自动化试算的防抖计时器
let previewTimer: ReturnType<typeof setTimeout> | null = null;

// 校验当前表单是否具备试算条件
function canPreview(): boolean {
  if (!form.qty || Number(form.qty) <= 0) return false;
  if (qtyError.value || priceError.value || leverageError.value) return false;
  if (form.orderType === 'limit' && (!form.price || Number(form.price) <= 0)) return false;
  return true;
}

// 构建试算/下单请求参数
function buildPreviewPayload(side: 'long' | 'short'): OrderPreviewPayload {
  return {
    mode: modeStore.mode,
    symbol: props.symbol,
    side,
    action: form.action,
    orderType: form.orderType,
    leverage: form.leverage,
    marginMode: form.marginMode,
    highLeverage:
      dangerMode.value &&
      form.leverage > Number(instrumentMeta.value?.maxLeverage || 0),
    qty: form.qty,
    price: form.orderType === 'limit' ? form.price : null,
    reduceOnly: form.action === 'close',
    takeProfitPrice: form.action === 'open' ? form.takeProfitPrice : undefined,
    stopLossPrice: form.action === 'open' ? form.stopLossPrice : undefined,
  };
}

// 拉取一次真实施算结果（不自动展开面板）
async function refreshPreview(side: 'long' | 'short' = form.side) {
  if (!canPreview()) return;
  await orderStore.previewOrder(buildPreviewPayload(side));
}

// 表单变化后延迟试算，避免每个按键都打后端
function schedulePreview() {
  if (previewTimer) clearTimeout(previewTimer);
  previewTimer = setTimeout(() => {
    void refreshPreview();
  }, 350);
}

// 监听交易对变化，清空旧试算并重新试算
watch(
  () => props.symbol,
  () => {
    localMessage.value = '';
    showPreview.value = false;
    orderStore.clearPreview();
    if (form.action === 'open') schedulePreview();
  },
);

// 开/平仓切换时清空旧试算，避免把开仓数字当成可平数量
watch(
  () => form.action,
  () => {
    localMessage.value = '';
    showPreview.value = false;
    orderStore.clearPreview();
    if (form.action === 'open') schedulePreview();
  },
);

// 监听 K 线点击价格，自动填入限价单价格
watch(
  () => props.klinePrice,
  (price) => {
    if (typeof price === 'number' && price > 0) {
      form.price = price.toFixed(2);
      form.orderType = 'limit';
      localMessage.value = `已从K线获取价格 ${form.price}，使用限价单`;
    }
  },
);

// 表单关键字段变化后自动刷新试算；平仓在用户打开试算前不主动请求，避免“无持仓”报错刷屏
watch(
  () => [form.side, form.orderType, form.leverage, form.marginMode, form.price, form.qty] as const,
  () => {
    localMessage.value = '';
    if (form.action === 'close' && !showPreview.value) return;
    schedulePreview();
  },
);

// 按百分比预设快速设置数量
function applyQtyPreset(preset: number) {
  const maxQty = Number(orderStore.preview?.maxQty || 0);
  if (maxQty <= 0) {
    localMessage.value = '请先试算，当前可开/可平数量为 0';
    return;
  }
  const next = (maxQty * preset) / 100;
  form.qty = trimDecimal(
    floorDecimal(String(next), qtyPrecision.value),
    qtyPrecision.value,
  );
}

// 执行试算并展开面板
async function handlePreview(side: 'long' | 'short' = form.side) {
  form.side = side;
  localMessage.value = '';
  showPreview.value = true;
  await refreshPreview(side);
}

// 构建最终下单参数（实盘生成/复用幂等键）
function buildOrderPayload(side: 'long' | 'short'): OrderPayload {
  const previewPayload = buildPreviewPayload(side);
  const signature = JSON.stringify({
    symbol: previewPayload.symbol,
    side: previewPayload.side,
    action: previewPayload.action,
    orderType: previewPayload.orderType,
    leverage: previewPayload.leverage,
    marginMode: previewPayload.marginMode,
    highLeverage: previewPayload.highLeverage,
    qty: previewPayload.qty,
    price: previewPayload.price,
    takeProfitPrice: previewPayload.takeProfitPrice,
    stopLossPrice: previewPayload.stopLossPrice,
  });
  if (modeStore.mode === 'live' && (!pendingClientOrderId.value || pendingSignature.value !== signature)) {
    pendingClientOrderId.value = newClientOrderId();
    pendingSignature.value = signature;
  }
  return {
    ...previewPayload,
    marginMode: form.marginMode,
    clientOrderId: modeStore.mode === 'live' ? pendingClientOrderId.value : undefined,
  };
}

function buildWarnings(
  preview: OrderPreviewResult,
  side: 'long' | 'short',
  payload: OrderPayload,
): Array<{ level: RiskLevel; text: string }> {
  const warnings: Array<{ level: RiskLevel; text: string }> = [];
  warnings.push({ level: 'warning', text: $t('orderConfirm.warnGeneral') });
  const notional = Number(preview.estimatedNotional);
  const available = Number(preview.availableBalance);
  const distance = liquidationDistance(
    preview.estimatedLiquidationPrice,
    preview.markPrice || preview.price,
    side,
  );

  if (isLiveTrading.value) {
    warnings.push({ level: 'danger', text: $t('orderConfirm.warnLive') });
  }
  if (payload.orderType === 'market') {
    warnings.push({ level: 'warning', text: $t('orderConfirm.warnMarket') });
  }
  if (
    Number.isFinite(notional) &&
    notional > 0 &&
    (!Number.isFinite(available) || available <= 0 || notional > available * 0.2)
  ) {
    warnings.push({ level: 'warning', text: $t('orderConfirm.warnNotional') });
  }
  if (payload.leverage >= 20) {
    warnings.push({ level: 'danger', text: $t('orderConfirm.warnLeverage') });
  }
  if (payload.highLeverage) {
    warnings.push({ level: 'danger', text: $t('orderConfirm.warnDangerLeverage') });
  }
  if (distance != null && distance < 5) {
    warnings.push({
      level: 'danger',
      text: $t('orderConfirm.warnLiquidation').replace('{distance}', distance.toFixed(2)),
    });
  }
  if (payload.action === 'close') {
    warnings.push({ level: 'warning', text: $t('orderConfirm.warnClose') });
  }
  return warnings;
}

async function submitOrderPayload(payload: OrderPayload): Promise<void> {
  const result = await orderStore.submitOrder(payload);
  if (!result && payload.mode === 'live') {
    // 关闭遮罩让错误可见。只有明确拒单才释放原编号。
    if (orderStore.rejected) {
      pendingClientOrderId.value = '';
      pendingSignature.value = '';
    }
    localMessage.value = [orderStore.error, payload.clientOrderId].filter(Boolean).join(' · ');
    cancelConfirm();
    return;
  }
  if (result) {
    pendingClientOrderId.value = '';
    pendingSignature.value = '';
    confirmOpen.value = false;
    pendingPayload.value = null;
    pendingPreview.value = null;
    localMessage.value = payload.mode === 'live'
      ? `${formatOrderStatus(result.status)} · ${result.orderId}`
      : `${$t('order.orderSuccess')} ${formatOrderId(result.orderId)}`;
    emit('submitted');
    if (form.action === 'open') {
      // 成交后可用余额、最大可开数量都会变化，刷新一次试算。
      void refreshPreview(payload.side);
    } else {
      // 全部平仓后已经无仓位，继续试算只会报“没有可平仓位”。
      orderStore.clearPreview();
      showPreview.value = false;
    }
  }
}

// 执行下单：先强制试算，再按风险矩阵决定是否二次确认。
async function handleSubmit(side: 'long' | 'short') {
  localMessage.value = '';
  form.side = side;
  if (!canPreview()) {
    localMessage.value = qtyError.value || priceError.value || leverageError.value || $t('order.qtyRequired');
    return;
  }

  showPreview.value = true;
  const preview = await orderStore.previewOrder(buildPreviewPayload(side));
  if (!preview) return;

  const payload = buildOrderPayload(side);
  const warnings = buildWarnings(preview, side, payload);
  if (warnings.length > 0) {
    const distance = liquidationDistance(
      preview.estimatedLiquidationPrice,
      preview.markPrice || preview.price,
      side,
    );
    pendingPayload.value = payload;
    pendingPreview.value = preview;
    pendingDistance.value = distance;
    pendingRiskLevel.value = riskLevelFromDistance(distance);
    pendingWarnings.value = warnings;
    confirmOpen.value = true;
    return;
  }

  await submitOrderPayload(payload);
}

async function confirmOrder() {
  if (!pendingPayload.value || orderStore.submitting) return;
  await submitOrderPayload(pendingPayload.value);
}

function cancelConfirm() {
  confirmOpen.value = false;
  pendingPayload.value = null;
  pendingPreview.value = null;
  pendingWarnings.value = [];
  pendingDistance.value = null;
  pendingRiskLevel.value = 'unknown';
}

onMounted(() => {
  if (form.action === 'open') void refreshPreview();
});
</script>

<style scoped>
.order-panel {
  padding: 12px;
}

.order-head,
.trade-action-toggle,
.panel-actions {
  display: flex;
  gap: 8px;
}

.order-head {
  align-items: center;
  justify-content: space-between;
  margin-bottom: 10px;
}

.order-head .section-title {
  margin: 0;
}

.trade-action-toggle {
  margin-bottom: 10px;
  flex-wrap: wrap;
}

.toggle-chip {
  padding: 6px 12px;
  border: 1px solid var(--border-color);
  border-radius: 999px;
  background: var(--bg-soft);
  color: var(--text-secondary);
  font-size: 12px;
  font-weight: 700;
  cursor: pointer;
}

.toggle-chip.active {
  border-color: rgba(187, 255, 39, 0.36);
  background: rgba(187, 255, 39, 0.12);
  color: #bbff27;
}

.static-chip {
  cursor: default;
  opacity: 0.7;
}

.danger-leverage-btn {
  margin-left: auto;
  padding: 5px 10px;
  border: 1px solid rgba(255, 70, 70, 0.55);
  border-radius: 7px;
  background: rgba(255, 70, 70, 0.08);
  color: #ff6b6b;
  font-size: 11px;
  font-weight: 800;
  letter-spacing: 0.08em;
  cursor: pointer;
}

.danger-leverage-btn:hover,
.danger-leverage-btn.active {
  background: rgba(255, 70, 70, 0.18);
  color: #ff4d4f;
  box-shadow: 0 0 0 1px rgba(255, 70, 70, 0.2);
}

.danger-leverage-hint {
  margin: 4px 0 8px;
  padding: 7px 9px;
  border: 1px solid rgba(255, 70, 70, 0.28);
  border-radius: 7px;
  background: rgba(255, 70, 70, 0.08);
  color: #ff8a8a;
  font-size: 11px;
  line-height: 1.5;
}

.account-mode-entry {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  margin-top: 12px;
  padding: 11px 12px;
  border: 1px solid var(--border-color);
  border-radius: 10px;
  background: var(--bg-soft);
  color: var(--text-primary);
  text-align: left;
  cursor: pointer;
}

.account-mode-entry:hover {
  border-color: rgba(187, 255, 39, 0.35);
}

.account-mode-entry-icon {
  color: #bbff27;
  font-size: 18px;
}

.account-mode-entry-copy {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 2px;
}

.account-mode-entry-label {
  color: var(--text-secondary);
  font-size: 11px;
}

.account-mode-entry-value {
  font-size: 13px;
  font-weight: 700;
}

.account-mode-entry-arrow {
  color: var(--text-secondary);
  font-size: 20px;
}

.max-preset {
  color: var(--color-warning);
  border-color: rgba(245, 166, 35, 0.35);
}

.input-error {
  margin-top: 4px;
  color: #ff6b6b;
  font-size: 11px;
}

.stock-token-hint {
  margin: 6px 0;
  padding: 7px 9px;
  border-radius: 7px;
  background: rgba(64, 158, 255, 0.08);
  color: #7db8ff;
  font-size: 11px;
  line-height: 1.45;
}

.side-toggle {
  align-items: center;
  margin-bottom: 10px;
}

.side-label {
  color: var(--text-secondary);
  font-size: 12px;
  font-weight: 700;
}

.preview-head {
  margin-bottom: 8px;
  color: var(--text-secondary);
  font-size: 12px;
  font-weight: 700;
}

.compact-form {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-bottom: 10px;
}

.field-row {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 8px;
}

.field select,
.field input {
  width: 100%;
  padding: 8px 10px;
  border: 1px solid var(--border-color);
  border-radius: 8px;
  background: var(--bg-soft);
  color: var(--text-primary);
  font-size: 13px;
  box-sizing: border-box;
}

.field select {
  cursor: pointer;
}

.qty-input-row {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  align-items: center;
}

.qty-input-row input {
  flex: 1 1 110px;
}

.qty-presets {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}

.preset-btn {
  padding: 6px 8px;
  border: 1px solid var(--border-color);
  border-radius: 6px;
  background: var(--bg-soft);
  color: var(--text-secondary);
  font-size: 11px;
  font-weight: 700;
  cursor: pointer;
}

.preview-actions {
  margin-bottom: 8px;
  align-items: center;
  justify-content: space-between;
}

.preview-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 6px;
  margin-bottom: 10px;
}

.preview-item {
  overflow-wrap: anywhere;
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 8px;
  border-radius: 8px;
  background: var(--bg-soft);
}

.preview-label {
  color: var(--text-secondary);
  font-size: 11px;
}

.preview-value {
  font-size: 13px;
  font-weight: 700;
}

.submit-actions {
  gap: 8px;
}

.primary-btn,
.danger-btn {
  flex: 1;
  padding: 10px;
  border: none;
  border-radius: 8px;
  font-size: 14px;
  font-weight: 700;
  cursor: pointer;
  transition: opacity 0.15s;
}

.primary-btn {
  background: #00c087;
  color: #fff;
}

.danger-btn {
  background: #f6465d;
  color: #fff;
}

.primary-btn:disabled,
.danger-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.order-msg {
  margin-top: 8px;
  font-size: 12px;
}
</style>
