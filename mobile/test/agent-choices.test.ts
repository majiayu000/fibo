import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('a computer is asked for its Agents while it is there, again when it comes back', () => {
  const output = execFileSync(process.execPath, [new URL('./native/agent-choices.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  expect(JSON.parse(output)).toEqual({
    old: ['the two', false],
    oldAsked: 0,
    offline: [null, false],
    offlineAsked: 0,
    failed: ['the two', true],
    dropped: ['the two', true],
    back: ['grok,pi', false],
    other: [null, false],
    // Unreadable now: what it said last.
    known: ['grok,pi', false],
  });
});
