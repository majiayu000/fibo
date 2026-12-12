// What a tap does when it changes something on the computer, with the one check this phone
// adds first: a second confirmation for dangerous commands. The computer checks permissions
// itself. No fingerprint or face check: docs/decisions/2026-11-28-phone-no-lock.md.
import { Alert, Platform } from 'react-native';
import { tr } from './i18n';
import { type Card, getMachine, refresh, write } from './remote/hub';
import { type ControlTarget, controlRemote, writeAgentControl } from './remote/agentControl';
import { type Outcome, type SessionOutcome, SNOOZE, outcomeUndo, sessionOutcome } from './remote/outcome';
import { readSettings } from './store/settings';
import { FULL_CONFIRM, type ModeKind, type ModeOption } from './ui/modes';
import { oops } from './ui/oops';
import { type Ask, asksTwice } from './ui/parse';
import { toBase64 } from './ui/adts';
import { utf8 } from './remote/bytes';

export { oops };

/** Yes or no from the person, as a system dialog. */
export function confirm(title: string, detail: string, ok: string, destructive = false): Promise<boolean> {
  if (Platform.OS === 'web') return Promise.resolve(!!globalThis.confirm?.(`${title}\n${detail}`));
  return new Promise((done) =>
    Alert.alert(title, detail, [
      { text: tr('取消'), style: 'cancel', onPress: () => done(false) },
      { text: ok, style: destructive ? 'destructive' : 'default', onPress: () => done(true) },
    ]),
  );
}

// All approval entry points share this lock, including taps before React redraws.
const answering = new Set<string>();
async function answerOnce(machine: string, terminal: string, run: () => Promise<boolean | void>) {
  const key = JSON.stringify([machine, terminal]);
  if (answering.has(key)) return false;
  answering.add(key);
  try {
    return await run();
  } finally {
    answering.delete(key);
  }
}

function answerFields(card: Card, ask: Ask) {
  const { id, session, turn = '', approval } = card;
  if (!session) throw new Error(tr('审批所属的对话已变，请重新打开审批'));
  return {
    terminal: id, session, turn, question: approval,
    ...(ask.known ? { subject: ask.subject, detail: ask.detail } : {}),
  };
}

/**
 * Allows the approval `card` shows. `ask` is what it asks about, for the second
 * confirmation; the machine refuses if the screen has moved on to another. `always` picks
 * the menu's "don't ask again" option, the one `ask.always` words: refused if it has changed.
 */
export async function approve(machine: string, card: Card, ask: Ask, always = false): Promise<boolean> {
  const shown = answerFields(card, ask);
  return allow(machine, card.id, ask, always, async () => {
    await write(machine, 'answer', {
      ...shown,
      allow: true,
      ...(always ? { always: true, always_label: ask.always } : {}),
    }, { capability: 'approvalscope' });
  });
}

/** Foreground review has its own single-use, host-checked write. It still shares the
 * card's lock and danger confirmation, and never falls through to an ordinary answer. */
export function approveNotification(machine: string, terminal: string, ask: Ask, once: () => Promise<void>) {
  return allow(machine, terminal, ask, false, once);
}

async function allow(machine: string, terminal: string, ask: Ask, always: boolean, send: () => Promise<void>) {
  const done = await answerOnce(machine, terminal, async () => {
    if ((await readSettings()).confirmDanger && asksTwice(ask)) {
      const what = ask.known ? ask.subject : tr('电脑没读出它要做什么，打开终端看一眼更稳妥。');
      const sure = await confirm(tr('确定允许？'), always ? `${what}\n\n${ask.always}` : what, tr('允许'));
      if (!sure) return false;
    }
    await send();
    setTimeout(() => refresh(machine), 300);
    return true;
  });
  return done === true;
}

/** Refuses it, then sends feedback only after the original conversation leaves its menu. */
export async function deny(machine: string, card: Card, ask: Ask, feedback?: string): Promise<boolean> {
  const shown = answerFields(card, ask);
  const target = { id: shown.terminal, session: shown.session };
  return answerOnce(machine, card.id, async () => {
    await write(machine, 'answer', { ...shown, allow: false }, { capability: 'approvalscope' });
    setTimeout(() => refresh(machine), 300);
    if (!feedback) return true;
    // Keep the shared lock through the acknowledgement, menu exit, and feedback delivery.
    const until = Date.now() + 5000;
    while (Date.now() < until) {
      await refresh(machine);
      const m = getMachine(machine);
      const current = m?.cards.find((c) => c.id === target.id);
      if (m?.status !== 'online' || !current || !target.session || current.session !== target.session) {
        throw new Error(tr('原对话已离开这个终端，说明未发送'));
      }
      if (!current.approval && !current.trust) {
        await sendToConversation(machine, target, feedback);
        return true;
      }
      await new Promise((resolve) => setTimeout(resolve, 150));
    }
    throw new Error(tr('审批框还没有退出，说明未发送；请稍后在对话里发送'));
  }).then((done) => done === true);
}

/** Says whether to trust the folder a card asks about; the machine presses the keys. */
export async function answerTrust(machine: string, card: Card, trust: boolean) {
  const folder = card.trust?.folder;
  if (!folder) return;
  return answerOnce(machine, card.id, async () => {
    await write(machine, 'trust', { terminal: card.id, folder, trust });
    setTimeout(() => refresh(machine), 300);
  });
}

/** Updates the Agent now or skips it this time; the machine presses the key while it still asks. */
export async function answerUpdate(machine: string, card: Card, update: boolean) {
  if (!card.update) return;
  return answerOnce(machine, card.id, async () => {
    await write(machine, 'update', { terminal: card.id, update });
    setTimeout(() => refresh(machine), 300);
  });
}

/**
 * Picks a model or permission mode the computer offered; it presses the keys and says what the CLI
 * shows then. The one that stops asking goes through a second confirmation first, and
 * only then carries `allow_full`, without which the computer refuses it. False: the person said no.
 */
export async function switchMode(machine: string, terminal: string, target: ControlTarget, kind: ModeKind, option: ModeOption): Promise<boolean> {
  if (!controlRemote(machine)) {
    throw new Error(tr('手机和电脑的 Fibo 协议不一致，请把两端更新到同一版本'));
  }
  if (option.full) {
    if (!(await confirm(FULL_CONFIRM.title, FULL_CONFIRM.detail, FULL_CONFIRM.ok, true))) return false;
  }
  await writeAgentControl(machine, 'setmode', { terminal, ...target, kind, choice: option.key, ...(option.full ? { allow_full: true } : {}) });
  setTimeout(() => refresh(machine), 200);
  return true;
}

/** Feedback belongs to the conversation shown when the action started, even after a reconnect. */
export function sendToConversation(machine: string, card: Pick<Card, 'id' | 'session'>, text: string) {
  return write(machine, 'send', { terminal: card.id, session: card.session ?? '', text, enter: true });
}

/**
 * Answers a question in words through its menu's 「Type something else」: its number opens the
 * field, the words go in, Enter answers. Each step waits for the menu to redraw, as typing would.
 */
export async function answerOther(machine: string, terminal: string, key: string, words: string) {
  const step = () => new Promise((r) => setTimeout(r, 300));
  await write(machine, 'keys', { terminal, keys: [key] });
  await step();
  await write(machine, 'input', { terminal, data: toBase64(utf8(words.replace(/\s*\n\s*/g, ' ').trim())) });
  await step();
  await write(machine, 'keys', { terminal, keys: ['enter'] });
}

/** Writes against the card shown by the phone and returns the outcome that undo restores. */
export async function settle(machine: string, card: Card, outcome: SessionOutcome) {
  const fields = sessionOutcome(card, outcome);
  try {
    const receipt = await write<{ version?: unknown; current?: Outcome }>(machine, 'outcome', fields);
    const undo = outcomeUndo(fields.seen, receipt);
    const after: Outcome | undefined = outcome === SNOOZE ? receipt.current : outcome;
    return undo && after ? { ...undo, after } : null;
  } finally {
    setTimeout(() => refresh(machine), 200);
  }
}

/** 先不管 a space on the computer, or take it back (`spacequiet`); the list then says so. */
export async function setSpaceQuiet(machine: string, space: string, quiet: boolean) {
  await write(machine, 'spacequiet', { space, quiet });
  setTimeout(() => refresh(machine), 200);
}
