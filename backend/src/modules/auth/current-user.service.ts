import { Injectable, UnauthorizedException } from '@nestjs/common';
import { AuthService } from './auth.service';
import { AuthUser } from './auth.store';

/**
 * 兼容能力矩阵等仍按 authorization 字符串取用户的内部调用。
 * 真正的 401 守卫在 AuthGuard；这里只负责解析已验证或待验证的 token。
 */
@Injectable()
export class CurrentUserService {
  constructor(private readonly auth: AuthService) {}

  resolve(authorization?: string): AuthUser {
    if (!authorization) throw new UnauthorizedException('请先登录');
    return this.auth.verifyAccessToken(authorization);
  }
}
