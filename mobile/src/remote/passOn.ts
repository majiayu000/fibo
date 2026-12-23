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

/** A start that may have arrived keeps its id, also when the page is left and opened again: the
 *  same words to the same Agent then get the first one's terminal, never a second. */
const unsure = new Map<string, string>();

export async function startHandover(
  machine: string,
  device: string | undefined,
  start: { session: string; turn: string; to: string; text: string },
): Promise<string | undefined> {
  const key = JSON.stringify([machine, device, start]);
  const request = unsure.get(key) ?? requestId();
  unsure.set(key, request);
  try {
    const ok = await write<{ terminal?: string }>(machine, 'passonstart', { ...start, request }, { device, capability: 'passonstart' });
    unsure.delete(key);
    return ok?.terminal;
  } catch (e) {
    if (!(e instanceof UnknownWrite)) unsure.delete(key);
    throw e;
  }
}
