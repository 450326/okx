// 开发环境默认放行的本地前端地址（Vite dev / preview）
const DEV_CORS_ORIGINS = [
  'http://127.0.0.1:5173',
  'http://localhost:5173',
  'http://127.0.0.1:4173',
  'http://localhost:4173',
];

/**
 * CORS 白名单：
 * - CORS_ORIGINS 显式配置优先（逗号分隔，桌面端只允许本地 WebView2 的虚拟主机）
 * - 未配置时，仅开发环境放行本地前端；生产环境默认不放行任何跨域来源
 */
export function resolveCorsOrigins(): Set<string> {
  const configured = (process.env.CORS_ORIGINS || '')
    .split(',')
    .map((value) => value.trim())
    .filter(Boolean);
  if (configured.length) return new Set(configured);
  if (process.env.NODE_ENV === 'production') return new Set();
  return new Set(DEV_CORS_ORIGINS);
}

export function allowedOrigin(origin: string | undefined, origins = resolveCorsOrigins()): boolean {
  return origin === undefined || origins.has(origin);
}
