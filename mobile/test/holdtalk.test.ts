import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('the talk bar listens and ticks the moment it is touched, and only a real hold is sent', () => {
  const output = execFileSync(process.execPath, [new URL('./native/holdtalk.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  const quiet = { ticks: [], said: [], nothing: 0 };
  expect(JSON.parse(output)).toEqual({
    // No 220 ms wait: the first syllable is said while the finger lands.
    down: { ...quiet, asked: ['begin'], ticks: ['heavy'] },
    tap: { ...quiet, asked: ['cancel'], nothing: 1 },
    held: { ...quiet, asked: ['begin', 'finish'], ticks: ['heavy'], said: ['改一下标题'] },
    away: { ...quiet, asked: ['begin', 'cancel'], ticks: ['heavy'] },
    taken: { ...quiet, asked: ['begin', 'cancel'], ticks: ['heavy'] },
    nowhere: { ...quiet, asked: [] },
  });
});
