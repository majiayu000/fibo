import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('a stopped turn is one line that opens its calls; without calls to list nothing looks tappable', () => {
  const out = JSON.parse(execFileSync(process.execPath, [new URL('./native/stop-line.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  }));
  expect(out.worked.words).toStartWith('停下了 18:20');
  expect(out.worked.words).toContain('跑了 2 个命令');
  expect(out.worked.button).toBe(true);
  expect(out.bare).toEqual({ words: '停下了 18:20', button: false });
  expect(out.unreadable.button).toBe(false);
  expect([out.answer, out.unlisted]).toEqual([true, false]);
  expect(out.opened).toEqual([7, 3]);
});
