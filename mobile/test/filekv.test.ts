import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('fileKv handles >2 KB payloads, atomic failure recovery, and crash-safe SecureStore migration', () => {
  const out = execFileSync(process.execPath, [new URL('./native/filekv.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname,
    encoding: 'utf8',
    timeout: 5000,
  });
  expect(JSON.parse(out.trim())).toEqual({ ok: true });
});
