import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('words said during a send and a task that fails after leaving its page are kept', () => {
  const output = execFileSync(process.execPath, [new URL('./native/kept-words.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  expect(JSON.parse(output)).toEqual({
    spoken: { sent: ['first'], kept: 'second', notices: 1 },
    // The box the person moved on to is not written over.
    task: { handled: true, prompt: 'something else', failed: ['write the report'], told: true },
    offered: ['write the report'],
  });
});
