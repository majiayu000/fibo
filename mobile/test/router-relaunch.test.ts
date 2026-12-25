import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

// Android rebuilds the page when the font size, display size or language changes under an open
// App. With expo-router before 58.0.33 the next tap on any row then crashed it.
test('a tap still opens a page after Android rebuilt it under the open App', () => {
  const output = execFileSync(process.execPath, [new URL('./native/router-relaunch.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 10_000,
  });
  expect(JSON.parse(output)).toEqual({
    before: 'old', both: 'new', relaunched: 'new',
    closed: 'The imperative router is unavailable before the first render has finished.',
    lateBound: 'new', lateGone: 'new',
  });
});
