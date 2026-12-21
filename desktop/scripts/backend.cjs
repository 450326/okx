// The installed runtime has no dependency on the working directory or a developer .env.
const fs = require('node:fs');
const path = require('node:path');
const { randomBytes } = require('node:crypto');
const home = process.env.OKX_DESKTOP_HOME;
if (!home || !path.isAbsolute(home)) throw new Error('Missing desktop data directory');
const file = path.join(home, 'runtime-secrets.json');
const data = path.join(home, 'data');
fs.mkdirSync(home, { recursive: true });
if (!fs.existsSync(file)) {
  if (fs.existsSync(data) && fs.readdirSync(data).length) {
    throw new Error('Existing data requires the original runtime-secrets.json');
  }
  fs.writeFileSync(file, JSON.stringify({
    accountEncryptionKey: randomBytes(32).toString('hex'),
    authJwtSecret: randomBytes(48).toString('hex'),
  }), { flag: 'wx', mode: 0o600 });
}
const secrets = JSON.parse(fs.readFileSync(file, 'utf8'));
if (!/^[a-f0-9]{64}$/i.test(secrets.accountEncryptionKey) ||
    typeof secrets.authJwtSecret !== 'string' || secrets.authJwtSecret.length < 32) {
  throw new Error('Invalid runtime-secrets.json. Restore the original file.');
}
Object.assign(process.env, {
  NODE_ENV: 'production',
  OKX_DESKTOP: '1',
  OKX_DATA_DIR: data,
  HOST: '127.0.0.1',
  PORT: '3000',
  CORS_ORIGINS: process.platform === 'linux' ? 'okx://localhost' : 'https://okx.localhost',
  ACCOUNT_ENCRYPTION_KEY: process.env.ACCOUNT_ENCRYPTION_KEY || secrets.accountEncryptionKey,
  AUTH_JWT_SECRET: process.env.AUTH_JWT_SECRET || secrets.authJwtSecret,
});
require('../../backend/dist/main.js');
