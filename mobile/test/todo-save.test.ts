import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('save a phone todo once per attempt and unlock both fields after failure', () => {
  const output = execFileSync(process.execPath, [new URL('./native/todo-save.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  const request = ['m', 'todoadd', { title: 'test', said: 'note', space: 's' }, { device: 'd' }];
  expect(JSON.parse(output)).toEqual({
    pending: [false, false], disabled: true, retry: [true, true], enabled: true,
    writes: [request, request], errors: 1, backs: 1,
  });
});
