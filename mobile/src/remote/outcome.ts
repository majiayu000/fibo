import { tr } from '../i18n';
import type { Card, Todo } from './hub';

/** The exact host outcome, including the reminder's original time and reason. */
export type Outcome = 'Open' | 'Completed' | 'Abandoned' | { Deferred: { reason: string; until: number } };

export function snooze(now = Date.now()): Outcome {
  return { Deferred: { reason: tr('在手机上选了稍后提醒'), until: Math.floor(now / 1000) + 3600 } };
}

type SeenOutcome = { outcome_seen?: Outcome; outcome_version?: string };
export type OutcomeUndo = { before: Outcome; version: string };

function observed(item: SeenOutcome) {
  if (item.outcome_seen == null || !item.outcome_version) {
    throw new Error(tr('这台电脑的 Fibo 还不支持，更新后可用'));
  }
  return { seen: item.outcome_seen, version: item.outcome_version };
}

export function sessionOutcome(card: Pick<Card, 'session' | 'turn'> & SeenOutcome, outcome: Outcome) {
  if (!card.session) throw new Error(tr('这个终端里没有 Agent 对话'));
  return { session: card.session, turn: card.turn ?? '', ...observed(card), next_outcome: outcome };
}

export function todoOutcome(todo: Pick<Todo, 'id'> & SeenOutcome, outcome: Outcome) {
  return { task: todo.id, ...observed(todo), next_outcome: outcome };
}

export function outcomeUndo(before: Outcome, receipt: { version?: unknown }): OutcomeUndo | null {
  return typeof receipt.version === 'string' && receipt.version ? { before, version: receipt.version } : null;
}
