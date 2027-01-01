import { expect, test } from 'bun:test';
import { MessageSearch } from '../src/remote/messageSearch';
import type { Found, Match } from '../src/remote/types';

const hit = (space: string): Match => ({
  space, session: space, title: space, cwd: '/work', agent: 'claude', agent_name: 'Claude Code', at: 1, role: 'user', text: 'word',
});
const flush = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

test('every computer resolves the same chip name and pages only its own matches', async () => {
  const sent: unknown[] = [];
  const search = new MessageSearch(async (computer, fields) => {
    sent.push({ computer, ...fields });
    if (fields.before) return { matches: [hit('history')] };
    return computer === 'a' ? { matches: [hit('s1')], next: 'a2' } : { matches: [hit('s9')] };
  }, () => {}, 0);
  search.set(' word ', ['a', 'b'], 'sys');
  await flush();
  search.more('a');
  await flush();
  expect(sent).toEqual([
    { computer: 'a', query: 'word', space_name: 'sys' },
    { computer: 'b', query: 'word', space_name: 'sys' },
    { computer: 'a', query: 'word', space_name: 'sys', before: 'a2' },
  ]);
  expect(search.place('a', 'word', 'sys')?.hits.map((h) => h.space)).toEqual(['s1', 'history']);
  expect(search.place('b', 'word', 'sys')?.hits.map((h) => h.space)).toEqual(['s9']);
});

test('changing only the chip discards the cursor, late page and error, including on return to all spaces', async () => {
  const sent: unknown[] = [];
  const pending: { answer: (f: Found) => void; fail: (e: Error) => void }[] = [];
  const search = new MessageSearch((_, fields) => new Promise((answer, fail) => {
    sent.push(fields);
    pending.push({ answer, fail });
  }), () => {}, 0);
  search.set('word', ['a'], 'sys');
  await flush();
  pending[0].answer({ matches: [hit('sys')], next: 'older' });
  await flush();
  // The new render precedes the effect calling set.
  expect(search.place('a', 'word', 'next')).toBeUndefined();
  search.more('a');
  search.set('word', ['a'], 'next');
  await flush();
  expect(sent).toHaveLength(2);
  pending[1].answer({ matches: [hit('late')], next: 'stale' });
  await flush();
  expect(search.place('a', 'word', 'next')).toEqual({ status: 'searching', hits: [], next: null, error: '' });
  search.set('word', ['a'], null);
  pending[2].fail(new Error('late'));
  await flush();
  pending[3].answer({ matches: [] });
  await flush();
  expect(sent).toEqual([
    { query: 'word', space_name: 'sys' },
    { query: 'word', space_name: 'sys', before: 'older' },
    { query: 'word', space_name: 'next' },
    { query: 'word' },
  ]);
  expect(search.place('a', 'word')).toEqual({ status: 'done', hits: [], next: null, error: '' });
});
