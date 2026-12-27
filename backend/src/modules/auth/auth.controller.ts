import {
  RegisterDto, LoginDto, VerificationDto, EmailDto, ResetPasswordDto,
  FactorDto, ChallengeDto, RefreshDto, LogoutDto,
} from './auth.dto';
import { Body, Controller, Get, Post, Req } from '@nestjs/common';
import { ok } from '../../common/api-response';
import { clientIp } from '../../common/client-ip';
import { AuthService } from './auth.service';
import { Public } from './public.decorator';

@Controller('auth')
export class AuthController {
  constructor(private readonly auth: AuthService) {}

  @Public()
  @Post('register')
  async register(@Body() body: RegisterDto) {
    return ok(await this.auth.register(body.email, body.password, body.nickname));
  }

  @Public()
  @Post('login')
  async login(@Body() body: LoginDto, @Req() request: any) {
    return ok(await this.auth.login(body.email, body.password, clientIp(request)));
  }

  @Public()
  @Post('guest')
  async guest() {
    return ok(await this.auth.guest());
  }

  @Public()
  @Post('verify-email')
  async verifyEmail(@Body() body: VerificationDto) {
    return ok(await this.auth.verifyEmail(body.token));
  }

  @Post('resend-verification')
  async resendVerification(@Req() request: any) {
    return ok(await this.auth.resendVerification(request.user.id));
  }

  @Public()
  @Post('forgot-password')
  async forgotPassword(@Body() body: EmailDto) {
    return ok(await this.auth.forgotPassword(body.email));
  }

  @Public()
  @Post('reset-password')
  async resetPassword(@Body() body: ResetPasswordDto) {
    return ok(await this.auth.resetPassword(body.token, body.password));
  }

  @Post('2fa/setup')
  setupTotp(@Req() request: any) {
    return ok(this.auth.setupTotp(request.user.id));
  }

  @Post('2fa/enable')
  enableTotp(@Req() request: any, @Body() body: FactorDto) {
    return ok(this.auth.enableTotp(request.user.id, body.code, clientIp(request)));
  }

  @Post('2fa/disable')
  disableTotp(@Req() request: any, @Body() body: FactorDto) {
    return ok(this.auth.disableTotp(request.user.id, body.code, clientIp(request)));
  }

  @Public()
  @Post('2fa/verify')
  verifyTwoFactor(@Req() request: any, @Body() body: ChallengeDto) {
    return ok(this.auth.verifyTwoFactor(body.challengeToken, body.code, clientIp(request)));
  }

  @Public()
  @Post('refresh')
  refresh(@Body() body: RefreshDto) {
    return ok(this.auth.refresh(body.refreshToken));
  }

  @Post('logout')
  logout(@Req() request: any, @Body() body: LogoutDto) {
    this.auth.logout(body?.refreshToken, request.user.id);
    return ok({ loggedOut: true });
  }

  @Get('me')
  me(@Req() request: any) {
    return ok(this.auth.profile(request.user));
  }
}
