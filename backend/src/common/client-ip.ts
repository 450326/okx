import { isIP, SocketAddress } from 'node:net';

function normalizeIp(address?: string): string | undefined {
  if (!address || address.includes('%')) return undefined;
  const version = isIP(address);
  if (version === 4) return address;
  if (version !== 6) return undefined;
  // Keep IPv4 and its IPv4-mapped IPv6 spelling in the same throttle bucket.
  const canonical = new SocketAddress({ address, family: 'ipv6' }).address;
  return canonical.replace(/^::ffff:(?=\d+\.)/, '');
}

// Only the immediate peer may be a proxy, even if an earlier entry in the
// forwarded chain also happens to match a trusted address.
export function proxyTrust(value?: string) {
  const configured = value?.trim();
  if (!configured || configured === '0' || configured === 'false') return false;
  const addresses = configured === '1' ? ['127.0.0.1', '::1'] : configured.split(',');
  const trusted = new Set(addresses.map((entry) => {
    const ip = normalizeIp(entry.trim());
    if (!ip) throw new Error('TRUST_PROXY 必须填写可信代理的 IP 地址，多个地址用逗号分隔');
    return ip;
  }));
  return (address: string, hop: number) => hop === 0 && trusted.has(normalizeIp(address) ?? '');
}

// Express resolves req.ip using the trust policy configured at startup.
// Never fall back to a raw forwarded header if the resolved value is malformed.
export function clientIp(request: { ip?: string; socket?: { remoteAddress?: string } }): string {
  return normalizeIp(request.ip) ?? normalizeIp(request.socket?.remoteAddress) ?? 'unknown';
}
