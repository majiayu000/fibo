// Paired machines, each its pairing link. The link holds this device's key, so it lives
// in the Keychain / Keystore (expo-secure-store), one entry per machine to stay under the
// ~2 KB some iOS versions accept per value. On web, used only to try the UI in a browser,
// it falls back to localStorage.
import { type Link, linkText, parseLink } from '../remote/link';
import { deepEqual } from '../remote/equal';
import { kv as store } from './kv';
import { tr } from '../i18n';

const INDEX = 'mooring.machines';
const entry = (id: string) => `mooring.machine.${id.replace(/[^A-Za-z0-9._-]/g, '_')}`;

/** A machine is known by its id; a link without one (older machines) by its device. */
export const machineId = (l: Link) => l.machine || `device-${l.device}`;

async function ids(): Promise<string[]> {
  const value: unknown = JSON.parse((await store.get(INDEX)) ?? '[]');
  if (!Array.isArray(value) || !value.every((id) => typeof id === 'string')) throw new Error(tr('本地数据格式不正确'));
  return value;
}

// The index and its entries must be read and changed as one operation in this app.
let pending: Promise<unknown> = Promise.resolve();
function inOrder<T>(operation: () => Promise<T>): Promise<T> {
  const current = pending.then(operation);
  pending = current.catch(() => undefined);
  return current;
}

export function loadMachines(): Promise<Link[]> {
  return inOrder(async () => {
    const out: Link[] = [];
    for (const id of await ids()) {
      const text = await store.get(entry(id));
      if (!text) continue;
      try {
        out.push(parseLink(text));
      } catch {
        // A link this version cannot read is skipped, not deleted.
      }
    }
    return out;
  });
}

/** Pairing the same machine again replaces its old link. */
export function saveMachine(link: Link): Promise<void> {
  return inOrder(async () => {
    const id = machineId(link);
    const all = await ids();
    await store.set(entry(id), linkText(link));
    if (all.includes(id)) return;
    try {
      await store.set(INDEX, JSON.stringify([...all, id]));
    } catch (error) {
      await store.del(entry(id)).catch(() => undefined);
      throw error;
    }
  });
}

/** Apply the relay list learned by a link only while that pairing is still saved. */
export function saveMachineRelays(link: Link): Promise<boolean> {
  return inOrder(async () => {
    const id = machineId(link);
    if (!(await ids()).includes(id)) return false;
    const raw = await store.get(entry(id));
    if (!raw) return false;
    const saved = parseLink(raw);
    if (saved.device !== link.device || saved.relay !== link.relay) return false;
    if (JSON.stringify(saved.alts ?? []) !== JSON.stringify(link.alts ?? [])) {
      await store.set(entry(id), linkText({ ...saved, alts: link.alts }));
    }
    return true;
  });
}

export function forgetMachine(id: string, expected?: Link): Promise<void> {
  return inOrder(async () => {
    const all = await ids();
    if (expected) {
      const current = parseLink((await store.get(entry(id))) ?? '');
      if (current.device !== expected.device || !deepEqual(current.key, expected.key)) {
        throw new Error(tr('未能移除这台电脑，请重试'));
      }
    }
    await store.set(INDEX, JSON.stringify(all.filter((x) => x !== id)));
    // The index controls what is restored. A cleanup failure cannot undo that removal
    // or leave the live machine usable after the phone has logically forgotten it.
    await store.del(entry(id)).catch(() => undefined);
  });
}
