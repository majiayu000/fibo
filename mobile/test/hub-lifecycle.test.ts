import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('hub AppState dedup, transcribe timeout/no-replay, listed ref reuse, follow timer cleanup and forget full cache purge', () => {
  const out = execFileSync(process.execPath, [new URL('./native/hub-lifecycle.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname,
    encoding: 'utf8',
    timeout: 10_000,
  });
  expect(out.trim()).toBe('ok');
});
