import type { Link } from './named';

export type OutboxState = 'queued' | 'unconfirmed' | 'refused';

export type Unsent = {
  id: string;
  machine: string;
  terminal: string;
  session: string;
  text: string;
  at: number;
  // An older phone did not persist whether it attempted a send.
  state?: OutboxState;
  error?: string;
};

export const outboxState = (item: Unsent): OutboxState => item.state ?? 'unconfirmed';

function outboxRequest(item: Unsent) {
  // New queue entries name their original session as part of the request. Old entries can
  // still look up the simple id they previously used, but are never resent automatically.
  return item.state === undefined ? item.id : JSON.stringify(['outbox', item.session, item.id]);
}

type Persistence = {
  begin(id: string): Promise<boolean>;
  drop(id: string): Promise<void>;
  refuse(id: string, error: string): Promise<void>;
};

/** Persist uncertainty before any network send, including when the app is killed in flight. */
export async function sendQueued(item: Unsent, link: Link, save: Persistence): Promise<'sent' | 'uncertain' | 'skipped'> {
  if (outboxState(item) !== 'queued' || !(await save.begin(item.id))) return 'skipped';
  try {
    await link.request('send', {
      terminal: item.terminal,
      session: item.session ?? '',
      text: item.text,
      enter: true,
      request: outboxRequest(item),
    });
  } catch {
    return 'uncertain';
  }
  await save.drop(item.id);
  return 'sent';
}

/** Recover only the old receipt. A missing or incomplete receipt never authorizes a send. */
export async function lookupReceipt(item: Unsent, link: Link, save: Persistence) {
  let reply: { state?: unknown; error?: unknown };
  try {
    reply = await link.request('receipt', { request: outboxRequest(item) });
  } catch {
    return 'unavailable';
  }
  if (reply?.state === 'applied') {
    await save.drop(item.id);
    return 'applied';
  }
  if (reply?.state === 'refused' && typeof reply.error === 'string') {
    await save.refuse(item.id, reply.error);
    return 'refused';
  }
  return reply?.state === 'missing' ? 'missing' : 'uncertain';
}
