import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('todos and folded chats distinguish paired computers, including last-seen rows', () => {
  const output = execFileSync(process.execPath, [new URL('./native/todo-computer.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  const expected = (...names: string[][]) => ({
    rows: ['/todo', '/chat'].flatMap(path => names.map((words, i) => [path, 'host-' + i, ...words])),
    details: names,
  });
  expect(JSON.parse(output)).toEqual({
    both: expected(['Mini'], ['Studio']),
    single: expected([]),
    blank: expected([], []),
  });
});
