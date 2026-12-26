// How a conversation's state reads and what colour it takes. The host decides the state
// (`status::of` on the desktop, `status` and `status_label` on each card) and spells it;
// a phone only pairs with hosts new enough to send both.
import type { Card, Machine } from '../remote/hub';
import type { Shown } from './others';
import { hostWords, tr } from '../i18n';
import type { Theme } from './theme';

export function statusKey(c: Card): string {
  if (c.approval) return 'approval';
  return c.status ?? 'shell';
}

/** `Status::offers_complete` on the computer: done is yours to say of anything but a turn under
 *  way, one asking you, and one already closed. A state this phone does not know is none of
 *  those, as there; a card with no state offers nothing. */
export const offersComplete = (c: Pick<Card, 'status'>) =>
  !!c.status && !['running', 'waiting', 'closed'].includes(c.status);

export function statusWord(c: Card): string {
  if (c.approval) return tr('等你批准');
  if (c.launch) return hostWords(c.launch.label);
  if (c.status_label) return hostWords(c.status_label);
  return c.phase === 'shell' ? tr('终端') : '';
}

/** What a failed turn stopped on, in the computer's words; empty when it did not say. */
const stoppedOn = (c: Shown): string => (statusKey(c) === 'error' && c.other !== 'ended' && c.doing) || '';

/**
 * The state as one conversation shows it: 出错了 alone reads as broken, so what it stopped on
 * takes its place. Counts and groups keep `statusWord`, or each renewal time is its own group.
 */
export const stateLine = (c: Shown): string => stoppedOn(c) || statusWord(c);

export function statusColor(c: Shown, t: Theme): string {
  if (c.launch) return c.launch.state === 'failed' ? t.err : c.launch.state === 'late' ? t.wait : t.dim;
  // What an ended one asked nobody can answer any more.
  if (c.other === 'ended' && c.phase === 'waiting') return t.dim;
  switch (statusKey(c)) {
    case 'approval':
    case 'waiting':
      return t.wait;
    case 'error':
      return t.err;
    case 'running':
    case 'background':
      return t.run;
    case 'review':
      return t.ok;
    default:
      return t.dim;
  }
}

/** Inbox order: what needs you, then errors, what runs, the rest; newest first within. */
export function rank(c: Card): number {
  const k = statusKey(c);
  if (k === 'approval') return 0;
  // A first prompt can precede a session. Otherwise a host-excluded wait stays
  // reachable in the ordinary list, without pinning it or announcing it as urgent.
  if (c.trust || c.update || c.hooks) return 1;
  if (c.needs_you === false && (k === 'waiting' || k === 'error' || k === 'review')) return 5;
  if (k === 'waiting') return 1;
  if (k === 'error' || c.launch?.state === 'failed' || c.launch?.state === 'late') return 2;
  if (k === 'running' || k === 'background') return 3;
  if (k === 'review') return 4;
  return 5;
}

/** What a row's third line says after its branch: what it is doing now, else its Agent. What
 *  it stopped on is said by `stateLine` already. */
export const rowDetail = (c: Shown) =>
  c.launch ? (c.launch.prompt?.trim().split('\n')[0] || agentName(c.launch)) : (!stoppedOn(c) && c.doing) || agentName(c);

export const agentName = (source?: { agent?: string | null; agent_name?: string } | null) =>
  source?.agent_name || source?.agent || '';

/** A path with the home directory as `~`. */
export function tilde(path: string): string {
  return path.replace(/^\/(Users|home)\/[^/]+(?=\/|$)/, '~');
}

/** The last directory of a path. */
export function base(path: string): string {
  // Keep backslashes in POSIX names literal, and preserve a Windows drive root.
  if (/^(?:[a-z]:|\\\\\?\\[a-z]:)\\+$/i.test(path)) return path;
  const parts = /^(?:[a-z]:[\\/]|\\\\)/i.test(path) ? path.split(/[\\/]/) : path.split('/');
  return parts.filter(Boolean).pop() ?? path;
}

/** The space a conversation is listed under, by the name you see: one project on two computers is one space. */
export const spaceName = (m: Machine, c: Pick<Card, 'space' | 'cwd'>) => m.spaces[c.space] || base(c.cwd) || c.space;
