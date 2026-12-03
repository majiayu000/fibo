import { expect, test } from 'bun:test';
import type { AgentControls } from '../src/remote/hub';
import { HOW_NOTE, QUEUED_TAP, STOP_AFTER_SEND_MS, queuedControlTarget, sendsNow, steerable, stopCounts, whileBusy } from '../src/ui/busy';

const queues: AgentControls = { steer: true, send_now: true, effort: true, busy_input: 'queue' };
const steers: AgentControls = { ...queues, busy_input: 'steer' };
const unknown: AgentControls = { steer: false, send_now: false, effort: false };

test('the host describes what Enter does, without a phone-side brand list', () => {
  expect(whileBusy(queues).note).toContain('排队');
  expect(whileBusy(steers).note).toContain('插进去');
  expect(whileBusy(steers).note).not.toContain('排队');
  for (const other of [unknown, null, undefined]) {
    expect(whileBusy(other).note).not.toContain('排队');
    expect(whileBusy(other).note).not.toContain('插进去');
  }
});

test('an explicit queue uses queue wording even when plain Enter steers', () => {
  const codex = { ...steers, send_now: false };
  expect(whileBusy(codex, 'queue').placeholder).toContain('做完手头这一步');
  expect(whileBusy(codex).placeholder).toContain('马上插进');
  expect(whileBusy(codex, 'queue').note).toBe(HOW_NOTE.queue);
});

test('controls come from the host, including unknown future Agents and old hosts', () => {
  expect(steerable(queues) && steerable(steers)).toBe(true);
  expect(steerable(unknown) || steerable(null)).toBe(false);
  expect(sendsNow(queues)).toBe(true);
  expect(sendsNow({ ...queues, send_now: false })).toBe(false);
  for (const other of [unknown, null, undefined]) expect(sendsNow(other)).toBe(false);
  expect(HOW_NOTE.queue).toContain('排队');
  expect(HOW_NOTE.steer).toContain('插进去');
  expect(QUEUED_TAP).toContain('立刻发送');
});

test('an opened queue confirmation can only control the displayed working turn', () => {
  const first = { session: 'same-chat', turn: 'first' };
  const next = { session: first.session, turn: 'next' };
  expect(queuedControlTarget(first, first.session, first.turn, true)).toBe(first);
  expect(queuedControlTarget(first, next.session, next.turn, true)).toBeNull();
  expect(queuedControlTarget(next, next.session, next.turn, true)).toBe(next);
  expect(queuedControlTarget(first, 'other-chat', first.turn, true)).toBeNull();
  expect(queuedControlTarget(first, null, first.turn, true)).toBeNull();
  expect(queuedControlTarget(first, first.session, first.turn, false)).toBeNull();
  expect(queuedControlTarget(null, first.session, first.turn, true)).toBeNull();
});

test('停下 in the send key’s place does nothing for a moment after a send, so a double tap cannot stop the turn', () => {
  const sent = 50_000;
  expect(stopCounts(sent, sent + 150)).toBe(false);
  expect(stopCounts(sent, sent + STOP_AFTER_SEND_MS - 1)).toBe(false);
  expect(stopCounts(sent, sent + STOP_AFTER_SEND_MS)).toBe(true);
  // Nothing sent from this box: a stop counts at once.
  expect(stopCounts(0, sent)).toBe(true);
  expect(STOP_AFTER_SEND_MS).toBeGreaterThanOrEqual(800);
});
