import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('in-flight and saved writes keep their original pairing across a rescan', () => {
  const output = execFileSync(process.execPath, [new URL('./native/pairing-write.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  expect(JSON.parse(output)).toEqual({
    first: 'old-device', reloaded: 'old-device', refused: true, savedRefused: true, unsupported: true,
    deliveries: [['old-device', 'same-id'], ['new-device', 'new-action']],
  });
});
