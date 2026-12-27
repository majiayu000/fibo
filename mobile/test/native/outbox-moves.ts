// Unsent rows of a conversation that now runs in another terminal, and a consent used up.
import { mock } from 'bun:test';
mock.module('../../src/store/fileKv', () => ({
  persistedFile: (_n: string, v: unknown) => {
    let value = v;
    return { ready: Promise.resolve(), reload: () => undefined, get: () => value, subscribe: () => () => undefined,
      set: async (f: (v: unknown) => unknown) => { value = f(value); } };
  },
}));
const box = await import('../../src/store/outbox');
const row = (text: string, terminal = 'old', session = 's') => box.enqueue({ machine: 'm', device: 'd', terminal, session, text });
const find = (text: string) => box.unsent().find((x) => x.text === text)!;
const fresh = await row('fresh');
const held = await row('held');
await box.hold(held.id, { held: 'words', draftInstance: 'a' }, 'in the box');
const maybe = await row('maybe');
await box.claim(maybe.id);
await row('other', 'old', 'else');
await box.rehome({ machine: 'm', device: 'd', session: 's' }, 'new');
const moved = {
  fresh: [find('fresh').terminal, find('fresh').id !== fresh.id, find('fresh').error ?? null],
  held: [find('held').terminal, find('held').id !== held.id, find('held').held ?? null, find('held').draftInstance ?? null, find('held').error],
  maybe: [find('maybe').terminal, find('maybe').id === maybe.id, find('maybe').spent, !!find('maybe').error],
  other: find('other').terminal,
};
const both = await row('both');
await box.hold(both.id, { held: 'X', draftInstance: 'revision' }, 'in the box');
await box.join(both.id, 'revision');
const joined = find('both').draftInstance ?? null;
await box.mark(both.id, 'a menu opened', true);
await box.retry(both.id);
console.log(JSON.stringify({ moved, joined, after: find('both').draftInstance ?? null }));
