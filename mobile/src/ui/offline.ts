// What the chat says above the messages while its computer cannot be reached.
import type { Machine } from '../remote/hub';
import { tr } from '../i18n';

export function offlineWords(m: Machine | undefined, answering: boolean, fromCache: boolean): string {
  if (answering) return tr('电脑没连上，答案会留在输入框。重连后请核对题目再提交。');
  if (m?.status === 'connecting') return tr('正在连接…');
  const why = m?.error ?? tr('电脑没连上');
  return fromCache ? tr('{why}；下面是上次连上时看到的，现在写的话会在重连后发送', { why }) : tr('{why}；现在写的话会在重连后发送', { why });
}
