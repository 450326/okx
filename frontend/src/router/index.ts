import { androidApp, getApiBaseUrl } from '../config/api';
import { watch } from 'vue';
import { createRouter, createWebHashHistory, createWebHistory } from 'vue-router';
import { useDesktopBackendStore } from '../stores/desktop-backend';

// 引入认证状态 Store
import { useAuthStore } from '../stores/auth';

// 创建路由实例
const router = createRouter({
  // 桌面端静态资源映射没有服务器回退，刷新时保留当前路由。
  history: window.desktopBackend || androidApp ? createWebHashHistory() : createWebHistory(),
  // 路由配置表
  routes: [
    {
      path: '/login',      // 登录页路由
      name: 'login',        // 路由名称
      component: () => import('../pages/LoginPage.vue'), // 登录页组件
    },
    {
      path: '/server-settings',
      name: 'server-settings',
      component: () => import('../pages/ServerSettingsPage.vue'),
    },
    {
      path: '/',            // 根路径，使用应用布局
      component: () => import('../layouts/AppLayout.vue'),  // 布局组件
      meta: { requiresAuth: true },  // 元信息：需要登录
      children: [
        { path: '', name: 'home', component: () => import('../pages/HomePage.vue') },                    // 首页
        { path: 'markets', name: 'markets', component: () => import('../pages/MarketsPage.vue') },       // 行情页
        { path: 'prediction', name: 'prediction', component: () => import('../pages/PredictionPage.vue') },  // 预测市场页
        { path: 'prediction/:slug', name: 'prediction-detail', component: () => import('../pages/PredictionDetailPage.vue'), props: true },  // 预测市场详情
        { path: 'trade/:symbol?', name: 'trade', component: () => import('../pages/TradePage.vue'), props: true },  // 交易页（可选交易对参数）
        { path: 'spot/:symbol?', name: 'spot', component: () => import('../pages/SpotPage.vue'), props: true },  // 现货页（可选交易对参数）
        { path: 'positions', name: 'positions', component: () => import('../pages/PositionsPage.vue') }, // 持仓页
        { path: 'assets', name: 'assets', component: () => import('../pages/AssetsPage.vue') },          // 资产页
        { path: 'settings', name: 'settings', component: () => import('../pages/SettingsPage.vue') },    // 设置页
        { path: 'orders/history', name: 'orders-history', component: () => import('../pages/OrdersHistoryPage.vue') },  // 历史委托页
      ],
    },
  ],
});

// 全局路由前置守卫：未登录时跳转登录页，不再自动使用演示账号
router.beforeEach(async (to) => {
  // 登录页与服务器设置页始终可访问
  if (androidApp && !getApiBaseUrl() && to.name !== 'server-settings') {
    return { name: 'server-settings' };
  }
  if (to.name === 'login') return true;
  if (to.name === 'server-settings') return true;

  // 不需要认证的路由直接放行
  if (!to.meta?.requiresAuth) return true;

  const authStore = useAuthStore();
  const token = localStorage.getItem('accessToken');

  // 没有令牌：带上回跳地址去登录页，由用户自己选择账号或游客登录
  if (!token) {
    return { name: 'login', query: { redirect: to.fullPath } };
  }

  // WebView 和服务并行启动。等待本机服务就绪，避免把启动中的请求失败当成登录过期。
  const desktop = useDesktopBackendStore();
  if (desktop.available && !desktop.isRunning) {
    await new Promise<void>((resolve) => {
      const stop = watch(() => desktop.isRunning, (running) => {
        if (running) {
          stop();
          resolve();
        }
      });
    });
  }

  // 有令牌但内存里还没有用户信息（例如刷新页面），补拉一次
  if (!authStore.isAuthenticated) {
    try {
      await authStore.fetchMe();
    } catch {
      // 令牌失效时清掉本地会话，避免带着坏 token 反复请求
      await authStore.logout();
    }
  }

  if (!authStore.isAuthenticated) {
    return { name: 'login', query: { redirect: to.fullPath } };
  }

  return true;
});

// 导出路由实例
export default router;
