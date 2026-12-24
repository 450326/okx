import { BadRequestException, HttpException, HttpStatus, Injectable, ServiceUnavailableException } from '@nestjs/common';
import { createTransport } from 'nodemailer';

@Injectable()
export class EmailService {
  private readonly cooldown = new Map<string, number>();

  isDevExposeTokens(): boolean {
    return process.env.AUTH_EXPOSE_DEV_TOKENS === 'true' && process.env.NODE_ENV !== 'production';
  }

  configured(): boolean {
    return Boolean(process.env.SMTP_HOST?.trim() || this.isDevExposeTokens());
  }

  requireDelivery(): void {
    if (this.isDevExposeTokens() && !process.env.SMTP_HOST?.trim()) return;
    const port = Number(process.env.SMTP_PORT || 465);
    if (!process.env.SMTP_HOST?.trim() || !process.env.SMTP_FROM?.trim() ||
        !process.env.SMTP_USER || !process.env.SMTP_PASS ||
        !Number.isInteger(port) || port < 1 || port > 65535) {
      throw new ServiceUnavailableException('邮件服务暂不可用');
    }
  }

  async sendVerification(email: string, token: string): Promise<void> {
    await this.send(email, '验证邮箱', token, '24 小时');
  }

  async sendPasswordReset(email: string, token: string): Promise<void> {
    await this.send(email, '重置密码', token, '30 分钟');
  }

  private async send(email: string, purpose: string, token: string, lifetime: string): Promise<void> {
    this.requireDelivery();
    if (!/^[^\s,;<>@"\\]+@[^\s,;<>@"\\]+$/u.test(email) || email.length > 254) {
      throw new BadRequestException('请填写有效邮箱');
    }
    const host = process.env.SMTP_HOST?.trim();
    if (!host && this.isDevExposeTokens()) return;
    const port = Number(process.env.SMTP_PORT || 465);
    const from = process.env.SMTP_FROM?.trim();
    const user = process.env.SMTP_USER;
    const pass = process.env.SMTP_PASS;
    const now = Date.now();
    const key = purpose + email.toLowerCase();
    for (const [address, until] of this.cooldown) {
      if (until <= now) this.cooldown.delete(address);
    }
    if (this.cooldown.has(key) || this.cooldown.size >= 100) {
      throw new HttpException('请稍后再试', HttpStatus.TOO_MANY_REQUESTS);
    }
    this.cooldown.set(key, now + 60_000);
    const transport = createTransport({
      host, port, secure: port === 465, requireTLS: true,
      auth: { user: user!, pass: pass! },
      connectionTimeout: 4000, greetingTimeout: 4000, socketTimeout: 8000,
      disableFileAccess: true, disableUrlAccess: true,
    });
    try {
      const sent = await transport.sendMail({
        from: from!,
        to: { address: email, name: '' },
        subject: 'OKX Native · ' + purpose,
        text: '请在客户端的「' + purpose + '」中输入以下令牌，有效期为 ' + lifetime + '。\n\n' +
          token + '\n\n如果你没有发起这项操作，请忽略本邮件。请勿向他人转发令牌。',
      });
      if (!sent.accepted.length) throw new Error('Mail not accepted');
    } catch {
      // SMTP diagnostics can include recipient addresses and message contents.
      throw new ServiceUnavailableException('邮件服务暂不可用');
    } finally {
      transport.close();
    }
  }
}
