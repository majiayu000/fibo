import { tr } from '../i18n';
import type { Card, Todo } from './hub';

/** The exact host outcome, including the reminder's original time and reason. */
export type Outcome = 'Open' | 'Completed' | 'Abandoned' | { Deferred: { reason: string; until: number } };

export const SNOOZE = 'DeferOneHour';
export type SessionOutcome = Outcome | typeof SNOOZE;

type SeenOutcome = Pick<Card, 'outcome_seen' | 'outcome_version'>;
export type OutcomeUndo = { before: Outcome; version: string };

function observed(item: SeenOutcome) {
  if (item.outcome_seen == null || !item.outcome_version) {
    throw new Error(tr('这台电脑的 Fibo 还不支持，更新后可用'));
  }
  return { seen: item.outcome_seen, version: item.outcome_version };
}

export function sessionOutcome<T extends SessionOutcome>(card: Pick<Card, 'session' | 'turn' | 'outcome_seen' | 'outcome_version'>, outcome: T) {
  if (!card.session) throw new Error(tr('这个终端里没有 Agent 对话'));
  return { session: card.session, turn: card.turn ?? '', ...observed(card), next_outcome: outcome };
}

export function todoOutcome(todo: Pick<Todo, 'id' | 'outcome_seen' | 'outcome_version'>, outcome: Outcome) {
  return { task: todo.id, ...observed(todo), next_outcome: outcome };
}

export function outcomeUndo(before: Outcome, receipt: { version?: unknown }): OutcomeUndo | null {
  return typeof receipt.version === 'string' && receipt.version ? { before, version: receipt.version } : null;
}
