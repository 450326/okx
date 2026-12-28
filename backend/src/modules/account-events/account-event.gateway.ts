import {
  OnGatewayInit,
  OnGatewayConnection,
  OnGatewayDisconnect,
  WebSocketGateway,
  WebSocketServer,
} from '@nestjs/websockets';
import { secureNamespace, socketOptions } from '../../common/socket-security';
import { Namespace, Server, Socket } from 'socket.io';
import { AuthService } from '../auth/auth.service';

/**
 * 账户实时事件网关。
 * 只负责鉴权、房间隔离和广播；所有事件由领域服务产生后传入。
 */
@WebSocketGateway({ ...socketOptions, namespace: '/account' })
export class AccountEventGateway implements OnGatewayInit, OnGatewayConnection, OnGatewayDisconnect {
  @WebSocketServer()
  server: Server;

  constructor(private readonly auth: AuthService) {}

  afterInit(namespace: Namespace): void {
    secureNamespace(namespace, this.auth);
  }

  handleConnection(client: Socket): void {
    const { userId } = client.data;
    void client.join(`user:${userId}`);
    client.emit('ready', { userId, ts: Date.now() });
  }

  handleDisconnect(_client: Socket): void {
    // Socket.IO 自动清理 room 成员。
  }

  emitToUser(userId: string, event: string, payload: unknown): void {
    if (!this.server) return;
    this.server.to(`user:${userId}`).emit(event, {
      type: event,
      payload,
      ts: Date.now(),
    });
  }
}
