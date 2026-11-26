<template>
  <div v-if="open" class="account-mode-backdrop" @click.self="$emit('close')">
    <div class="account-mode-sheet">
      <div class="account-mode-head">
        <button class="account-mode-back" type="button" @click="$emit('close')">‹</button>
        <h3>{{ $t('accountMode.title') }}</h3>
        <button class="account-mode-close" type="button" @click="$emit('close')">×</button>
      </div>

      <div class="account-mode-content">
        <article class="account-mode-card">
          <div class="account-mode-card-head">
            <h4>{{ $t('accountMode.spotTitle') }}</h4>
          </div>
          <div class="account-mode-tags">
            <span>{{ $t('accountMode.spot') }}</span>
            <span>{{ $t('accountMode.leverage') }}</span>
          </div>
          <p class="account-mode-subtitle">{{ $t('accountMode.spotSubtitle') }}</p>
          <ul>
            <li>{{ $t('accountMode.spotPoint1') }}</li>
            <li>{{ $t('accountMode.spotPoint2') }}</li>
          </ul>
        </article>

        <article class="account-mode-card selected">
          <div class="account-mode-card-head">
            <h4>{{ $t('accountMode.futuresTitle') }}</h4>
            <span class="account-mode-check">✓</span>
          </div>
          <div class="account-mode-tags">
            <span>{{ $t('accountMode.spot') }}</span>
            <span>{{ $t('accountMode.perpetual') }}</span>
            <span>{{ $t('accountMode.delivery') }}</span>
            <span>{{ $t('accountMode.options') }}</span>
          </div>
          <p class="account-mode-subtitle">{{ $t('accountMode.futuresSubtitle') }}</p>
          <ul>
            <li>{{ $t('accountMode.futuresPoint1') }}</li>
            <li>{{ $t('accountMode.futuresPoint2') }}</li>
          </ul>
        </article>

        <article class="account-mode-card unavailable">
          <div class="account-mode-card-head">
            <h4>{{ $t('accountMode.portfolioTitle') }}</h4>
            <span class="account-mode-badge">{{ $t('accountMode.unavailable') }}</span>
          </div>
          <div class="account-mode-tags">
            <span>{{ $t('accountMode.spot') }}</span>
            <span>{{ $t('accountMode.leverage') }}</span>
            <span>{{ $t('accountMode.perpetual') }}</span>
            <span>{{ $t('accountMode.delivery') }}</span>
            <span>{{ $t('accountMode.options') }}</span>
          </div>
          <p class="account-mode-subtitle">{{ $t('accountMode.portfolioSubtitle') }}</p>
          <ul>
            <li>{{ $t('accountMode.portfolioPoint1') }}</li>
            <li>{{ $t('accountMode.portfolioPoint2') }}</li>
          </ul>
        </article>
      </div>

      <div class="account-mode-footer">
        <div class="account-mode-current">
          <span>{{ $t('accountMode.currentTradeMode') }}</span>
          <strong>{{ currentMode }}</strong>
        </div>
        <RouterLink class="account-mode-settings" to="/settings" @click="$emit('close')">
          {{ $t('accountMode.openSettings') }}
        </RouterLink>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { RouterLink } from 'vue-router';
import { $t } from '../../utils/i18n';

defineProps<{
  open: boolean;
  currentMode: string;
}>();

defineEmits<{
  close: [];
}>();
</script>

<style scoped>
.account-mode-backdrop {
  position: fixed;
  inset: 0;
  z-index: 130;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 20px;
  background: rgba(0, 0, 0, 0.66);
}

.account-mode-sheet {
  width: min(760px, 100%);
  max-height: 92vh;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  border: 1px solid var(--border-color);
  border-radius: 14px;
  background: #171b24;
  color: var(--text-primary);
  box-shadow: 0 28px 90px rgba(0, 0, 0, 0.55);
}

.account-mode-head {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 16px 20px;
  border-bottom: 1px solid var(--border-color);
}

.account-mode-head h3 {
  flex: 1;
  margin: 0;
  font-size: 16px;
}

.account-mode-back,
.account-mode-close {
  border: 0;
  background: transparent;
  color: var(--text-secondary);
  font-size: 24px;
  line-height: 1;
  cursor: pointer;
}

.account-mode-content {
  padding: 16px 20px;
  overflow: auto;
}

.account-mode-card {
  margin-bottom: 14px;
  padding: 16px;
  border: 1px solid var(--border-color);
  border-radius: 12px;
  background: #1b202b;
}

.account-mode-card.selected {
  border-color: rgba(255, 255, 255, 0.75);
}

.account-mode-card.unavailable {
  opacity: 0.62;
}

.account-mode-card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.account-mode-card-head h4 {
  margin: 0;
  font-size: 18px;
}

.account-mode-check {
  display: inline-flex;
  width: 22px;
  height: 22px;
  align-items: center;
  justify-content: center;
  border-radius: 50%;
  background: #f4f5f7;
  color: #111;
  font-size: 13px;
  font-weight: 900;
}

.account-mode-badge {
  padding: 3px 8px;
  border: 1px solid var(--border-color);
  border-radius: 5px;
  color: var(--text-secondary);
  font-size: 11px;
}

.account-mode-tags {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 10px;
}

.account-mode-tags span {
  padding: 3px 7px;
  border-radius: 4px;
  background: rgba(255, 255, 255, 0.08);
  color: var(--text-secondary);
  font-size: 11px;
}

.account-mode-subtitle {
  margin: 12px 0 8px;
  color: var(--text-secondary);
  font-size: 12px;
}

.account-mode-card ul {
  margin: 0;
  padding-left: 18px;
  color: var(--text-primary);
  font-size: 12px;
  line-height: 1.7;
}

.account-mode-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 12px 20px;
  border-top: 1px solid var(--border-color);
}

.account-mode-current {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--text-secondary);
  font-size: 12px;
}

.account-mode-current strong {
  color: var(--text-primary);
}

.account-mode-settings {
  color: #bbff27;
  font-size: 13px;
  font-weight: 700;
  text-decoration: none;
}

@media (max-width: 600px) {
  .account-mode-backdrop {
    padding: 0;
  }

  .account-mode-sheet {
    width: 100%;
    max-height: 100vh;
    border-radius: 0;
  }

  .account-mode-footer {
    align-items: flex-start;
    flex-direction: column;
  }
}
</style>
