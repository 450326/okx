import { Injectable, UnauthorizedException } from '@nestjs/common';
import { AsyncLocalStorage } from 'async_hooks';
import { AuthUser } from './auth.store';

@Injectable()
export class RequestContextService {
  private readonly storage = new AsyncLocalStorage<AuthUser | null>();

  enter(user: AuthUser | null): void {
    this.storage.enterWith(user);
  }

  current(): AuthUser | null {
    return this.storage.getStore() || null;
  }

  userId(): string {
    const id = this.current()?.id;
    if (!id) throw new UnauthorizedException('请先登录');
    return id;
  }

  isSuper(): boolean {
    return Boolean(this.storage.getStore()?.isSuper);
  }

  isGuest(): boolean {
    return Boolean(this.storage.getStore()?.isGuest);
  }
}
