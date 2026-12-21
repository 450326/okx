<template>
  <div class="app-shell">
    <header v-if="showGlobalHeader" class="global-header">
      <div class="header-left">
        <RouterLink to="/" class="logo">Kaser22</RouterLink>
      </div>
      <div class="header-right">
        <CurrencySwitcher compact />
        <LocaleSwitcher compact />
      </div>
    </header>
    <RouterView />
    <!-- 桌面壳：后端被暂停/启动失败时盖住界面并提供启动按钮；浏览器里不渲染 -->
    <BackendGate />
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import { RouterLink, useRoute } from 'vue-router';
import LocaleSwitcher from './components/common/LocaleSwitcher.vue';
import CurrencySwitcher from './components/common/CurrencySwitcher.vue';
import BackendGate from './components/system/BackendGate.vue';

const route = useRoute();
const showGlobalHeader = computed(() => route.name !== 'login');
</script>

<style scoped>
.app-shell {
  min-height: 100vh;
  min-height: 100dvh;
  padding: var(--safe-top) var(--safe-right) var(--safe-bottom) var(--safe-left);
  display: flex;
  flex-direction: column;
}

.global-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 24px;
  border-bottom: 1px solid rgba(255, 255, 255, 0.06);
  background: var(--bg-primary);
  z-index: 10;
}

.header-left {
  display: flex;
  align-items: center;
  flex-shrink: 0;
}

.logo {
  font-size: 20px;
  font-weight: 800;
  color: var(--text-primary);
  text-decoration: none;
}

.header-right {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 10px;
  min-width: 0;
  overflow-x: auto;
  scrollbar-width: none;
}

.header-right::-webkit-scrollbar {
  display: none;
}

.header-right :deep(.compact-switch) {
  display: none;
}

@media (max-width: 620px) {
  .header-right :deep(button) {
    display: none;
  }

  .header-right :deep(.compact-switch) {
    display: block;
    min-width: 0;
    max-width: 100%;
    height: 38px;
    padding: 0 5px;
    border: none;
    border-radius: 6px;
    background: var(--bg-soft);
    color: var(--text-primary);
    font-size: 14px;
  }

  .header-right :deep(.locale-switcher),
  .header-right :deep(.currency-switcher) {
    min-width: 0;
  }
}

@media (max-width: 960px) {
  .global-header {
    padding: 8px 16px;
  }
}

@media (max-width: 760px) {
  .global-header {
    padding: 8px 12px;
  }

  .logo {
    font-size: 17px;
  }

  .header-right {
    gap: 6px;
  }

  .header-right :deep(.curr-btn),
  .header-right :deep(.locale-btn) {
    padding: 4px 6px;
    font-size: 11px;
  }
}
</style>
