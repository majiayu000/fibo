import { expect, test } from 'bun:test';
import { type Outcome, sessionOutcome, snooze, todoOutcome } from '../src/remote/outcome';

test('undo uses the completed outcome and original turn, and restores the original reminder', () => {
  const reminder = snooze(2_001_999);
  const shown = { session: 's1', turn: 'turn-1', outcome_seen: reminder };
  expect(reminder).toEqual({ Deferred: { reason: expect.any(String), until: 5601 } });
  const done = sessionOutcome(shown, 'Completed');
  expect(done).toEqual({ session: 's1', turn: 'turn-1', seen: reminder, outcome: 'Completed' });
  expect(sessionOutcome({ ...shown, outcome_seen: done.outcome }, done.seen)).toEqual({
    session: 's1', turn: 'turn-1', seen: 'Completed', outcome: reminder,
  });
  expect(sessionOutcome({ session: 's1', outcome_seen: 'Completed' }, 'Open').turn).toBe('');
});

test('both writes require observed outcomes and todo undo restores the exact value', () => {
  expect(() => sessionOutcome({ session: 's1', turn: 't1' }, 'Open')).toThrow();
  expect(() => todoOutcome({ id: 'x' }, 'Completed')).toThrow();
  const before: Outcome = { Deferred: { reason: 'at lunch', until: 5601 } };
  const close = todoOutcome({ id: 'x', outcome_seen: before }, 'Completed');
  expect(close).toEqual({ task: 'x', seen: before, outcome: 'Completed' });
  expect(todoOutcome({ id: 'x', outcome_seen: close.outcome }, close.seen)).toEqual({
    task: 'x', seen: 'Completed', outcome: before,
  });
});
