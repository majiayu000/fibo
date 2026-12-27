// Opening something on a computer whose answer was lost: it may be running there already. The
// request keeps its id here, by exactly what was asked, so asking for the same again is the same
// request and the computer starts it once; anything changed is a new one. In memory, like the
// new-task form itself: after the app is closed there is no form to tap again.
import { write } from './hub';
import { requestId, UnknownWrite } from './named';

export type OpenRequest = { request: string; fields: Record<string, unknown>; images: string[]; at: number };
const RECEIPT_LIFETIME_MS = 24 * 60 * 60 * 1000; // REQUEST_KEPT_SECS on the host.
const waiting = new Map<string, OpenRequest>();

/** `what`: the pairing and everything the person chose, in a fixed order. */
export const openKey = (...what: unknown[]) => JSON.stringify(what);

/** The one still without an answer, and whether the computer has forgotten it by now. */
export function openRequest(key: string): (OpenRequest & { expired: boolean }) | undefined {
  const held = waiting.get(key);
  return held && { ...held, expired: Date.now() - held.at >= RECEIPT_LIFETIME_MS };
}

/** Sends `open` under the id kept for `key`, else a new one; forgets it once the computer answers. */
export async function openOnce<T>(
  machine: string, key: string, fields: Record<string, unknown>, images: string[],
  options: { device?: string; capability?: string },
): Promise<T> {
  let held = openRequest(key);
  if (!held || held.expired) {
    held = { request: requestId(), fields, images, at: Date.now(), expired: false };
    waiting.set(key, held);
  }
  try {
    // The host compares every original field, including an omitted space, on a retry.
    const reply = await write<T>(machine, 'open', { ...held.fields, request: held.request }, options);
    waiting.delete(key);
    return reply;
  } catch (e) {
    if (!(e instanceof UnknownWrite)) waiting.delete(key);
    throw e;
  }
}
