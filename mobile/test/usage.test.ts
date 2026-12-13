import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('today’s tokens separate a partial scan, a failed read and a confirmed zero', () => {
  const output = execFileSync(process.execPath, [new URL('./native/usage.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  const title = "Today's tokens";
  const busy = 'Still reading logs…';
  const retry = "Couldn't read today's token usage. Tap to retry.";
  const pending = "Reading today's token usage…";
  expect(JSON.parse(output)).toEqual({
    steps: [
      [1, [title, busy], 1500],
      [2, [title, busy, '1.2K', 'test 1.2K · plus 40 cache reads'], 1500],
      [3, [retry], null], [4, [pending], true],
      [4, [retry], null], [5, [pending], true],
      [5, [title, '0', 'No usage today yet'], 60_000],
      [6, [title, '46', 'Claude Code 16 · Codex 30 · plus 230 cache reads'], 60_000],
    ],
    rollover: [], detached: [], stopped: true, calls: 6,
  });
});
