// 交给另一个 Agent 接着做: what the computer would tell it, and starting it. The computer writes
// the words and checks them again; the phone only shows them and sends back what was read.
import { remote, write } from './hub';
import { UnknownWrite, requestId } from './named';
import type { Handover } from './types';

/** It reads back through the old conversation, which can be long. */
const READ_TIMEOUT_MS = 30_000;

export async function readHandover(machine: string, session: string, turn: string): Promise<Handover | null> {
  return (await remote(machine)?.request<Handover>('passon', { session, turn }, READ_TIMEOUT_MS)) ?? null;
}

/** A start that may have arrived is sent again as it was, words and all, also when the page is
 *  left and opened again: it then gets the first one's terminal, never a second. The words read
 *  since may differ, as the new Agent writes its progress on the same todo. */
const unsure = new Map<string, { request: string; text: string }>();

export async function startHandover(
  machine: string,
  device: string | undefined,
  start: { session: string; turn: string; to: string; text: string },
): Promise<string | undefined> {
  const { session, turn, to } = start;
  const key = JSON.stringify([machine, device, session, turn, to]);
  const sent = unsure.get(key) ?? { request: requestId(), text: start.text };
  unsure.set(key, sent);
  try {
    const ok = await write<{ terminal?: string }>(machine, 'passonstart', { ...start, ...sent }, { device, capability: 'passonstart' });
    unsure.delete(key);
    return ok?.terminal;
  } catch (e) {
    if (!(e instanceof UnknownWrite)) unsure.delete(key);
    throw e;
  }
}
