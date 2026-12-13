import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('reveal the selected space in either layout order without undoing a manual scroll', () => {
  const output = execFileSync(process.execPath, [new URL('./native/spacechips.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  expect(JSON.parse(output)).toEqual({
    chipFirst: [718], rowFirst: [718], zeroFirst: [718], shrink: [718],
    drag: [718], left: [362], all: [], remount: [718, 718],
  });
});
