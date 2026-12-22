import { expect, test } from 'bun:test';
import { type Outcome, currentTodoUndo, outcomeUndo, sessionOutcome, SNOOZE, todoOutcome } from '../src/remote/outcome';

test('a reopened todo retires the old Undo, not the pre-close row waiting for refresh', () => {
  const before = { id: 'x', outcome_seen: 'Open' as const, outcome_version: 'v0' };
  const fields = todoOutcome(before, 'Completed');
  const undo = { ...outcomeUndo(fields.seen, { version: 'v1' })!, previousVersion: fields.version };
  expect(currentTodoUndo(undo, before)).toBe(undo);
  expect(currentTodoUndo(undo)).toBe(undo);
  expect(currentTodoUndo(undo, {})).toBe(undo);
  expect(currentTodoUndo(undo, { outcome_version: 'v1' })).toBe(undo);
  expect(currentTodoUndo(undo, { outcome_version: 'v2' })).toBeNull();
  expect(currentTodoUndo(null, before)).toBeNull();
});

test('session undo uses the original turn, exact reminder and version from its own receipt', () => {
  const reminder: Outcome = { Deferred: { reason: 'from host', until: 5601 } };
  const shown = { session: 's1', turn: 'turn-1', outcome_seen: reminder, outcome_version: 'before' };
  expect(sessionOutcome(shown, SNOOZE).next_outcome).toBe('DeferOneHour');
  const done = sessionOutcome(shown, 'Completed');
  expect(done).toEqual({ session: 's1', turn: 'turn-1', seen: reminder, next_outcome: 'Completed', version: 'before' });
  const undo = outcomeUndo(done.seen, { version: 'my-write' })!;
  const refreshed = { ...shown, outcome_seen: done.next_outcome, outcome_version: 'another-write' };
  expect(sessionOutcome({ ...refreshed, outcome_version: undo.version }, undo.before)).toEqual({
    session: 's1', turn: 'turn-1', seen: 'Completed', next_outcome: reminder, version: 'my-write',
  });
  expect(sessionOutcome({ session: 's1', outcome_seen: 'Completed', outcome_version: 'first' }, 'Open').turn).toBe('');
});

test('both writes require a version, and a no-op receipt offers no undo', () => {
  expect(() => sessionOutcome({ session: 's1', turn: 't1', outcome_seen: 'Open' }, 'Completed')).toThrow();
  expect(() => todoOutcome({ id: 'x', outcome_seen: 'Open' }, 'Completed')).toThrow();
  expect(() => todoOutcome({ id: 'x', outcome_version: 'before' }, 'Completed')).toThrow();
  expect(outcomeUndo('Open', { version: null })).toBeNull();
  expect(outcomeUndo('Open', {})).toBeNull();

  const before: Outcome = { Deferred: { reason: 'at lunch', until: 5601 } };
  const close = todoOutcome({ id: 'x', outcome_seen: before, outcome_version: 'before' }, 'Completed');
  expect(close).toEqual({ task: 'x', seen: before, next_outcome: 'Completed', version: 'before' });
  const undo = outcomeUndo(close.seen, { version: 'my-write' })!;
  expect(todoOutcome({ id: 'x', outcome_seen: close.next_outcome, outcome_version: undo.version }, undo.before)).toEqual({
    task: 'x', seen: 'Completed', next_outcome: before, version: 'my-write',
  });
});
