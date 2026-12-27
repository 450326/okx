import type { IncomingMessage } from 'node:http';
import type { Namespace } from 'socket.io';
import type { AuthService } from '../modules/auth/auth.service';
import { allowedOrigin } from './origins';

// Engine.IO shares one transport between namespaces. Check WebSocket upgrades
// as well as browser polling, even when the socket has no CORS preflight.
export const socketOptions = {
  cors: {
    origin(origin: string | undefined, done: (error: Error | null, allow: boolean) => void) {
      done(null, allowedOrigin(origin));
    },
    credentials: false,
  },
  allowRequest(req: IncomingMessage, done: (error: string | null, allow: boolean) => void) {
    const query = new URLSearchParams((req.url ?? '').split('?')[1]);
    const allow = allowedOrigin(req.headers.origin) && !query.has('token');
    done(allow ? null : '连接未授权', allow);
  },
};

export function secureNamespace(namespace: Namespace, auth: AuthService, requireUser = true): void {
  namespace.use((client, next) => {
    const { headers, query, auth: credentials } = client.handshake;
    if (!allowedOrigin(headers.origin) || Object.prototype.hasOwnProperty.call(query, 'token')) {
      return next(new Error('连接未授权'));
    }
    const token = credentials && Object.prototype.hasOwnProperty.call(credentials, 'token')
      ? credentials.token
      : headers.authorization;
    if (token === undefined && !requireUser) return next();
    if (typeof token !== 'string' || !token.trim()) return next(new Error('请先登录'));
    try {
      const user = auth.verifyAccessToken(token);
      client.data.user = user;
      client.data.userId = user.id;
    } catch {
      return next(new Error('登录已失效，请重新登录'));
    }
    next();
  });
}
