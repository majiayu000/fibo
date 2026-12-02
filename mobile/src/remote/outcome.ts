import { tr } from '../i18n';
import type { Card, Todo } from './hub';

/** The exact host outcome, including the reminder's original time and reason. */
export type Outcome = 'Open' | 'Completed' | 'Abandoned' | { Deferred: { reason: string; until: number } };

export function snooze(now = Date.now()): Outcome {
  return { Deferred: { reason: tr('在手机上选了稍后提醒'), until: Math.floor(now / 1000) + 3600 } };
}

export function sessionOutcome(card: Pick<Card, 'session' | 'turn' | 'outcome_seen'>, outcome: Outcome) {
  if (!card.session) throw new Error(tr('这个终端里没有 Agent 对话'));
  if (card.outcome_seen == null) throw new Error(tr('这台电脑的 Fibo 还不支持，更新后可用'));
  return { session: card.session, turn: card.turn ?? '', seen: card.outcome_seen, outcome };
}

export function todoOutcome(todo: Pick<Todo, 'id' | 'outcome_seen'>, outcome: Outcome) {
  if (todo.outcome_seen == null) throw new Error(tr('这台电脑的 Fibo 还不支持，更新后可用'));
  return { task: todo.id, seen: todo.outcome_seen, outcome };
}
