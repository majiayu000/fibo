// What the phone offers while an Agent waits on you and it is not an approval or a folder to
// trust (those have their own cards). Every wait gets a way forward: its options as buttons;
// else the terminal's last lines and the keys a terminal menu takes; else, when only the
// computer can do it (a browser page, a form), it says so. A wait the phone could not read
// used to leave 「等你回答」 and Esc alone, and the conversation stuck (2026-11-08).
import { type Choice, choices, questionText } from './parse';
import type { Card, WaitKind } from '../remote/hub';
import { HEARTBEAT_MS } from '../remote/client';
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
  /** Claude's menu to start on a plan: only starts verified by the host. */
  plan?: boolean;
  /** The prompt is folded. Esc would interrupt the ongoing task. */
  queued?: boolean;
  /** The composer answers the displayed question and must never queue its text as chat. */
  question?: boolean;
  /** So does it here, beside options that a number key answers (Claude's own-answer row). */
  own?: boolean;
};

/**
 * The plan menu's starts, safest first: 2 asks before each edit, 1 switches the session to
 * auto mode. As an approval, 允许 pressed 1 and handed the session over (v0.1.6 walk). Only
 * a host that read option 1 as auto mode says `plan`; when option 1 switches to bypass
 * permissions the host says `plan_manual`, hiding option 1 and keeping only safe option 2.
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

/** `waitView` with what else the card says of the question: its options' notes, its own row. */
export function cardWait(card: Pick<Card, 'choice_notes' | 'own_answer'> | undefined, waiting: string | null | undefined, waitKind?: WaitKind | null): WaitView | null {
  const view = waitView(waiting, waitKind);
  if (!view?.options.length || (waitKind !== 'choices' && waitKind !== 'question')) return view;
  const notes = card?.choice_notes ?? [];
  const options = view.options.map((o) => {
    const note = notes[Number(o.key) - 1];
    return note ? { ...o, note } : o;
  });
  return { ...view, options, ...(card?.own_answer && waitKind === 'choices' ? { own: true } : {}) };
}

export function waitView(waiting: string | null | undefined, waitKind?: WaitKind | null): WaitView | null {
  if (!waiting) return null;
  if (waitKind === 'queued_question') {
    return {
      text: waiting, options: [{ key: 'shift-left', label: tr('展开问题') }],
      keys: false, computer: '', queued: true,
    };
  }
  if (waitKind === 'question') {
    const [text, ...rows] = waiting.split('\n');
    return { text, options: choices(rows.join('\n'), 1), keys: false, computer: '', question: true };
  }
  if (waitKind === 'plan' || waitKind === 'plan_manual') {
    const items = waitKind === 'plan' ? PLAN : PLAN_MANUAL;
    const options = items.map(([key, label]) => ({ key, label: tr(label) }));
    return { text: waiting.trim(), options, keys: false, computer: '', plan: true };
  }
  // remote_cards::asked puts the question on line one, even if it starts with “2)”.
  const firstBreak = waitKind === 'choices' ? waiting.indexOf('\n') : -1;
  const options = choices(firstBreak < 0 ? waiting : waiting.slice(firstBreak + 1));
  let text = waiting.trim();
  if (options.length) text = firstBreak < 0 ? questionText(waiting) : waiting.slice(0, firstBreak).trim();
  text ||= tr('它在问你，点「看终端」看问的是什么');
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
  if (view.queued || view.question || view.own) return '';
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
  // Only a deliberate tap can send alongside a follow-up. Never turn an
  // offline message into an answer or flush the outbox over a question.
  return approval || !!view?.queued || !!view?.question || !!view?.own || !!sendBlocked(view, waiting, false, waitKind);
}

/**
 * An Agent started but no conversation yet: it may be showing a menu of its own first (an
 * update offer, a login choice), which no log or hook reports. Or it works on and its
 * conversation cannot be read: `note` says so. Only a preview is safe.
 */
export function starting(card: Card): WaitView | null {
  if (card.session || card.trust || card.update || card.hooks || card.approval) return null;
  if (card.phase !== 'waiting' && !(card.phase === 'shell' && card.agent)) return null;
  // The computer knows this one and says why its words cannot be read: it may well be working.
  if (card.phase !== 'waiting' && card.note) {
    return { text: card.note, options: [], keys: false, computer: card.note_why || tr('手机上看不到它说了什么，可以先看终端') };
  }
  return {
    text: card.phase === 'waiting' ? tr('尚未识别对话，暂时不能发送') : tr('Agent 还没开始对话'),
    options: [], keys: false, computer: tr('可以先看终端，有问题请在电脑上处理'),
  };
}

/**
 * What stands where the buttons would be while there are none. The question comes from the
 * Agent's log or hook, its buttons from the screen once that has been still for a second. The
 * computer says when they are ready (`answerable`); one from before 0.1.12 does not, and the
 * phone finds them at its next heartbeat. Until then it is still reading, and saying it could
 * not sent people to the computer for nothing (2026-12-23 and 2026-12-29 walks).
 */
export const MENU_READ_MS = HEARTBEAT_MS + 2_000;
export function noKeysLine(reading: boolean, late: boolean): string {
  return reading && !late ? tr('正在读取电脑上的选项…') : tr('手机无法确认这次按键，请在电脑上处理');
}
