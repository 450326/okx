import { Transform } from 'class-transformer';
import { IsEmail, IsString, Length, Matches, MaxLength, ValidateIf } from 'class-validator';

export class EmailDto {
  @Transform(({ value }) => typeof value === 'string' ? value.trim() : value)
  @IsEmail({}, { message: '邮箱格式不正确' })
  @MaxLength(254)
  email: string;
}

export class RegisterDto extends EmailDto {
  @IsString() @Length(12, 256, { message: '新密码应为 12 到 256 个字符' }) password: string;
  @ValidateIf((_, value) => value !== undefined) @IsString() @Length(1, 80) nickname?: string;
}

export class LoginDto extends EmailDto {
  // Existing passwords remain valid until the user chooses a new one.
  @IsString() @Length(1, 4096) password: string;
}

export class VerificationDto {
  @IsString() @Length(1, 512) token: string;
}

export class ResetPasswordDto extends VerificationDto {
  @IsString() @Length(12, 256, { message: '新密码应为 12 到 256 个字符' }) password: string;
}

export class FactorDto {
  @IsString() @Matches(/^\d{6}$/, { message: '请输入六位验证码' }) code: string;
}

export class ChallengeDto extends FactorDto {
  @IsString() @Length(1, 4096) challengeToken: string;
}

export class RefreshDto {
  @IsString() @Length(1, 512) refreshToken: string;
}

export class LogoutDto {
  @ValidateIf((_, value) => value !== undefined) @IsString() @Length(1, 512) refreshToken?: string;
}
