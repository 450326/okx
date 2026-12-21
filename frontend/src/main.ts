import { notifyReady } from './desktop';
// 引入 Vue 应用创建函数
import { createApp } from 'vue';
// 引入 Pinia 状态管理库
import { createPinia } from 'pinia';
// 引入根组件
import App from './App.vue';
// 引入路由配置
import router from './router';
// 引入主题 Store
import { useThemeStore } from './stores/theme';
// 引入 i18n Store
import { useI18nStore } from './i18n/store';
// 引入货币 Store
import { useCurrencyStore } from './stores/currency';
// 引入全局样式
import './styles/global.css';

// 创建 Vue 应用实例
const app = createApp(App);
// 创建 Pinia 实例
const pinia = createPinia();

// 注册 Pinia 插件
app.use(pinia);
// 注册路由插件
app.use(router);

// 初始化主题配置
useThemeStore(pinia).initializeTheme();
// 初始化语言设置
useI18nStore(pinia).initLocale();
// 初始化计价单位
useCurrencyStore(pinia).initQuote();
// 挂载应用
app.mount('#app');
// 组件挂载即撤下遮罩，桌面端后端故障时也要让恢复按钮可见。
const loading = document.getElementById('app-loading');
if (window.desktopBackend) {
  loading?.remove();
  void router.isReady().then(notifyReady);
}
else void router.isReady().finally(() => loading?.remove());
