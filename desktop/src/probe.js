// Executed only in a fresh, hidden --smoke-test WebView.
(async () => {
  const bridge = window.desktopBackend;
  const host = location.protocol === 'okx:' ? window.webkit.messageHandlers.okx : chrome.webview;
  const health = async () => {
    const response = await fetch('http://127.0.0.1:3000/api/v1/health');
    const { data } = await response.json();
    if (data?.status !== 'ok' || data.service !== 'okx-futures-backend') throw Error('health');
  };
  const waitRunning = () => new Promise((resolve, reject) => {
    const stop = bridge.onStatus(({ state }) => {
      if (state === 'starting') return;
      stop();
      if (state === 'running') resolve();
      else reject(Error(state));
    });
  });

  if ((await bridge.getStatus()).state !== 'running') throw Error('status');
  await health();
  if (!document.querySelector('.login-page') || document.querySelector('.backend-gate')) throw Error('login');
  host.postMessage('healthy');
  if ((await bridge.pause()).state !== 'paused') throw Error('pause');
  await new Promise(resolve => setTimeout(resolve, 25));
  if (!document.querySelector('.backend-gate')) throw Error('pause gate');
  for (const action of ['start', 'restart']) {
    const ready = waitRunning();
    await bridge[action]();
    await ready;
    await health();
  }
  host.postMessage('verified');
})().catch(() => (window.webkit?.messageHandlers?.okx || chrome.webview).postMessage('failed'));
