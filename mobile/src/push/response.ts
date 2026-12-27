// The notification is an untrusted hint. No URLs, terminal identifiers, commands or
// authorization come from Expo. Only this pairing can locate the notice over Noise.
import { hmac } from '@noble/hashes/hmac.js';
import { sha256 } from '@noble/hashes/sha2.js';
import { equalBytes } from '@noble/ciphers/utils.js';
import { unhex, utf8 } from '../remote/bytes';
import type { Card, Machine } from '../remote/types';
import type { Settings } from '../store/settings';
import { type Ask, askFrom } from '../ui/parse';
import { type Peer, pairing, supported } from './registration';
import { wantsReminder } from './reminder';

export const CATEGORY = 'fiboApproval';
export const ALLOW = 'fiboAllowOnce';
export type Tap = { notice: string; proof: string; action: 'open' | 'allow_once' };
type Kind = 'approval' | 'waiting' | 'error' | 'done';
const record = (x: unknown): x is Record<string, unknown> => !!x && typeof x === 'object' && !Array.isArray(x);
const id = (x: unknown): x is string => typeof x === 'string' && /^[a-f0-9]{32}$/.test(x);
const words = (x: unknown): x is string => typeof x === 'string' && x.trim() !== '';

export function parseTap(data: unknown, action: string, category: string | null, defaultAction: string): Tap | null {
  if (!record(data) || Object.keys(data).length !== 3 || data.fibo !== 1 || !id(data.notice)
    || typeof data.proof !== 'string' || !/^[a-f0-9]{64}$/.test(data.proof)) return null;
  if (action !== defaultAction && (action !== ALLOW || category !== CATEGORY)) return null;
  return { notice: data.notice, proof: data.proof, action: action === ALLOW ? 'allow_once' : 'open' };
}

export function matches(tap: Tap, m: Machine) {
  const expected = hmac(sha256, m.link.key, utf8('fibo push 1:' + tap.notice));
  return equalBytes(expected, unhex(tap.proof));
}

type Current = { machine: Machine; peer: Peer; settings: Settings };
export type ReadCurrent = () => Current | null;
type Target = { terminal: string; session: string; turn: string };
type Approval = { claim: string; instance: string; question: string; kind: 'read'; subject: string; detail: string; path: string };
type Event = Target & { kind: Kind; expires: number; reminder: boolean };

export type Review = {
  name: string;
  machine: string;
  card: Card;
  ask: Ask;
  path: string;
  expires: number;
  current: () => boolean;
  confirm: () => Promise<'sent' | 'expired' | 'uncertain'>;
};
type Opened = { chat: { machine: string; terminal: string } } | { review: Review };

export type ShownReview = { at: number; value: Review };

/** Closing a sheet and cancelling an in-flight open are separate decisions.
 * A late receipt belongs to its own sheet, never to the next notification. */
export function closeReview(
  sheet: ShownReview, visit: { current: number },
  show: (update: (current: ShownReview | null) => ShownReview | null) => void,
) {
  if (visit.current === sheet.at) visit.current++;
  show(current => current === sheet ? null : current);
}

function eventFrom(value: unknown, notice: string, device: string): Event | null {
  if (!record(value) || value.notice !== notice || value.device !== device) return null;
  const { kind, expires, terminal, session, turn } = value;
  if (kind !== 'approval' && kind !== 'waiting' && kind !== 'error' && kind !== 'done') return null;
  if (typeof expires !== 'number' || !Number.isSafeInteger(expires)
    || !words(terminal) || !words(session) || typeof turn !== 'string') return null;
  // A 稍后提醒 that ran out, rung whatever this kind's own switch says; hosts since 12-24.
  return { kind, expires, terminal, session, turn, reminder: value.reminder === true };
}

function approvalFrom(value: unknown): Approval | null {
  if (!record(value) || !record(value.approval)) return null;
  const { claim, instance, question, kind, subject, detail, path } = value.approval;
  // Only a single, fully resolved OpenCode read is currently addressable by a stable ID.
  if (!id(claim) || !words(instance) || !words(question) || kind !== 'read' || !words(subject) || !words(path)
    || detail !== '' || value.approval.truncated || value.approval.always) return null;
  return { claim, instance, question, kind, subject, detail, path };
}

function canAnswer(machine: Machine) {
  return (machine.role === 'answer' || machine.role === 'full')
    && ['ask', 'answer', 'approvalscope', 'pushanswer'].every(op => machine.ops.includes(op));
}

function sameScope({ session, turn }: Target, { session: owner, turn: round }: { session?: unknown; turn?: unknown }) {
  return session === owner && turn === round;
}

async function verifyAsk(peer: Peer, target: Target, approval: Approval) {
  const current = await peer.request('ask', { ...target });
  return record(current) && sameScope(target, current) && current.instance === approval.instance
    && current.question === approval.question && current.kind === approval.kind
    && current.subject === approval.subject && (current.detail ?? '') === approval.detail && !current.truncated;
}

/** Host consumes the notice on open. A scoped approval additionally receives a single-use
 * claim, never put in navigation state or on disk. The same live connection must survive
 * inspection, the foreground review, any danger confirmation, and the final write. */
export async function openNotice(tap: Tap, read: ReadCurrent, now: () => number): Promise<Opened | null> {
  const initial = read();
  if (!initial) return null;
  const { machine, peer } = initial;
  const key = pairing(machine);
  const once = tap.action === 'allow_once';
  function here() {
    const state = read();
    if (!state || state.peer !== peer || !supported(state.machine, peer)
      || pairing(state.machine) !== key || state.settings.push?.[key] !== true) return null;
    if (once && (!canAnswer(state.machine) || state.settings.notify?.approval !== true)) return null;
    return state;
  }
  if (!matches(tap, machine) || !here()) return null;
  const value = await peer.request('pushopen', { notice: tap.notice, action: tap.action });
  const event = eventFrom(value, tap.notice, machine.link.device);
  if (!event || (once && event.kind !== 'approval')) return null;
  const { kind, expires, terminal, session, turn, reminder } = event;
  const target = { terminal, session, turn };
  const approval = once ? approvalFrom(value) : null;
  const currentCard = () => {
    const state = here();
    const seconds = now();
    const wanted = state?.settings.notify?.[kind] === true || (reminder && kind !== 'approval' && wantsReminder(state?.settings.notify));
    if (!state || !wanted || expires <= seconds || expires > seconds + 300) return null;
    const card = state.machine.cards.find(c => c.id === terminal);
    if (!card || !sameScope(target, { turn: '', ...card }) || card.trust || card.update || card.hooks) return null;
    if (kind === 'approval' ? !card.approval : !!card.approval) return null;
    // The same turn can request the same file again while the review is open.
    if (approval && (card.wait_instance !== approval.instance || card.approval !== approval.question)) return null;
    if ((kind === 'waiting' || kind === 'error') && card.status !== kind) return null;
    if (kind === 'done' && !['review', 'background', 'paused'].includes(card.status ?? '')) return null;
    return card;
  };
  const card = currentCard();
  if (!card) return null;
  if (!once) return { chat: { machine: machine.id, terminal } };
  if (!approval) return null;
  const current = () => currentCard() !== null;
  if (!await verifyAsk(peer, target, approval) || !current()) return null;
  const { claim, question, subject, detail, path } = approval;
  let consumed = false;
  return {
    review: {
      machine: machine.id, name: machine.name, card, ask: askFrom(approval, question), path, expires, current,
      async confirm() {
        if (consumed || !current()) return 'expired';
        consumed = true;
        try {
          if (!await verifyAsk(peer, target, approval) || !current()) return 'expired';
        } catch {
          return 'expired';
        }
        // The host must also compare the original approval instance atomically. Never
        // fall back to answer or keys, and never replay this write across a reconnect.
        try {
          const reply = await peer.request('pushanswer', {
            claim, ...target, question, subject, detail, path, request: 'push-' + tap.notice,
          });
          return record(reply) && reply.allowed === true ? 'sent' : 'uncertain';
        } catch {
          return 'uncertain';
        }
      },
    },
  };
}
