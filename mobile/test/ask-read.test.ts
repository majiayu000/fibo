import { expect, jest, test } from 'bun:test';
import { retryDelay, untilRead } from '../src/remote/askRead';

test('a failed read says why and is tried again, slower each time, until it works', async () => {
  jest.useFakeTimers();
  try {
    const answers: (string | Error)[] = [new Error('画面上现在没有审批'), new Error('读不到'), 'ls'];
    const heard: string[] = [];
    let reads = 0;
    const settle = async () => { for (let i = 0; i < 4; i++) await Promise.resolve(); };
    const stop = untilRead(
      async () => {
        const next = answers[reads++];
        if (next instanceof Error) throw next;
        return next;
      },
      (got) => heard.push(`got ${got}`),
      (why) => heard.push(why),
    );
    await settle();
    expect(heard).toEqual(['画面上现在没有审批']);
    jest.advanceTimersByTime(retryDelay(1) - 1);
    await settle();
    expect(reads).toBe(1);
    jest.advanceTimersByTime(1);
    await settle();
    jest.advanceTimersByTime(retryDelay(2));
    await settle();
    expect(heard).toEqual(['画面上现在没有审批', '读不到', 'got ls']);
    jest.advanceTimersByTime(120_000);
    await settle();
    expect(reads).toBe(3);
    stop();
  } finally {
    jest.useRealTimers();
  }
});

test('leaving the page stops it, and what comes back later is dropped', async () => {
  let fail: (e: Error) => void = () => undefined;
  const heard: string[] = [];
  const stop = untilRead(() => new Promise<string>((_, no) => { fail = no; }), (s) => heard.push(s), (s) => heard.push(s));
  stop();
  fail(new Error('late'));
  await Bun.sleep(0);
  expect(heard).toEqual([]);
});

test('waits grow to half a minute and no further', () => {
  expect([1, 2, 3, 4, 5, 50].map(retryDelay)).toEqual([2000, 4000, 8000, 16000, 30000, 30000]);
});
