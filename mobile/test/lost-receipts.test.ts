import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

const run = (file: string) => JSON.parse(execFileSync(process.execPath, [new URL(`./native/${file}`, import.meta.url).pathname], {
  cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
}));

test('an open whose answer was lost keeps its request until something in the form changes', () => {
  const { ids, uploads, resumed, refused, models, created, pickedUp, firstSpace } = run('lost-receipts.ts');
  const [initial, retry, picked, moved, edited] = firstSpace;
  expect(initial.space).toBeUndefined();
  expect(retry).toEqual(initial);
  expect(picked.space).toBe('other');
  expect(moved).toMatchObject({ cwd: '/work/sub', space: 'auto' });
  expect(edited).toMatchObject({ prompt: 'edited', space: 'auto' });
  expect(new Set([initial.request, picked.request, moved.request, edited.request]).size).toBe(4);
  expect(created).toEqual({ refreshing: 't', went: { pathname: '/chat', params: { machine: 'mac', terminal: 't', newConversation: '1' } } });
  expect(pickedUp).toEqual({
    refreshing: 'picked-up', text: 'unsent',
    went: { pathname: '/chat', params: { machine: 'mac', terminal: 'picked-up', session: 'old' } },
  });
  const [first, again, changed, other, after] = ids;
  expect(first).toBeTruthy();
  // The same form: the same request, and its pictures are not uploaded twice.
  expect(again).toBe(first);
  expect(uploads).toBe(1);
  // Another word or another Agent asks for something else.
  expect(new Set([first, changed, other]).size).toBe(3);
  // Once it opened, the same words are a new task.
  expect(after).not.toBe(first);
  expect(resumed[1]).toBe(resumed[0]);
  // The computer said no: the next try is a new request, or it would only hear the same no.
  expect(refused[1]).not.toBe(refused[0]);
  // So do another model and another level.
  const [usual, luna, lunaAgain, harder] = models;
  expect(lunaAgain).toBe(luna);
  expect(new Set([usual, luna, harder]).size).toBe(3);
});

test('a late resume moves the original draft without replacing the newly selected conversation', () => {
  expect(run('lost-receipts.ts').switched).toEqual({
    refreshing: 'resumed-elsewhere', old: 'old words', other: 'other words',
    went: { pathname: '/chat', params: { machine: 'mac', terminal: 'previous', session: 'other' } },
  });
});

test('a todo with nothing open asks which Agent, and tapping again starts it once', () => {
  expect(run('todo-start.ts')).toEqual({
    whileRefreshing: { to: '/chat', refreshing: 'fresh' },
    going: { label: '接着做', to: '/chat', opened: [] },
    choose: { label: '开始', sheet: { picked: 'codex', agents: ['codex', 'claude'] }, opened: [] },
    started: { opened: [{ task: 'one', agent: 'claude' }, { task: 'one', agent: 'claude' }, { task: 'one', agent: 'codex' }], same: true, another: true },
    older: { label: '用 Codex 开始', opened: [{ task: 'one' }] },
    unread: { label: '用 Codex 开始', opened: [{ task: 'one' }] },
  });
});
