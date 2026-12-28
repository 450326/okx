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
import { AppNotification } from './notification.store';

@WebSocketGateway({ ...socketOptions, namespace: '/notifications' })
export class NotificationGateway implements OnGatewayInit, OnGatewayConnection, OnGatewayDisconnect {
  @WebSocketServer()
  server: Server;

  constructor(private readonly auth: AuthService) {}

  afterInit(namespace: Namespace): void {
    secureNamespace(namespace, this.auth);
  }

  handleConnection(client: Socket): void {
    const { userId } = client.data;
    void client.join(`user:${userId}`);
  }

  handleDisconnect(_client: Socket): void {
    // Socket.IO 自动清理房间成员。
  }

  emitToUser(userId: string, notification: AppNotification): void {
    if (!this.server) return;
    this.server.to(`user:${userId}`).emit('notification', notification);
  }
}
