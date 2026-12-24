// 账户存储和备份必须用相同规则解码主密钥。
export function decodeAccountKey(value: string): Buffer {
  const raw = value.trim();
  if (/^[0-9a-fA-F]{64}$/.test(raw)) return Buffer.from(raw, 'hex');
  const decoded = Buffer.from(raw, 'base64');
  if (decoded.length === 32) return decoded;
  throw new Error('ACCOUNT_ENCRYPTION_KEY 必须是 64 位 hex 或 32 字节 base64');
}
