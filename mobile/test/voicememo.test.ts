import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('useVoiceMemo cancels in-flight start and stops active recording on unmount', () => {
  const out = execFileSync(process.execPath, [new URL('./native/voicememo.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname,
    encoding: 'utf8',
    timeout: 10_000,
  });
  expect(out.trim()).toBe('ok');
});
