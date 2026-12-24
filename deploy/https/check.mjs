// Node.js 24。只读取公开健康信息和 Engine.IO 握手，不带账户凭据。
import { get } from 'node:https';
import { json } from 'node:stream/consumers';

const domain = process.argv[2]?.toLowerCase();
const path = '/api/v1/health';
if (process.argv.length !== 3 || !/^[a-z0-9.-]+\.[a-z][a-z0-9-]*$/.test(domain ?? '')) {
  console.error('用法：node deploy/https/check.mjs api.your-domain.com');
  process.exit(1);
}
if (process.env.NODE_TLS_REJECT_UNAUTHORIZED === '0') {
  console.error('请先恢复 TLS 证书验证。');
  process.exit(1);
}

async function checkHealth(origin) {
  const res = await new Promise((resolve, reject) => {
    get(`https://${domain}${path}`, {
      headers: { Origin: origin },
      signal: AbortSignal.timeout(10000),
    }, resolve).on('error', reject);
  });
  try {
    if (res.statusCode !== 200) throw new Error(`健康检查 HTTP ${res.statusCode}`);
    if (res.headers['access-control-allow-origin'] !== origin) {
      throw new Error('请检查后端 CORS_ORIGINS');
    }
    const cert = res.socket.getPeerCertificate();
    const { code, data } = await json(res);
    if (code !== 0 || data?.service !== 'okx-futures-backend' || data.status !== 'ok') {
      throw new Error('健康检查未返回 OKX 后端的正常状态');
    }
    return cert.valid_to;
  } finally {
    res.destroy();
  }
}

async function checkWebSocket() {
  const ws = new WebSocket(`wss://${domain}/socket.io/?EIO=4&transport=websocket`);
  let timer;
  try {
    const data = await new Promise((resolve, reject) => {
      timer = setTimeout(() => reject(new Error('WSS 握手超时')), 10000);
      ws.onerror = event => reject(event.error || new Error('WSS 连接失败'));
      ws.onclose = () => reject(new Error('WSS 握手前连接关闭'));
      ws.onmessage = event => resolve(event.data);
    });
    if (data[0] !== '0' || !JSON.parse(data.slice(1)).sid) {
      throw new Error('未收到 Engine.IO 握手数据');
    }
  } finally {
    clearTimeout(timer);
    ws.close();
  }
}

let stage = 'HTTP 跳转';
try {
  const res = await fetch(`http://${domain}${path}`, {
    redirect: 'manual', signal: AbortSignal.timeout(10000),
  });
  await res.body?.cancel();
  if (![301, 308].includes(res.status) || res.headers.get('location') !== `https://${domain}${path}`) {
    throw new Error(`HTTP ${res.status}，未永久跳转到同域名的 HTTPS 地址`);
  }
  console.log('HTTP → HTTPS 正常');
  for (const origin of ['capacitor://localhost', 'https://appassets.androidplatform.net']) {
    stage = `HTTPS ${origin}`;
    const expiry = await checkHealth(origin);
    console.log(`${origin} 健康检查通过，证书有效至 ${expiry}`);
  }
  stage = '实时连接';
  await checkWebSocket();
  console.log(`WSS 握手通过。手机服务地址 https://${domain}/api/v1`);
} catch (error) {
  console.error(`${stage} 失败：${error.cause?.message || error.message}`);
  process.exitCode = 1;
}
