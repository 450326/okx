import type { DesktopBackendStatus } from './stores/desktop-backend';

interface WebView {
  postMessage(message: string): void;
  addEventListener(name: 'message', handler: (event: MessageEvent<DesktopBackendStatus>) => void): void;
}

// WebKitGTK exposes only the local app's message handler.
const linux = location.protocol === 'okx:' && location.host === 'localhost'
  ? (window as Window & { webkit?: { messageHandlers?: { okx?: Pick<WebView, 'postMessage'> } } })
    .webkit?.messageHandlers?.okx
  : undefined;

const webview: WebView | undefined = linux ? {
  postMessage: message => linux.postMessage(message),
  addEventListener: (_, listener) => window.addEventListener('okx-backend', event =>
    listener(event as MessageEvent<DesktopBackendStatus>)),
} : location.origin === 'https://okx.localhost'
  ? (window as Window & { chrome?: { webview?: WebView } }).chrome?.webview
  : undefined;

if (webview) {
  const listeners = new Set<(status: DesktopBackendStatus) => void>();
  webview.addEventListener('message', ({ data }) => {
    for (const listener of listeners) listener(data);
  });

  function request(command: string): Promise<DesktopBackendStatus> {
    return new Promise((resolve, reject) => {
      const receive = (status: DesktopBackendStatus) => {
        clearTimeout(timeout);
        listeners.delete(receive);
        resolve(status);
      };
      const timeout = setTimeout(() => {
        listeners.delete(receive);
        reject(new Error('Desktop service timeout'));
      }, 5000);
      listeners.add(receive);
      webview!.postMessage(command);
    });
  }

  window.desktopBackend = {
    getStatus: () => request('status'),
    start: () => request('start'),
    pause: () => request('pause'),
    restart: () => request('restart'),
    onStatus(callback) {
      listeners.add(callback);
      return () => listeners.delete(callback);
    },
  };
}

export function notifyReady(): void {
  webview?.postMessage('ui-ready');
}
