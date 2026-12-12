import { tk, tr } from '../i18n';
import type { Status } from './registration';

const WORDS: Record<Status, string> = {
  off: tk('未开启'),
  build: tk('当前安装包未配置推送，请使用支持推送的手机版。'),
  permission: tk('没有通知权限，请在系统设置中允许 Fibo 发送通知。'),
  token: tk('没有取得推送令牌，请检查网络和安装包配置。'),
  offline: tk('电脑离线，连上后再同步'),
  unsupported: tk('需要支持推送的电脑端和加密中继'),
  syncing: tk('正在登记提醒…'),
  registered: tk('已登记'),
  failed: tk('登记未确认，请检查连接后重试'),
  revoking: tk('关闭尚未同步，仍可能收到提醒'),
};

export const statusWords = (status: Status) => tr(WORDS[status]);
