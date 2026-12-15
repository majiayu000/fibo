// What the phone offers while an Agent waits on you and it is not an approval or a folder to
// trust (those have their own cards). Every wait gets a way forward: its options as buttons;
// else the terminal's last lines and the keys a terminal menu takes; else, when only the
// computer can do it (a browser page, a form), it says so. A wait the phone could not read
// used to leave 「等你回答」 and Esc alone, and the conversation stuck (2026-11-08).
import { type Choice, choices, questionText } from './parse';
import type { WaitKind } from '../remote/hub';
import { tk, tr } from '../i18n';

export type WaitView = {
  /** What it asks, without its numbered options. */
  text: string;
  /** One button each; their number key answers. */
  options: Choice[];
  /** ↑ ↓ 回车 for a menu the phone could not read: the terminal lines show what they move. */
  keys: boolean;
  /** Only the computer can answer it: why, said where the buttons would be. */
  computer: string;
  /** Claude's menu to start on a plan: its two starts as buttons, its 3 for what to change. */
  plan?: boolean;
};

/**
 * The plan menu's starts, safest first: 2 asks before each edit, 1 switches the session to
 * auto mode. As an approval, 允许 pressed 1 and handed the session over (v0.1.6 walk). Only
 * a host that read option 1 as auto mode says `plan`; when option 1 switches to bypass
 * permissions the host says `plan_manual`, hiding option 1 and keeping safe option 2 + 3.
 * Older phones treat `plan_manual` as an unknown kind and fall back safely to ↑ ↓ Enter.
 */
const PLAN: [string, string][] = [
  ['2', tk('开始（改动逐个问我）')],
  ['1', tk('开始并切 auto')],
];

const PLAN_MANUAL: [string, string][] = [
  ['2', tk('开始（改动逐个问我）')],
];

/** Waits only the computer can finish, by the words the host gives them (reasons.json). */
const COMPUTER: [RegExp, string][] = [
  [/^MCP 请求在浏览器中完成/, tk('要在电脑的浏览器里完成，手机上做不了')],
  [/^MCP 表单等待填写/, tk('这个表单要在电脑上填，手机上还填不了')],
];

export function waitView(waiting: string | null | undefined, waitKind?: WaitKind | null): WaitView | null {
  if (!waiting) return null;
  if (waitKind === 'plan' || waitKind === 'plan_manual') {
    const items = waitKind === 'plan' ? PLAN : PLAN_MANUAL;
    const options = items.map(([key, label]) => ({ key, label: tr(label) }));
    return { text: waiting.trim(), options, keys: false, computer: '', plan: true };
  }
  const options = choices(waiting);
  const text = (options.length ? questionText(waiting) : waiting.trim()) || tr('它在问你，点「看终端」看问的是什么');
  const found =
    waitKind === 'browser'
      ? tk('要在电脑的浏览器里完成，手机上做不了')
      : waitKind === 'form'
        ? tk('这个表单要在电脑上填，手机上还填不了')
        : waitKind
          ? undefined
          : COMPUTER.find(([r]) => r.test(waiting))?.[1];
  const computer = found ? tr(found) : '';
  return { text, options, keys: !options.length && !computer, computer };
}

/**
 * The number key of Claude's own last option under a question, 「Type something else」: it
 * opens a text field in the menu, and what is typed there and Enter is the answer (tried on
 * 2.1.340). The card carries only the tool's options, so the phone had no way to write one
 * (2026-12-08 walk). Not for a menu read off the screen, which lists that option itself.
 */
export function otherKey(view: WaitView | null, agent: string | null | undefined): string | null {
  // The plan menu's 3, 「Tell Claude what to change」, takes words the same way.
  if (view?.plan) return '3';
  if (agent !== 'claude' || !view || !view.options.length || view.options.length >= 9) return null;
  if (view.options.some((o) => /^type something/i.test(o.label))) return null;
  return String(view.options.length + 1);
}

/** Words that may run past the panel's six lines: more than six of them, or a long one that wraps
 *  (about 40 characters a line on a phone). A guess either way costs one extra button at most. */
export function longWait(text: string): boolean {
  const lines = text.split('\n');
  return lines.length > 6 || lines.reduce((n, l) => n + Math.max(1, Math.ceil(l.length / 40)), 0) > 6;
}

/** Waits whose answer is words: what is typed is the reply. */
const FREE = /^(?:Agent 等待你的输入|等待你的输入|等待你处理|子 Agent)/;

/**
 * Text typed while a menu is open lands in the menu, and its Enter picks whatever is
 * highlighted. So the first send says so and keeps the text; the same text sent again goes,
 * since a question may well want words and the phone cannot always tell.
 */
export function sendBlocked(
  view: WaitView | null,
  waiting: string | null | undefined,
  again: boolean,
  waitKind?: WaitKind | null,
): string {
  if (!view || view.computer) return '';
  if (waitKind === 'free_input' || (!waitKind && waiting && FREE.test(waiting))) return '';
  if (again && !view.options.length) return '';
  return view.options.length
    ? tr('它在等你从上面的选项里选一个；想说别的，先按 Esc 关掉选择框')
    : tr('它开着一个选择框，这段话会落进框里、回车会选中当前那一项。确定要发，再点一次发送');
}

/**
 * Whether what stopped a send still stands: an approval open, or a wait whose box would take
 * the words. Once it is gone, the line that said why goes with it.
 */
export function stillBlocks(
  approval: boolean,
  view: WaitView | null,
  waiting: string | null | undefined,
  waitKind?: WaitKind | null,
): boolean {
  return approval || !!sendBlocked(view, waiting, false, waitKind);
}

/**
 * An Agent started but no conversation yet: it may be showing a menu of its own first (an
 * update offer, a login choice), which no log or hook reports. The terminal and its keys.
 */
export const starting = (): WaitView => ({ text: tr('Agent 还没开始对话；它要是在终端里问你什么，在这里答'), options: [], keys: true, computer: '' });
