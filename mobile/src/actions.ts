// What a tap does when it changes something on the computer, with the one check this phone
// adds first: a second confirmation for dangerous commands. The computer checks permissions
// itself. No fingerprint or face check: docs/decisions/2026-11-28-phone-no-lock.md.
import { Alert, Platform } from 'react-native';
import { tr } from './i18n';
import { type Card, type Machine, getMachine, refresh, supports, write } from './remote/hub';
import { type ControlTarget, approvalScope, controlRemote, writeAgentControl } from './remote/agentControl';
import { type Outcome, type SessionOutcome, SNOOZE, outcomeUndo, sessionOutcome } from './remote/outcome';
import { keepChatDraft, restoreDraft } from './store/chatDraft';
import { readSettings } from './store/settings';
import { FULL_CONFIRM, type ModeKind, type ModeOption } from './ui/modes';
import { oops } from './ui/oops';
import { type Ask, asksTwice } from './ui/parse';
import { offersComplete } from './ui/status';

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

/** The source of the card, before any confirmation or reconnect. */
function answerTarget(card: Card, ask: Ask) {
  const { id: terminal, approval } = card;
  const [session, turn, wait] = approvalScope(card);
  const { device, instance } = ask;
  if (!session || !approval || !device || !instance || wait !== instance) return;
  return {
    device, terminal, session, turn, question: { text: approval, instance },
    subject: ask.known ? ask.subject : '', detail: ask.detail,
  };
}

function answerFields(card: Card, ask: Ask) {
  const shown = answerTarget(card, ask);
  if (!shown) throw new Error(tr('审批所属的对话已变，请重新打开审批'));
  return shown;
}

function stillAsking(m: Machine | undefined, shown: ReturnType<typeof answerTarget>) {
  if (!shown || !m || m.link.device !== shown.device || !supports(m, 'approvalscope') || !supports(m, 'answer')) return false;
  const current = m.cards.find((c) => c.id === shown.terminal);
  const [session, turn, instance] = approvalScope(current);
  const { question, turn: expected } = shown;
  return session === shown.session && turn === expected && current?.approval === question.text && instance === question.instance;
}

export function canAnswer(m: Machine | undefined, card: Card, ask: Ask) {
  return stillAsking(m, answerTarget(card, ask));
}

/** Recheck the same card after the system dialog. The host checks the live
 * provider request or menu at the point of delivery. */
function answerCard(machine: string, shown: ReturnType<typeof answerFields>, allow: boolean, always?: string) {
  const { device, ...fields } = shown;
  if (!stillAsking(getMachine(machine), shown)) {
    throw new Error(tr('审批已变化，未回答，请重新查看'));
  }
  return write(machine, 'answer', {
    ...fields, allow, ...(always !== undefined ? { always: true, always_label: always } : {}),
  }, { device, capability: 'approvalscope' });
}

/**
 * Allows the approval `card` shows. `ask` is what it asks about, for the second
 * confirmation; the machine refuses if the screen has moved on to another. `always` picks
 * the menu's "don't ask again" option, the one `ask.always` words: refused if it has changed.
 */
export async function approve(machine: string, card: Card, ask: Ask, always = false): Promise<boolean> {
  const shown = answerFields(card, ask);
  const label = always ? ask.always : undefined;
  return allow(machine, card.id, ask, always, async () => {
    await answerCard(machine, shown, true, label);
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

function keepExplanation(machine: string, shown: ReturnType<typeof answerFields>, text: string, denied: boolean) {
  const { device, terminal, session } = shown;
  if (getMachine(machine)?.link.device !== device) {
    throw new Error(denied
      ? tr('审批已拒绝，配对已变化，请复制说明后再关闭')
      : tr('配对已变化，说明没有保存，请复制后再关闭'));
  }
  keepChatDraft({ machine, device, terminal, session }, (current) => restoreDraft(current, { text, pictures: [] }));
}

/** Only an explicit later send can deliver the explanation to the terminal. */
export function saveExplanation(machine: string, card: Card, ask: Ask, text: string) {
  keepExplanation(machine, answerFields(card, ask), text, false);
}

export async function deny(machine: string, card: Card, ask: Ask, feedback?: string): Promise<boolean> {
  return answerOnce(machine, card.id, async () => {
    const shown = answerFields(card, ask);
    await answerCard(machine, shown, false);
    setTimeout(() => refresh(machine), 300);
    if (feedback) keepExplanation(machine, shown, feedback, true);
    return true;
  }).then((done) => done === true);
}

/** An answer belongs only to the exact wait that supplied the prompt. */
export async function pressWaitKey(machine: string, device: string | undefined, card: Card, input: string | { answer: string }) {
  const m = getMachine(machine);
  const terminal = card.id;
  const [session, turn, instance] = approvalScope(card);
  const current = m?.cards.find((c) => c.id === terminal);
  const [liveSession, liveTurn, liveWait] = approvalScope(current);
  if (!device || m?.link.device !== device || !supports(m, 'keys') || !current
    || liveSession !== session || liveTurn !== turn || current.phase !== card.phase
    || current.trust || current.update || current.approval || liveWait !== instance
    || !session || !instance || card.phase !== 'waiting'
    || (typeof input !== 'string' && (card.wait_kind !== 'question' || current.wait_kind !== 'question'))) {
    throw new Error(tr('问题已变化，未按键，请重新查看'));
  }
  const keys = { session, turn, instance, ...(typeof input === 'string' ? { key: input } : input) };
  await write(machine, 'keys', { terminal, keys }, { device, capability: 'keys' });
  setTimeout(() => refresh(machine), 300);
}

/** Folder trust and the update picker can precede the very first conversation. */
export function answerFirst(machine: string, card: Card, op: 'trust' | 'update', accept: boolean, device: string | undefined) {
  return answerOnce(machine, card.id, async () => {
    const m = getMachine(machine);
    const { id: terminal, wait_instance: instance } = card;
    const current = m?.cards.find(c => c.id === terminal);
    const folder = card.trust?.folder;
    if (!device || !instance || !m || m.link.device !== device || !supports(m, op)
      || current?.wait_instance !== instance || !card[op] || current[op]?.question !== card[op].question
      || (op === 'trust' ? !folder || current.trust?.folder !== folder : current.trust || current.session)) {
      throw new Error(tr('问题已变化，未按键，请重新查看'));
    }
    await write(machine, op, {
      terminal, ...(op === 'trust' ? { folder } : {}), [op]: { accept, instance },
    }, { device, capability: op });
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

export function canSettle(m: Machine, c: Card) {
  return supports(m, 'outcome') && !!c.session && c.outcome_seen != null && !!c.outcome_version;
}

/** Whether you may call it done or put it off: where a pane on the computer offers 标记完成
 * (`offersComplete`), and never over a live prompt, even while the list is catching up. */
export function canMarkDone(m: Machine, c: Card) {
  return canSettle(m, c) && offersComplete(c) && c.phase === 'idle'
    && !c.approval && !c.trust && !c.update && c.outcome_seen !== 'Completed' && c.outcome_seen !== 'Abandoned';
}

/** Both the decision and its undo belong to the pairing that showed the card. */
export async function settle(m: Machine, card: Card, outcome: SessionOutcome) {
  const fields = sessionOutcome(card, outcome);
  try {
    const receipt = await write<{ version?: unknown; current?: Outcome }>(m.id, 'outcome', fields, { device: m.link.device, capability: 'outcome' });
    const undo = outcomeUndo(fields.seen, receipt);
    const after: Outcome | undefined = outcome === SNOOZE ? receipt.current : outcome;
    return undo && after ? { ...undo, after } : null;
  } finally {
    await refresh(m.id);
  }
}

/** 先不管 a space on the computer, or take it back (`spacequiet`); the list then says so. */
export async function setSpaceQuiet(machine: string, space: string, quiet: boolean) {
  await write(machine, 'spacequiet', { space, quiet });
  setTimeout(() => refresh(machine), 200);
}
