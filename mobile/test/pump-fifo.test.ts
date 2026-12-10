import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('Pump drains FIFO per terminal, halts behind failed heads, and omits empty session', () => {
  const out = execFileSync(process.execPath, [new URL('./native/pump-fifo.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname,
    encoding: 'utf8',
    timeout: 5000,
  });
  expect(JSON.parse(out.trim())).toEqual({ ok: true });
});
