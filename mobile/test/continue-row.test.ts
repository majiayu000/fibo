import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('额度恢复后接着做 shows what the computer says and names the turn it was shown for', () => {
  const output = execFileSync(process.execPath, [new URL('./native/continue-row.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  const write = (on: boolean) => ['mac', 'continueafter', { session: 's', turn: 'k1', on }, { device: 'pair', capability: 'continueafter' }];
  expect(JSON.parse(output)).toEqual({
    calls: [write(true), 'refresh', write(false), 'refresh'],
    told: ['来不及改了'],
    on: true,
    settled: { line: '已发' },
    viewOnly: { line: '额度预计' },
    noTurn: { line: 'x' },
    oldHost: {},
  });
});
