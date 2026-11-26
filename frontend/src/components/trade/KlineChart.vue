<template>
  <section class="card kline-card">
    <div class="kline-header">
      <div class="kline-header-left">
        <h2 class="section-title">{{ symbol }} {{ $t('kline.title') }}</h2>
        <span class="status-text">{{ loading ? $t('common.loading') : `${klines.length} ${$t('kline.candles')}` }}</span>
      </div>
      <div class="kline-header-actions">
        <button class="indicator-trigger" type="button" @click="openIndicatorModal">
          <span class="indicator-trigger-icon">⌁</span>
          {{ $t('indicator.title') }}
        </button>
        <div class="interval-group">
          <button
            v-for="item in intervals"
            :key="item.value"
            :class="['interval-btn', { active: item.value === modelValue, disabled: item.disabled }]"
            :disabled="item.disabled"
            @click="item.disabled ? undefined : $emit('update:modelValue', item.value)"
          >
            {{ item.label }}
          </button>
        </div>
      </div>
    </div>
    <div ref="chartContainer" class="chart-container"></div>
    <div v-if="!klines.length && !loading" class="empty-state">{{ $t('kline.noData') }}</div>

    <div v-if="indicatorModalOpen" class="indicator-backdrop" @click.self="closeIndicatorModal">
      <div class="indicator-modal">
        <div class="indicator-modal-head">
          <h3>{{ $t('indicator.settings') }}</h3>
          <button class="indicator-close" type="button" @click="closeIndicatorModal">×</button>
        </div>

        <div class="indicator-tabs">
          <button
            :class="['indicator-tab', { active: indicatorTab === 'main' }]"
            type="button"
            @click="indicatorTab = 'main'"
          >
            {{ $t('indicator.main') }}
          </button>
          <button
            :class="['indicator-tab', { active: indicatorTab === 'sub' }]"
            type="button"
            @click="indicatorTab = 'sub'"
          >
            {{ $t('indicator.sub') }}
          </button>
        </div>

        <div class="indicator-body">
          <div v-show="indicatorTab === 'main'" class="indicator-list">
            <div class="indicator-row">
              <label class="indicator-name">
                <input v-model="draft.ma.enabled" type="checkbox" />
                <span>MA</span>
              </label>
              <div class="indicator-fields">
                <label>{{ $t('indicator.fast') }} <input v-model.number="draft.ma.fast" type="number" min="1" max="200" /></label>
                <label>{{ $t('indicator.slow') }} <input v-model.number="draft.ma.slow" type="number" min="1" max="300" /></label>
                <input v-model="draft.ma.fastColor" type="color" />
                <input v-model="draft.ma.slowColor" type="color" />
              </div>
            </div>

            <div class="indicator-row">
              <label class="indicator-name">
                <input v-model="draft.ema.enabled" type="checkbox" />
                <span>EMA</span>
              </label>
              <div class="indicator-fields">
                <label>{{ $t('indicator.fast') }} <input v-model.number="draft.ema.fast" type="number" min="1" max="200" /></label>
                <label>{{ $t('indicator.slow') }} <input v-model.number="draft.ema.slow" type="number" min="1" max="300" /></label>
                <input v-model="draft.ema.fastColor" type="color" />
                <input v-model="draft.ema.slowColor" type="color" />
              </div>
            </div>

            <div class="indicator-row">
              <label class="indicator-name">
                <input v-model="draft.boll.enabled" type="checkbox" />
                <span>BOLL</span>
              </label>
              <div class="indicator-fields">
                <label>{{ $t('indicator.period') }} <input v-model.number="draft.boll.period" type="number" min="2" max="200" /></label>
                <label>{{ $t('indicator.multiplier') }} <input v-model.number="draft.boll.multiplier" type="number" min="0.1" max="10" step="0.1" /></label>
                <input v-model="draft.boll.middleColor" type="color" />
                <input v-model="draft.boll.upperColor" type="color" />
                <input v-model="draft.boll.lowerColor" type="color" />
              </div>
            </div>

            <div class="indicator-row">
              <label class="indicator-name">
                <input v-model="draft.vwap.enabled" type="checkbox" />
                <span>VWAP</span>
              </label>
              <div class="indicator-fields">
                <input v-model="draft.vwap.color" type="color" />
              </div>
            </div>

            <div class="indicator-row">
              <label class="indicator-name">
                <input v-model="draft.sar.enabled" type="checkbox" />
                <span>SAR</span>
              </label>
              <div class="indicator-fields">
                <input v-model="draft.sar.color" type="color" />
              </div>
            </div>

            <div class="indicator-row">
              <label class="indicator-name">
                <input v-model="draft.supertrend.enabled" type="checkbox" />
                <span>{{ $t('indicator.supertrend') }}</span>
              </label>
              <div class="indicator-fields">
                <label>{{ $t('indicator.period') }} <input v-model.number="draft.supertrend.period" type="number" min="2" max="100" /></label>
                <label>{{ $t('indicator.multiplier') }} <input v-model.number="draft.supertrend.multiplier" type="number" min="0.5" max="10" step="0.1" /></label>
                <input v-model="draft.supertrend.upColor" type="color" />
                <input v-model="draft.supertrend.downColor" type="color" />
              </div>
            </div>
          </div>

          <div v-show="indicatorTab === 'sub'" class="indicator-list">
            <div class="indicator-row">
              <label class="indicator-name">
                <input v-model="draft.volume.enabled" type="checkbox" />
                <span>VOLUME</span>
              </label>
              <div class="indicator-fields">
                <span class="indicator-hint">{{ $t('indicator.volumeHint') }}</span>
              </div>
            </div>
            <p class="indicator-hint">{{ $t('indicator.subHint') }}</p>
          </div>
        </div>

        <div class="indicator-footer">
          <button class="ghost-btn" type="button" @click="resetIndicatorDraft">{{ $t('indicator.reset') }}</button>
          <button class="ghost-btn" type="button" @click="closeIndicatorModal">{{ $t('indicator.cancel') }}</button>
          <button class="primary-btn" type="button" @click="applyIndicators">{{ $t('indicator.apply') }}</button>
        </div>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, ref, watch, onMounted, onBeforeUnmount, nextTick } from 'vue';
import {
  createChart,
  createSeriesMarkers,
  ColorType,
  CandlestickSeries,
  HistogramSeries,
  LineSeries,
  LineStyle,
  type AutoscaleInfo,
  type IChartApi,
  type IPriceLine,
  type ISeriesApi,
  type ISeriesMarkersPluginApi,
  type CandlestickData,
  type HistogramData,
  type LineData,
  type SeriesMarker,
  type Time,
} from 'lightweight-charts';
import type { KlineItem, KlineTradeMarker, PositionItem } from '../../api/types';
import { $t } from '../../utils/i18n';

const props = defineProps<{
  klines: KlineItem[];
  loading: boolean;
  symbol: string;
  exchange?: string;
  modelValue: string;
  // 当前品种的已成交订单，用于在 K 线上打 B/S 标记
  tradeMarkers?: KlineTradeMarker[];
  // 当前品种持仓，用于绘制开仓/强平盈亏虚线
  position?: PositionItem | null;
}>();

const emit = defineEmits<{
  'update:modelValue': [value: string];
  'clickPrice': [price: number];
}>();

const chartContainer = ref<HTMLElement | null>(null);
let chart: IChartApi | null = null;
let candleSeries: ISeriesApi<'Candlestick'> | null = null;
let volumeSeries: ISeriesApi<'Histogram'> | null = null;
let markersApi: ISeriesMarkersPluginApi<Time> | null = null;
let entryPriceLine: IPriceLine | null = null;
let liquidationPriceLine: IPriceLine | null = null;
// 让开仓/强平价也参与价格轴自动缩放，避免价格走远后虚线跑到可视区外
let positionPriceLevels: number[] = [];
let isInitialLoad = true;
let lastSymbol = '';

interface IndicatorSettings {
  volume: { enabled: boolean };
  ma: { enabled: boolean; fast: number; slow: number; fastColor: string; slowColor: string };
  ema: { enabled: boolean; fast: number; slow: number; fastColor: string; slowColor: string };
  boll: {
    enabled: boolean;
    period: number;
    multiplier: number;
    middleColor: string;
    upperColor: string;
    lowerColor: string;
  };
  vwap: { enabled: boolean; color: string };
  sar: { enabled: boolean; color: string };
  supertrend: {
    enabled: boolean;
    period: number;
    multiplier: number;
    upColor: string;
    downColor: string;
  };
}

const INDICATOR_STORAGE_KEY = 'kline-indicator-settings-v1';

function defaultIndicatorSettings(): IndicatorSettings {
  return {
    volume: { enabled: true },
    ma: { enabled: true, fast: 5, slow: 10, fastColor: '#f0b90b', slowColor: '#e056fd' },
    ema: { enabled: false, fast: 12, slow: 26, fastColor: '#00c087', slowColor: '#ff8a00' },
    boll: {
      enabled: false,
      period: 20,
      multiplier: 2,
      middleColor: '#f0b90b',
      upperColor: '#7db8ff',
      lowerColor: '#7db8ff',
    },
    vwap: { enabled: false, color: '#26a69a' },
    sar: { enabled: false, color: '#ff9800' },
    supertrend: {
      enabled: false,
      period: 10,
      multiplier: 3,
      upColor: '#00c087',
      downColor: '#f6465d',
    },
  };
}

function cloneSettings(value: IndicatorSettings): IndicatorSettings {
  return JSON.parse(JSON.stringify(value)) as IndicatorSettings;
}

function loadIndicatorSettings(): IndicatorSettings {
  const defaults = defaultIndicatorSettings();
  try {
    const raw = localStorage.getItem(INDICATOR_STORAGE_KEY);
    if (!raw) return defaults;
    const saved = JSON.parse(raw) as Partial<IndicatorSettings>;
    return {
      ...defaults,
      ...saved,
      ma: { ...defaults.ma, ...(saved.ma || {}) },
      ema: { ...defaults.ema, ...(saved.ema || {}) },
      boll: { ...defaults.boll, ...(saved.boll || {}) },
      vwap: { ...defaults.vwap, ...(saved.vwap || {}) },
      sar: { ...defaults.sar, ...(saved.sar || {}) },
      supertrend: { ...defaults.supertrend, ...(saved.supertrend || {}) },
      volume: { ...defaults.volume, ...(saved.volume || {}) },
    };
  } catch {
    return defaults;
  }
}

const indicatorSettings = ref<IndicatorSettings>(loadIndicatorSettings());
const indicatorDraft = ref<IndicatorSettings>(cloneSettings(indicatorSettings.value));
const draft = indicatorDraft;
const indicatorModalOpen = ref(false);
const indicatorTab = ref<'main' | 'sub'>('main');
const overlaySeries = new Map<string, ISeriesApi<'Line'>>();

function openIndicatorModal(): void {
  indicatorDraft.value = cloneSettings(indicatorSettings.value);
  indicatorTab.value = 'main';
  indicatorModalOpen.value = true;
}

function closeIndicatorModal(): void {
  indicatorModalOpen.value = false;
}

function resetIndicatorDraft(): void {
  indicatorDraft.value = defaultIndicatorSettings();
}

function applyIndicators(): void {
  indicatorSettings.value = cloneSettings(indicatorDraft.value);
  localStorage.setItem(INDICATOR_STORAGE_KEY, JSON.stringify(indicatorSettings.value));
  indicatorModalOpen.value = false;
  rebuildIndicatorSeries();
}

const intervals = computed(() => [
  { label: $t('chart.interval1s'), value: '1s', disabled: props.exchange === 'binance' || props.exchange === 'coinbase' || props.exchange === 'uniswap' },
  { label: $t('chart.interval30s'), value: '30s', disabled: props.exchange === 'binance' || props.exchange === 'coinbase' || props.exchange === 'uniswap' },
  { label: $t('chart.interval1m'), value: '1m', disabled: false },
  { label: $t('chart.interval5m'), value: '5m', disabled: false },
  { label: $t('chart.interval15m'), value: '15m', disabled: false },
  { label: $t('chart.interval30m'), value: '30m', disabled: false },
  { label: $t('chart.interval1h'), value: '1h', disabled: false },
  { label: $t('chart.interval4h'), value: '4h', disabled: props.exchange === 'uniswap' },
  { label: $t('chart.interval1d'), value: '1d', disabled: false },
]);

const isSecondsInterval = computed(() => props.modelValue === '1s' || props.modelValue === '30s');

// lightweight-charts 要求数据按时间升序且不能重复；请求/实时推送可能乱序，
// 这里统一去重、排序，避免偶尔一条乱序数据导致整张图渲染失败。
function normalizeKlines(items: KlineItem[]): KlineItem[] {
  const byTime = new Map<number, KlineItem>();
  for (const item of items) {
    const openTime = Number(item.openTime);
    if (!Number.isFinite(openTime)) continue;
    byTime.set(openTime, item);
  }
  return Array.from(byTime.values()).sort((a, b) => a.openTime - b.openTime);
}

function buildCandleData(items: KlineItem[]): CandlestickData[] {
  return items.map((k) => ({
    time: Math.floor(k.openTime / 1000) as Time,
    open: Number(k.open),
    high: Number(k.high),
    low: Number(k.low),
    close: Number(k.close),
  }));
}

function buildVolumeData(items: KlineItem[]): HistogramData[] {
  return items.map((k) => ({
    time: Math.floor(k.openTime / 1000) as Time,
    value: Number(k.volume),
    color: Number(k.close) >= Number(k.open) ? 'rgba(0,192,135,0.3)' : 'rgba(246,70,93,0.3)',
  }));
}

function sma(values: number[], period: number): Array<number | null> {
  const size = Math.max(1, Math.floor(period));
  const result: Array<number | null> = [];
  let sum = 0;
  for (let i = 0; i < values.length; i += 1) {
    sum += values[i];
    if (i >= size) sum -= values[i - size];
    result.push(i >= size - 1 ? sum / size : null);
  }
  return result;
}

function ema(values: number[], period: number): Array<number | null> {
  const size = Math.max(1, Math.floor(period));
  const alpha = 2 / (size + 1);
  const result: Array<number | null> = [];
  let previous: number | null = null;
  let seed = 0;
  for (let i = 0; i < values.length; i += 1) {
    if (i < size) {
      seed += values[i];
      result.push(null);
      if (i === size - 1) previous = seed / size;
      continue;
    }
    previous = previous == null ? values[i] : alpha * values[i] + (1 - alpha) * previous;
    result.push(previous);
  }
  return result;
}

function bollinger(values: number[], period: number, multiplier: number) {
  const size = Math.max(2, Math.floor(period));
  const middle = sma(values, size);
  const upper: Array<number | null> = [];
  const lower: Array<number | null> = [];
  for (let i = 0; i < values.length; i += 1) {
    const mid = middle[i];
    if (mid == null) {
      upper.push(null);
      lower.push(null);
      continue;
    }
    let variance = 0;
    for (let j = i - size + 1; j <= i; j += 1) variance += (values[j] - mid) ** 2;
    const deviation = Math.sqrt(variance / size) * multiplier;
    upper.push(mid + deviation);
    lower.push(mid - deviation);
  }
  return { middle, upper, lower };
}

function vwap(values: KlineItem[]): Array<number | null> {
  let cumulativePriceVolume = 0;
  let cumulativeVolume = 0;
  return values.map((k) => {
    const high = Number(k.high);
    const low = Number(k.low);
    const close = Number(k.close);
    const volume = Number(k.volume) || 0;
    cumulativePriceVolume += ((high + low + close) / 3) * volume;
    cumulativeVolume += volume;
    return cumulativeVolume > 0 ? cumulativePriceVolume / cumulativeVolume : null;
  });
}

function parabolicSar(values: KlineItem[]): Array<number | null> {
  if (values.length < 2) return values.map(() => null);
  const result: Array<number | null> = [Number(values[0].low)];
  let rising = true;
  let sar = Number(values[0].low);
  let extreme = Number(values[0].high);
  let acceleration = 0.02;
  for (let i = 1; i < values.length; i += 1) {
    const high = Number(values[i].high);
    const low = Number(values[i].low);
    sar += acceleration * (extreme - sar);
    if (rising) {
      if (low < sar) {
        rising = false;
        sar = extreme;
        extreme = low;
        acceleration = 0.02;
      } else {
        extreme = Math.max(extreme, high);
      }
    } else if (high > sar) {
      rising = true;
      sar = extreme;
      extreme = high;
      acceleration = 0.02;
    } else {
      extreme = Math.min(extreme, low);
    }
    if (i > 1) {
      acceleration = Math.min(0.2, acceleration + 0.02);
    }
    result.push(sar);
  }
  return result;
}

function supertrend(values: KlineItem[], period: number, multiplier: number) {
  const size = Math.max(2, Math.floor(period));
  const atr: Array<number | null> = [];
  let trSum = 0;
  for (let i = 0; i < values.length; i += 1) {
    const high = Number(values[i].high);
    const low = Number(values[i].low);
    const prevClose = i > 0 ? Number(values[i - 1].close) : Number(values[i].close);
    const tr = Math.max(high - low, Math.abs(high - prevClose), Math.abs(low - prevClose));
    trSum += tr;
    if (i >= size) trSum -= Math.max(
      Number(values[i - size].high) - Number(values[i - size].low),
      Math.abs(Number(values[i - size].high) - Number(values[i - size - 1]?.close ?? values[i - size].close)),
      Math.abs(Number(values[i - size].low) - Number(values[i - size - 1]?.close ?? values[i - size].close)),
    );
    atr.push(i >= size - 1 ? trSum / size : null);
  }

  const up: Array<number | null> = [];
  const down: Array<number | null> = [];
  let trendUp = true;
  let finalUpper = Number(values[0].high);
  let finalLower = Number(values[0].low);
  for (let i = 0; i < values.length; i += 1) {
    const high = Number(values[i].high);
    const low = Number(values[i].low);
    const close = Number(values[i].close);
    const range = atr[i];
    if (range == null) {
      up.push(null);
      down.push(null);
      continue;
    }
    const basicUpper = (high + low) / 2 + multiplier * range;
    const basicLower = (high + low) / 2 - multiplier * range;
    const previousClose = i > 0 ? Number(values[i - 1].close) : close;
    finalUpper = basicUpper < finalUpper || previousClose > finalUpper ? basicUpper : finalUpper;
    finalLower = basicLower > finalLower || previousClose < finalLower ? basicLower : finalLower;
    if (trendUp) {
      if (close < finalLower) trendUp = false;
    } else if (close > finalUpper) {
      trendUp = true;
    }
    up.push(trendUp ? finalLower : null);
    down.push(trendUp ? null : finalUpper);
  }
  return { up, down };
}

function toLineData(items: KlineItem[], values: Array<number | null>): LineData[] {
  const result: LineData[] = [];
  for (let i = 0; i < items.length; i += 1) {
    const value = values[i];
    if (value == null || !Number.isFinite(value)) continue;
    result.push({ time: Math.floor(items[i].openTime / 1000) as Time, value });
  }
  return result;
}

function addOverlaySeries(
  key: string,
  color: string,
  lineWidth: 1 | 2 = 1,
  lineStyle: LineStyle = LineStyle.Solid,
): void {
  if (!chart) return;
  const series = chart.addSeries(LineSeries, {
    color,
    lineWidth,
    lineStyle,
    priceLineVisible: false,
    lastValueVisible: false,
    crosshairMarkerVisible: false,
  });
  overlaySeries.set(key, series);
}

function updateIndicatorSeries(items: KlineItem[]): void {
  if (!candleSeries) return;
  const closes = items.map((item) => Number(item.close));
  const settings = indicatorSettings.value;

  if (settings.ma.enabled) {
    overlaySeries.get('maFast')?.setData(toLineData(items, sma(closes, settings.ma.fast)));
    overlaySeries.get('maSlow')?.setData(toLineData(items, sma(closes, settings.ma.slow)));
  }
  if (settings.ema.enabled) {
    overlaySeries.get('emaFast')?.setData(toLineData(items, ema(closes, settings.ema.fast)));
    overlaySeries.get('emaSlow')?.setData(toLineData(items, ema(closes, settings.ema.slow)));
  }
  if (settings.boll.enabled) {
    const bands = bollinger(closes, settings.boll.period, settings.boll.multiplier);
    overlaySeries.get('bollMiddle')?.setData(toLineData(items, bands.middle));
    overlaySeries.get('bollUpper')?.setData(toLineData(items, bands.upper));
    overlaySeries.get('bollLower')?.setData(toLineData(items, bands.lower));
  }
  if (settings.vwap.enabled) {
    overlaySeries.get('vwap')?.setData(toLineData(items, vwap(items)));
  }
  if (settings.sar.enabled) {
    overlaySeries.get('sar')?.setData(toLineData(items, parabolicSar(items)));
  }
  if (settings.supertrend.enabled) {
    const trend = supertrend(items, settings.supertrend.period, settings.supertrend.multiplier);
    overlaySeries.get('supertrendUp')?.setData(toLineData(items, trend.up));
    overlaySeries.get('supertrendDown')?.setData(toLineData(items, trend.down));
  }
}

function rebuildIndicatorSeries(): void {
  if (!chart) return;
  for (const series of overlaySeries.values()) {
    try {
      chart.removeSeries(series);
    } catch {
      // 图表销毁或 series 已移除时忽略
    }
  }
  overlaySeries.clear();
  const settings = indicatorSettings.value;

  if (settings.ma.enabled) {
    addOverlaySeries('maFast', settings.ma.fastColor, 1);
    addOverlaySeries('maSlow', settings.ma.slowColor, 1);
  }
  if (settings.ema.enabled) {
    addOverlaySeries('emaFast', settings.ema.fastColor, 1);
    addOverlaySeries('emaSlow', settings.ema.slowColor, 1);
  }
  if (settings.boll.enabled) {
    addOverlaySeries('bollMiddle', settings.boll.middleColor, 1, LineStyle.Dashed);
    addOverlaySeries('bollUpper', settings.boll.upperColor, 1);
    addOverlaySeries('bollLower', settings.boll.lowerColor, 1);
  }
  if (settings.vwap.enabled) addOverlaySeries('vwap', settings.vwap.color, 2);
  if (settings.sar.enabled) addOverlaySeries('sar', settings.sar.color, 1, LineStyle.Dotted);
  if (settings.supertrend.enabled) {
    addOverlaySeries('supertrendUp', settings.supertrend.upColor, 2);
    addOverlaySeries('supertrendDown', settings.supertrend.downColor, 2);
  }
  updateIndicatorSeries(normalizeKlines(props.klines));
}

// 把成交时间对齐到它所在的 K 线，避免 lightweight-charts 因时间点不存在而不显示标记
function findBarTime(barTimes: number[], target: number): number | null {
  if (!barTimes.length || target < barTimes[0]) return null;
  let low = 0;
  let high = barTimes.length - 1;
  let result = barTimes[0];
  while (low <= high) {
    const mid = Math.floor((low + high) / 2);
    if (barTimes[mid] <= target) {
      result = barTimes[mid];
      low = mid + 1;
    } else {
      high = mid - 1;
    }
  }
  return result;
}

function buildTradeMarkers(items: KlineItem[]): SeriesMarker<Time>[] {
  const trades = props.tradeMarkers ?? [];
  if (!trades.length || !items.length) return [];

  const barTimes = items.map((k) => Math.floor(k.openTime / 1000));
  const markers: SeriesMarker<Time>[] = [];

  for (const trade of trades) {
    const markerTime = Math.floor(Number(trade.time) / 1000);
    if (!Number.isFinite(markerTime)) continue;
    const barTime = findBarTime(barTimes, markerTime);
    if (barTime == null) continue;

    const isBuy = trade.side === 'buy';
    markers.push({
      time: barTime as Time,
      position: isBuy ? 'belowBar' : 'aboveBar',
      shape: isBuy ? 'arrowUp' : 'arrowDown',
      color: isBuy ? '#00c087' : '#f6465d',
      text: isBuy ? 'B' : 'S',
      size: 1.5,
    });
  }

  return markers.sort((a, b) => Number(a.time) - Number(b.time));
}

function updateTradeMarkers(items: KlineItem[]) {
  if (!markersApi) return;
  markersApi.setMarkers(buildTradeMarkers(items));
}

function formatChartPrice(value: number): string {
  if (!Number.isFinite(value)) return '--';
  const abs = Math.abs(value);
  const digits = abs >= 100 ? 2 : abs >= 1 ? 4 : 6;
  return value.toLocaleString('en-US', {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  });
}

function formatChartPnl(value: number): string {
  if (!Number.isFinite(value)) return '--';
  return `${value >= 0 ? '+' : ''}${value.toFixed(2)}`;
}

// 把开仓价/强平价纳入价格轴范围，价格波动大时虚线也不会跑出屏幕
function applyPositionAutoscale() {
  if (!candleSeries) return;
  const levels = positionPriceLevels.filter((value) => Number.isFinite(value) && value > 0);
  candleSeries.applyOptions({
    autoscaleInfoProvider: (original: () => AutoscaleInfo | null) => {
      const info = original();
      if (!levels.length) return info;
      const baseMin = info?.priceRange?.minValue;
      const baseMax = info?.priceRange?.maxValue;
      const minValue = baseMin == null ? Math.min(...levels) : Math.min(baseMin, ...levels);
      const maxValue = baseMax == null ? Math.max(...levels) : Math.max(baseMax, ...levels);
      return { priceRange: { minValue, maxValue }, margins: info?.margins };
    },
  });
}

// 持仓开仓价虚线：颜色跟随盈亏，标题显示当前浮动盈亏
function updatePositionLines() {
  if (!candleSeries) return;

  const position = props.position;
  const entry = Number(position?.entryPrice);
  const liquidation = Number(position?.liquidationPrice);
  const pnl = Number(position?.unrealizedPnl || 0);

  const nextLevels = [entry, liquidation].filter((value) => Number.isFinite(value) && value > 0);
  const levelsChanged =
    nextLevels.length !== positionPriceLevels.length ||
    nextLevels.some((value, index) => Math.abs(value - positionPriceLevels[index]) > 1e-9);
  if (levelsChanged) {
    positionPriceLevels = nextLevels;
    applyPositionAutoscale();
  }

  if (position && Number.isFinite(entry) && entry > 0) {
    const color = pnl >= 0 ? '#00c087' : '#f6465d';
    const title = `${$t('kline.entry')} ${formatChartPrice(entry)} · ${$t('kline.pnl')} ${formatChartPnl(pnl)}`;
    if (!entryPriceLine) {
      entryPriceLine = candleSeries.createPriceLine({
        price: entry,
        color,
        lineWidth: 1,
        lineStyle: LineStyle.Dashed,
        axisLabelVisible: true,
        title,
      });
    } else {
      entryPriceLine.applyOptions({ price: entry, color, title });
    }
  } else if (entryPriceLine) {
    candleSeries.removePriceLine(entryPriceLine);
    entryPriceLine = null;
  }

  if (position && Number.isFinite(liquidation) && liquidation > 0) {
    const title = `${$t('kline.liquidation')} ${formatChartPrice(liquidation)}`;
    if (!liquidationPriceLine) {
      liquidationPriceLine = candleSeries.createPriceLine({
        price: liquidation,
        color: '#f5a623',
        lineWidth: 1,
        lineStyle: LineStyle.Dashed,
        axisLabelVisible: true,
        title,
      });
    } else {
      liquidationPriceLine.applyOptions({ price: liquidation, title });
    }
  } else if (liquidationPriceLine) {
    candleSeries.removePriceLine(liquidationPriceLine);
    liquidationPriceLine = null;
  }
}

function initChart() {
  if (!chartContainer.value) return;

  const container = chartContainer.value;
  const isDark = document.documentElement.getAttribute('data-theme') !== 'light';

  chart = createChart(container, {
    layout: {
      background: { type: ColorType.Solid, color: 'transparent' },
      textColor: isDark ? '#8b93a6' : '#657089',
    },
    localization: {
      timeFormatter: (time: number) => {
        const d = new Date(time * 1000);
        const pad = (n: number) => n.toString().padStart(2, '0');
        return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
      },
    },
    grid: {
      vertLines: { color: isDark ? '#202531' : '#edf2f8' },
      horzLines: { color: isDark ? '#202531' : '#edf2f8' },
    },
    crosshair: {
      mode: 0,
    },
    // 允许鼠标拖拽平移、滚轮缩放，触屏也支持拖动
    handleScroll: {
      mouseWheel: true,
      pressedMouseMove: true,
      horzTouchDrag: true,
      vertTouchDrag: true,
    },
    handleScale: {
      axisPressedMouseMove: true,
      mouseWheel: true,
      pinch: true,
    },
    kineticScroll: {
      mouse: true,
      touch: true,
    },
    rightPriceScale: {
      borderColor: isDark ? '#2a3140' : '#d7deea',
    },
    timeScale: {
      borderColor: isDark ? '#2a3140' : '#d7deea',
      timeVisible: true,
      secondsVisible: isSecondsInterval.value,
      // 新 K 线只在用户本来贴着最新一根时向右推进；用户拖到历史区域后不要移动视口
      shiftVisibleRangeOnNewBar: true,
      // 窗口大小变化时保持用户当前的时间范围
      lockVisibleTimeRangeOnResize: true,
      tickMarkFormatter: (time: number) => {
        const d = new Date(time * 1000);
        const pad = (n: number) => n.toString().padStart(2, '0');
        const h = pad(d.getHours());
        const m = pad(d.getMinutes());
        const s = isSecondsInterval.value ? `:${pad(d.getSeconds())}` : '';
        return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${h}:${m}${s}`;
      },
    },
    width: container.clientWidth,
    height: 460,
  });

  candleSeries = chart.addSeries(CandlestickSeries, {
    upColor: '#00c087',
    downColor: '#f6465d',
    borderUpColor: '#00c087',
    borderDownColor: '#f6465d',
    wickUpColor: '#00c087',
    wickDownColor: '#f6465d',
  });

  volumeSeries = chart.addSeries(HistogramSeries, {
    priceFormat: { type: 'volume' },
    priceScaleId: '',
  });

  // 成交标记插件：B 买 / S 卖
  markersApi = createSeriesMarkers(candleSeries, []);

  volumeSeries.priceScale().applyOptions({
    scaleMargins: { top: 0.8, bottom: 0 },
  });

  chart.subscribeCrosshairMove((param) => {
    if (param.time && param.point) {
      container.style.cursor = 'crosshair';
    } else {
      container.style.cursor = 'default';
    }
  });

  chart.subscribeClick((param) => {
    if (!param.point || !candleSeries) return;
    const data = param.seriesData?.get(candleSeries);
    if (data) {
      const candle = data as CandlestickData;
      if (candle.close !== undefined) {
        emit('clickPrice', candle.close);
      }
    }
  });

  isInitialLoad = true;
  rebuildIndicatorSeries();
  updateChartData();
  updatePositionLines();
}

function updateChartData() {
  if (!candleSeries || !volumeSeries) return;
  const items = normalizeKlines(props.klines);

  candleSeries.setData(buildCandleData(items));
  volumeSeries.setData(indicatorSettings.value.volume.enabled ? buildVolumeData(items) : []);
  updateIndicatorSeries(items);
  updateTradeMarkers(items);

  if (!items.length) return;

  // 只在首次加载/切换品种周期时定位到最新一根。
  // 用户拖动后 lightweight-charts 会保留当前视口，这里不再做任何 scrollToPosition/setVisibleRange，
  // 避免实时刷新或新 K 线到达时把用户拖到的位置抢回最右侧。
  if (isInitialLoad) {
    chart?.timeScale().scrollToPosition(0, false);
    isInitialLoad = false;
  }

  // K 线重绘后再次应用持仓虚线，避免切换交易所/刷新后虚线丢失
  updatePositionLines();
}

function handleResize() {
  if (chart && chartContainer.value) {
    chart.applyOptions({ width: chartContainer.value.clientWidth });
  }
}

function applyTimeScaleOptions() {
  if (chart) {
    chart.applyOptions({
      timeScale: {
        timeVisible: true,
        secondsVisible: isSecondsInterval.value,
      },
    });
  }
}

watch(() => [props.klines, props.symbol, props.modelValue], () => {
  if (props.symbol !== lastSymbol) {
    lastSymbol = props.symbol;
    isInitialLoad = true;
  }
  nextTick(updateChartData);
}, { deep: false });

watch(() => props.modelValue, () => {
  isInitialLoad = true;
  nextTick(() => {
    applyTimeScaleOptions();
    updateChartData();
  });
});

// 订单成交后刷新 B/S 标记
watch(() => props.tradeMarkers, () => {
  nextTick(() => updateTradeMarkers(normalizeKlines(props.klines)));
});

// 持仓变化时刷新开仓/强平盈亏虚线
watch(() => props.position, () => {
  nextTick(updatePositionLines);
});

let resizeObserver: ResizeObserver | null = null;

onMounted(() => {
  nextTick(() => {
    initChart();
  });
  if (typeof ResizeObserver !== 'undefined') {
    resizeObserver = new ResizeObserver(() => handleResize());
    if (chartContainer.value) {
      resizeObserver.observe(chartContainer.value);
    }
  }
});

onBeforeUnmount(() => {
  if (resizeObserver) resizeObserver.disconnect();
  if (chart) {
    chart.remove();
    chart = null;
  }
  candleSeries = null;
  volumeSeries = null;
  markersApi = null;
  overlaySeries.clear();
  entryPriceLine = null;
  liquidationPriceLine = null;
  positionPriceLevels = [];
});
</script>

<style scoped>
.kline-card {
  padding: 22px;
}

.kline-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 16px;
  margin-bottom: 16px;
  flex-wrap: wrap;
}

.kline-header-left {
  display: flex;
  align-items: center;
  gap: 16px;
  flex-wrap: wrap;
}

.interval-group {
  display: flex;
  gap: 4px;
  flex-wrap: wrap;
}

.interval-btn {
  padding: 6px 12px;
  border: 1px solid transparent;
  border-radius: 8px;
  background: var(--bg-soft);
  color: var(--text-secondary);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  transition: all 0.15s ease;
}

.interval-btn.active {
  border-color: rgba(187, 255, 39, 0.36);
  background: rgba(187, 255, 39, 0.1);
  color: #bbff27;
}

.interval-btn.disabled {
  opacity: 0.4;
  cursor: not-allowed;
}

.chart-container {
  width: 100%;
  min-height: 460px;
  cursor: grab;
  touch-action: none;
  user-select: none;
}

.chart-container:active {
  cursor: grabbing;
}

.kline-header-actions {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.indicator-trigger {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 7px 11px;
  border: 1px solid var(--border-color);
  border-radius: 8px;
  background: var(--bg-soft);
  color: var(--text-primary);
  font-size: 12px;
  font-weight: 700;
  cursor: pointer;
}

.indicator-trigger:hover {
  border-color: rgba(187, 255, 39, 0.4);
  color: #bbff27;
}

.indicator-trigger-icon {
  font-size: 16px;
  line-height: 1;
}

.indicator-backdrop {
  position: fixed;
  inset: 0;
  z-index: 120;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 20px;
  background: rgba(0, 0, 0, 0.62);
}

.indicator-modal {
  width: min(920px, 100%);
  max-height: min(760px, 92vh);
  display: flex;
  flex-direction: column;
  overflow: hidden;
  border: 1px solid var(--border-color);
  border-radius: 12px;
  background: var(--bg-card, #171b24);
  color: var(--text-primary);
  box-shadow: 0 24px 80px rgba(0, 0, 0, 0.5);
}

.indicator-modal-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 18px 20px;
  border-bottom: 1px solid var(--border-color);
}

.indicator-modal-head h3 {
  margin: 0;
  font-size: 16px;
}

.indicator-close {
  border: 0;
  background: transparent;
  color: var(--text-secondary);
  font-size: 24px;
  line-height: 1;
  cursor: pointer;
}

.indicator-tabs {
  display: flex;
  gap: 4px;
  padding: 10px 20px 0;
  border-bottom: 1px solid var(--border-color);
}

.indicator-tab {
  border: 0;
  border-bottom: 2px solid transparent;
  padding: 8px 12px 10px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 13px;
  font-weight: 700;
  cursor: pointer;
}

.indicator-tab.active {
  border-bottom-color: #bbff27;
  color: #bbff27;
}

.indicator-body {
  padding: 14px 20px;
  overflow: auto;
}

.indicator-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 12px 0;
  border-bottom: 1px solid rgba(255, 255, 255, 0.06);
}

.indicator-name {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 140px;
  font-size: 13px;
  font-weight: 700;
  cursor: pointer;
}

.indicator-name input {
  width: 16px;
  height: 16px;
  accent-color: #bbff27;
}

.indicator-fields {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  color: var(--text-secondary);
  font-size: 12px;
}

.indicator-fields label {
  display: inline-flex;
  align-items: center;
  gap: 5px;
}

.indicator-fields input[type='number'] {
  width: 64px;
  padding: 5px 6px;
  border: 1px solid var(--border-color);
  border-radius: 6px;
  background: var(--bg-soft);
  color: var(--text-primary);
}

.indicator-fields input[type='color'] {
  width: 28px;
  height: 28px;
  padding: 2px;
  border: 1px solid var(--border-color);
  border-radius: 6px;
  background: transparent;
  cursor: pointer;
}

.indicator-hint {
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.6;
}

.indicator-footer {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  padding: 14px 20px;
  border-top: 1px solid var(--border-color);
}

@media (max-width: 720px) {
  .indicator-row {
    align-items: flex-start;
    flex-direction: column;
  }

  .indicator-name {
    min-width: 0;
  }
}
</style>
