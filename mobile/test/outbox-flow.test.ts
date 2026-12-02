import { expect, test } from 'bun:test';
import { lookupReceipt, outboxState, sendQueued, type Unsent } from '../src/remote/outbox-flow';

const queued: Unsent = { id: 'pending-id', machine: 'machine', terminal: 'term', session: 'original-session', text: 'hi', at: 1, state: 'queued' };

test('after the host gets the message but the link loses its ack, reconnect only asks for the original receipt', async () => {
  let item: Unsent | undefined = queued;
  let accepted: unknown;
  const ops: string[] = [];
  const save = {
    async begin() { item = { ...item!, state: 'unconfirmed' }; return true; },
    async drop() { item = undefined; },
    async refuse() { throw new Error('not refused'); },
  };
  const interrupted = {
    ended: null,
    async request(op: string, fields: any) {
      ops.push(op);
      expect(item?.state).toBe('unconfirmed');
      expect(fields.session).toBe(queued.session);
      expect(JSON.parse(fields.request)).toEqual(['outbox', queued.session, queued.id]);
      accepted = fields.request;
      throw new Error('ack lost after typing');
    },
  };
  expect(await sendQueued(queued, interrupted, save)).toBe('uncertain');
  const restarted: Unsent = JSON.parse(JSON.stringify(item));
  const reconnected = {
    ended: null,
    async request<T>(op: string, fields: any): Promise<T> {
      ops.push(op);
      expect(fields.request).toBe(accepted);
      return { state: 'applied' } as T;
    },
  };
  expect(await sendQueued(restarted, reconnected, save)).toBe('skipped');
  expect(await lookupReceipt(restarted, reconnected, save)).toBe('applied');
  expect(item).toBeUndefined();
  expect(ops).toEqual(['send', 'receipt']);
});

test('a missing, expired or indeterminate receipt leaves the item in place without sending', async () => {
  const item = { ...queued, state: 'unconfirmed' } as const;
  const ops: string[] = [];
  const save = {
    async begin() { throw new Error('no send'); },
    async drop() { throw new Error('keep the item'); },
    async refuse() { throw new Error('not a refusal'); },
  };
  for (const state of ['missing', 'uncertain']) {
    const link = {
      ended: null,
      async request<T>(op: string): Promise<T> { ops.push(op); return { state } as T; },
    };
    expect(await lookupReceipt(item, link, save)).toBe(state);
  }
  expect(ops).toEqual(['receipt', 'receipt']);
});

test('a legacy item reads its old id and a recorded refusal preserves the actual reason', async () => {
  const old = { ...queued, state: undefined };
  const save = {
    async begin() { throw new Error('no send'); },
    async drop() { throw new Error('keep the item'); },
    async refuse(id: string, error: string) {
      expect(id).toBe(old.id);
      expect(error).toBe('session changed');
    },
  };
  const link = {
    ended: null,
    async request<T>(op: string, fields: any): Promise<T> {
      expect(op).toBe('receipt');
      expect(fields.request).toBe(old.id);
      return { state: 'refused', error: 'session changed' } as T;
    },
  };
  expect(outboxState(old)).toBe('unconfirmed');
  expect(await sendQueued(old, link, save)).toBe('skipped');
  expect(await lookupReceipt(old, link, save)).toBe('refused');
});

test('a queue persistence failure stops before the network call', async () => {
  const link = { ended: null, async request(): Promise<never> { throw new Error('not reached'); } };
  const save = {
    async begin() { throw new Error('disk full'); },
    async drop() { throw new Error('not reached'); },
    async refuse() { throw new Error('not reached'); },
  };
  await expect(sendQueued(queued, link, save)).rejects.toThrow('disk full');
});
