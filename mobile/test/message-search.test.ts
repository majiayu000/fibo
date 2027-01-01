// Searching saved messages: what each computer is asked while words are typed, and what a found
// message leads to. The page's own states are in found-messages.test.ts.
import { describe, expect, test } from 'bun:test';
import { MessageSearch, worthAsking } from '../src/remote/messageSearch';
import type { Found, Machine, Match } from '../src/remote/types';
import { chatOf, pieces } from '../src/ui/found';

const hit = (session: string, more: Partial<Match> = {}): Match =>
  ({ session, title: session, space: 's', cwd: '/x', agent: 'claude', agent_name: 'Claude Code', at: 1, role: 'agent', text: 'x', ...more });
const settle = () => Bun.sleep(5);

function searching() {
  const asked: { computer: string; query: string; before?: string; answer: (f: Found) => void; fail: (e: Error) => void }[] = [];
  const search = new MessageSearch(
    (computer, f) => new Promise((answer, fail) => { asked.push({ computer, ...f, answer, fail }); }),
    () => undefined,
    0,
  );
  const sent = () => asked.map((a) => `${a.computer} ${a.query}${a.before ? ` <${a.before}` : ''}`);
  return { search, asked, sent };
}

describe('asking the computers', () => {
  test('typing asks once for the words it stopped at, each computer by itself', async () => {
    const { search, asked, sent } = searching();
    for (const q of ['p', 'pa', 'par', 'pars ']) search.set(q, ['a', 'b']);
    await settle();
    expect(sent()).toEqual(['a pars', 'b pars']);
    asked[1].answer({ matches: [hit('s1')] });
    await settle();
    expect(search.place('b', 'pars')).toMatchObject({ status: 'done', hits: [{ session: 's1' }], next: null });
    expect(search.place('a', 'pars')!.status).toBe('searching');
    expect(search.place('b', 'other words')).toBeUndefined();
  });

  test('a computer still busy gets the newest words once it answers, and the old answer is dropped', async () => {
    const { search, asked, sent } = searching();
    search.set('one', ['a']);
    await settle();
    search.set('two', ['a']);
    await settle();
    search.set('three', ['a']);
    await settle();
    expect(sent()).toEqual(['a one']);
    asked[0].answer({ matches: [hit('old')] });
    await settle();
    expect(sent()).toEqual(['a one', 'a three']);
    expect(search.place('a', 'three')).toMatchObject({ status: 'searching', hits: [] });
  });

  test('older pages follow on; a page that failed is asked again from where it stood', async () => {
    const { search, asked, sent } = searching();
    search.set('word', ['a']);
    await settle();
    asked[0].answer({ matches: [hit('s1')], next: 'p2' });
    await settle();
    search.more('a');
    search.more('a');
    asked[1].fail(new Error('busy'));
    await settle();
    expect(search.place('a', 'word')).toMatchObject({ status: 'failed', error: 'busy', hits: [{ session: 's1' }] });
    search.more('a');
    asked[2].answer({ matches: [hit('s2')] });
    await settle();
    expect(sent()).toEqual(['a word', 'a word <p2', 'a word <p2']);
    expect(search.place('a', 'word')!.hits.map((h) => h.session)).toEqual(['s1', 's2']);
    search.more('a');
    expect(asked).toHaveLength(3);
  });

  test('a computer that comes back is asked again, the others are not; leaving asks nothing more', async () => {
    const { search, asked, sent } = searching();
    search.set('word', ['a', 'b']);
    await settle();
    asked.forEach((a) => a.answer({ matches: [] }));
    await settle();
    search.set('word', ['a']);
    expect(search.place('b', 'word')).toBeUndefined();
    search.set('word', ['a', 'b']);
    await settle();
    expect(sent()).toEqual(['a word', 'b word', 'b word']);
    search.set('next', ['a']);
    search.stop();
    asked[2].answer({ matches: [hit('late')] });
    await settle();
    expect(asked).toHaveLength(3);
  });

  test('one Latin letter is not worth a search, one Chinese character is', () => {
    expect(['', ' ', 'a', ' a ', 'ab', '键'].map(worthAsking)).toEqual([false, false, false, false, true, true]);
  });
});

describe('a found message', () => {
  test('opens the terminal only while its card still shows that conversation', () => {
    const m = { id: 'mac', cards: [{ id: 't1', session: 's1' }, { id: 't2', session: 'new' }] } as unknown as Machine;
    expect(chatOf(m, hit('s1', { terminal: 't1' }))).toEqual({ machine: 'mac', terminal: 't1', session: 's1' });
    expect(chatOf(m, hit('s1', { terminal: 'old' }))).toEqual({ machine: 'mac', terminal: 't1', session: 's1' });
    expect(chatOf(m, hit('s2', { terminal: 't2' }))).toEqual({ machine: 'mac', session: 's2' });
    expect(chatOf(m, hit('closed'))).toEqual({ machine: 'mac', session: 'closed' });
  });

  test('marks the words as typed, whatever they hold', () => {
    const on = (text: string, q: string) => pieces(text, q).filter((p) => p.on).map((p) => p.text);
    expect(on('Parser then PARSER', ' parser ')).toEqual(['Parser', 'PARSER']);
    expect(on('a[0].(b) and a[0]x(b)', 'a[0].(b)')).toEqual(['a[0].(b)']);
    expect(pieces('没有它', 'zz')).toEqual([{ text: '没有它', on: false }]);
  });

  test('uses the host’s offsets in the original passage for both spellings', () => {
    const text = '🙂 Cafe\u0301 手机 / Café 手机!';
    for (const query of ['Café 手机', 'Cafe\u0301 手机']) {
      const parts = pieces(text, query, [[3, 11], [14, 21]]);
      expect(parts.map((p) => p.text).join('')).toBe(text);
      expect(parts.filter((p) => p.on).map((p) => p.text)).toEqual(['Cafe\u0301 手机', 'Café 手机']);
    }
    expect(pieces('同同', '同', [[0, 1], [1, 2]])).toEqual([{ text: '同', on: true }, { text: '同', on: true }]);
    expect(pieces('hidden', 'hidden', [])).toEqual([{ text: 'hidden', on: false }]);
  });
});
