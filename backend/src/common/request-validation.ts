import { ValidationPipe } from '@nestjs/common';

export function requestValidation(): ValidationPipe {
  return new ValidationPipe({
    whitelist: true,
    transform: true,
    forbidNonWhitelisted: true,
    validationError: { target: false, value: false },
  });
}
