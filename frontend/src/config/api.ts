export const androidApp = import.meta.env.MODE === 'android' && location.origin === 'https://appassets.androidplatform.net';
const STORAGE_KEY = 'apiBaseUrl';
const DEFAULT_API_BASE_URL = window.desktopBackend ? 'http://127.0.0.1:3000/api/v1' : 'http://localhost:3000/api/v1';

export function normalizeApiBaseUrl(value: string | null | undefined): string {
  let url = String(value || '').trim();
  if (androidApp) {
    if (!url) return '';
    if (!/^[a-z][a-z0-9+.-]*:\/\//i.test(url)) url = 'https://' + url;
    try {
      const target = new URL(url);
      if (target.protocol !== 'https:' || target.username || target.password ||
          target.search || target.hash || target.origin === location.origin) return '';
      url = target.href;
    } catch { return ''; }
  }
  if (!url) url = (import.meta.env.VITE_API_BASE_URL || DEFAULT_API_BASE_URL).trim();
  if (!/^https?:\/\//i.test(url)) url = `http://${url}`;
  url = url.replace(/\/+$/, '');
  if (!/\/api\/v1$/i.test(url)) url = `${url}/api/v1`;
  return url;
}

export function getApiBaseUrl(): string {
  try {
    const stored = localStorage.getItem(STORAGE_KEY);
    if (stored) return normalizeApiBaseUrl(stored);
  } catch {
    // 隐私模式/localStorage 不可用时退回构建配置。
  }
  if (androidApp) return normalizeApiBaseUrl(import.meta.env.VITE_API_BASE_URL);
  if (window.desktopBackend) return DEFAULT_API_BASE_URL;
  return normalizeApiBaseUrl(import.meta.env.VITE_API_BASE_URL || DEFAULT_API_BASE_URL);
}

export function getServerBaseUrl(): string {
  return getApiBaseUrl().replace(/\/api\/v1\/?$/i, '');
}

export function setApiBaseUrl(value: string): string {
  const normalized = normalizeApiBaseUrl(value);
  if (androidApp && !normalized) throw new Error('HTTPS required');
  if (androidApp && normalized !== getApiBaseUrl()) {
    localStorage.removeItem('accessToken');
    localStorage.removeItem('refreshToken');
  }
  localStorage.setItem(STORAGE_KEY, normalized);
  window.dispatchEvent(new CustomEvent('api-base-url-changed', { detail: normalized }));
  return normalized;
}

export function resetApiBaseUrl(): string {
  localStorage.removeItem(STORAGE_KEY);
  return getApiBaseUrl();
}

export function isCustomApiBaseUrl(): boolean {
  return Boolean(localStorage.getItem(STORAGE_KEY));
}
