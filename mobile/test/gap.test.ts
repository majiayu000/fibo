// The hole a phone away for a while would leave between what it had and the newest page.
import { describe, expect, test } from 'bun:test';
import { CATCH_UP_PAGE, Hole, catchUp } from '../src/remote/gap';

/** A machine holding messages 1..n (seqs with gaps, as rowids have). */
function machine(n: number) {
  const all = Array.from({ length: n }, (_, i) => ({ seq: (i + 1) * 2 }));
  const asked: number[] = [];
  const after = async (from: number, limit: number) => {
    asked.push(from);
    return all.filter((m) => m.seq > from).slice(0, limit);
  };
  return { all, asked, after };
}

describe('catching up after being away', () => {
  test('fills the hole between what it had and the newest page', async () => {
    const m = machine(200);
    const had = m.all[49].seq; // saw 50
    const newest = m.all.slice(-50); // the newest page: 151..200
    const got = await catchUp(m.after, had, newest[0].seq, true);
    expect(got.map((x) => x.seq)).toEqual(m.all.slice(50, 150).map((x) => x.seq));
  });

  test('pages through a long absence', async () => {
    const m = machine(2 * CATCH_UP_PAGE + 300);
    const had = m.all[9].seq;
    const newest = m.all.at(-50)!.seq;
    const got = await catchUp(m.after, had, newest, true);
    expect(got.length).toBe(m.all.length - 10 - 50);
    expect(m.asked.length).toBe(3);
  });

  test('asks nothing when there is no hole', async () => {
    const m = machine(80);
    expect(await catchUp(m.after, 0, 10, true)).toEqual([]); // had nothing
    expect(await catchUp(m.after, 100, 100, true)).toEqual([]); // already up to date
    expect(await catchUp(m.after, 100, 102, false)).toEqual([]); // the page reaches back
    expect(m.asked).toEqual([]);
  });
});

test('a catch-up cut off by the connection is finished after the next reconnect', async () => {
  const m = machine(300);
  const hole = new Hole();
  const had = m.all[49].seq;
  // The newest page 251..300 is on screen when the connection drops during the catch-up.
  const cut = hole.fill('s g1', async () => { throw new Error('offline'); }, had, m.all[250].seq, true, () => true);
  await expect(cut).rejects.toThrow('offline');
  // Also when the screen only stopped listening, without an error.
  expect(await hole.fill('s g1', m.after, m.all[299].seq, m.all[250].seq, true, () => false)).toEqual([]);
  const newest = m.all.at(-1)!.seq;
  const got = await hole.fill('s g1', m.after, newest, m.all[250].seq, true, () => true);
  expect(got.map((x) => x.seq)).toEqual(m.all.slice(50, 250).map((x) => x.seq));
  // Filled: the next reconnect asks for nothing, and another history never inherits a hole.
  m.asked.length = 0;
  expect(await hole.fill('s g1', m.after, newest, m.all[250].seq, true, () => true)).toEqual([]);
  await hole.fill('s g1', async () => [], had, m.all[250].seq, true, () => false);
  expect(await hole.fill('s g2', m.after, newest, m.all[250].seq, true, () => true)).toEqual([]);
  expect(m.asked).toEqual([]);
});
