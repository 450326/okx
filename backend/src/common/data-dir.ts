import * as path from 'node:path';

// 桌面程序把可写数据放在用户目录。开发和独立部署沿用 backend/data。
export const DATA_DIR = process.env.OKX_DATA_DIR
  ? path.resolve(process.env.OKX_DATA_DIR)
  : path.resolve(__dirname, '../../data');
