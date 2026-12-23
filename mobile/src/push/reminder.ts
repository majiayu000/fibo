// 稍后提醒 comes back in an hour on the computer. Whether this phone rings then depends on it
// being enrolled there and on what it accepts, so the words after a swipe say only what will
// happen. The same rule as the computer's (`Enrollment::accepts_reminder`).
import { tr } from '../i18n';
import type { Machine } from '../remote/types';
import type { Settings } from '../store/settings';
import type { Status } from './registration';

/** How long `DeferOneHour` puts a conversation off. */
const HOUR = 3600;

/** Any alert about a conversation that is yours to look at; an approval is a different question. */
export const wantsReminder = (notify: Settings['notify'] | undefined) => !!notify && (notify.waiting || notify.error || notify.done);

export function reminderRings(m: Machine, status: Status, notify: Settings['notify'], minute: number): boolean {
  return status === 'registered' && m.ops.includes('pushreminder') && wantsReminder(notify)
    && !(notify.quiet && (minute < 8 * 60 || minute >= 23 * 60));
}

/** `inTerminal`: the computer rings only for a conversation in a running terminal. */
export function deferredWords(m: Machine, status: Status, notify: Settings['notify'], inTerminal: boolean, now = Date.now()): string {
  const then = new Date(now + HOUR * 1000);
  return inTerminal && reminderRings(m, status, notify, then.getHours() * 60 + then.getMinutes())
    ? tr('一小时后再提醒你')
    : tr('先放一边，一小时后回到首页，不会响');
}
