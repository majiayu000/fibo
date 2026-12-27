import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('unsent words follow their conversation, and a yes to sending both is used once', () => {
  const output = execFileSync(process.execPath, [new URL('./native/outbox-moves.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  expect(JSON.parse(output)).toEqual({
    moved: {
      fresh: ['new', true, null],
      held: ['new', true, null, null, 'in the box'],
      // It may have arrived: never by itself, and only after the person has looked.
      maybe: ['new', true, true, true],
      other: 'old',
    },
    joined: 'revision',
    after: null,
  });
});
