// A new pairing must opt in, even when it replaced the same computer on the same phone.
// Persist this local consent key only. The Expo token is transient and stays out of settings.
import { hmac } from '@noble/hashes/hmac.js';
import { sha256 } from '@noble/hashes/sha2.js';
import { hex, utf8 } from '../remote/bytes';
import { websocketBase } from '../remote/link';
import type { Machine } from '../remote/types';
import type { Settings } from '../store/settings';
import type { Lang } from '../i18n';

export type Peer = {
  relay: string;
  ended: unknown;
  request(op: string, fields: Record<string, unknown>): Promise<unknown>;
};
export type Token = { token: string; project: string } | 'permission' | 'token' | 'build';
export type Status = 'off' | 'build' | 'permission' | 'token' | 'offline' | 'unsupported' | 'syncing' | 'registered' | 'failed' | 'revoking';

export function pairing(m: Machine) {
  const input = JSON.stringify([m.id, m.link.device]);
  return hex(hmac(sha256, m.link.key, utf8('fibo push consent 1:' + input)));
}

/** Stopping a previous subscription sends no token. The paired Noise channel can do
 * this on a local or alternate relay, even one that cannot forward notifications. */
export function canDisable(m: Machine, peer: Peer | null): peer is Peer {
  return !!peer && !peer.ended && m.status === 'online' && (m.ops.includes('pushdisable') || m.ops.includes('push'));
}

type Gate = { blocked: boolean; sending: Set<Promise<unknown>> };
const gates = new Map<string, Gate>();
function gate(key: string): Gate {
  let held = gates.get(key);
  if (!held) {
    held = { blocked: false, sending: new Set() };
    gates.set(key, held);
  }
  return held;
}

/** A permission prompt may outlive removal. Its original gate stays closed. */
export function registrationAllowed(key: string) {
  const held = gate(key);
  return () => !held.blocked;
}

async function disable(peer: Peer): Promise<boolean> {
  try {
    const reply = await peer.request('push', { enabled: false });
    return !peer.ended && !!reply && typeof reply === 'object' && 'enabled' in reply && reply.enabled === false;
  } catch {
    return false;
  }
}

type Detach = {
  current(): Machine | undefined;
  connection(): Peer | null;
  save(enabled: false | undefined): Promise<void>;
  confirmLocal(): Promise<boolean>;
};

/** Do not discard the ability to address the original pairing until its opt-out was
 * acknowledged, or the user explicitly accepted local removal without confirmation. */
export async function beforeDetach(m: Machine, ops: Detach): Promise<boolean> {
  const key = pairing(m);
  const held = gate(key);
  const same = () => {
    const original = ops.current();
    return original && pairing(original) === key ? original : undefined;
  };
  if (held.blocked || !same()) return false;
  held.blocked = true;
  try {
    await ops.save(false);
    // Already-sent writes must settle first. Token reads do not delay removal.
    await Promise.allSettled([...held.sending]);
    const original = same();
    if (!original) return false;
    const peer = ops.connection();
    const stopped = canDisable(original, peer) && await disable(peer) && ops.connection() === peer;
    if (!same()) return false;
    if (stopped) await ops.save(undefined);
    else if (!await ops.confirmLocal()) return false;
    return !!same();
  } finally {
    gates.delete(key);
  }
}

export function supported(m: Machine, peer: Peer | null): peer is Peer {
  if (!peer || peer.ended || m.status !== 'online' || !m.ops.includes('push') || !m.ops.includes('pushopen')) return false;
  try {
    return websocketBase(peer.relay).startsWith('wss://');
  } catch {
    return false;
  }
}

export function choice(settings: Settings, key: string, enabled: boolean | undefined): Settings {
  const push = { ...settings.push };
  if (enabled === undefined) delete push[key];
  else push[key] = enabled;
  return { ...settings, push };
}

export function validToken(token: unknown): token is string {
  return typeof token === 'string' && /^Expo(?:nent)?PushToken\[[A-Za-z0-9_-]{8,256}\]$/.test(token);
}

/** Synchronize only an explicit decision, on this exact connection. A pending removal never
 * needs a new permission or token. Do not surface SDK or server errors: both can echo tokens. */
export async function sync(
  m: Machine, peer: Peer | null, settings: Settings, language: Lang, utcOffset: number,
  obtain: () => Promise<Token>, current: () => boolean,
): Promise<Status> {
  const key = pairing(m);
  const held = gate(key);
  const enabled = settings.push?.[key];
  if (typeof enabled !== 'boolean') return 'off';
  if (held.blocked) return 'revoking';
  if (!enabled) {
    return canDisable(m, peer) && current() && await disable(peer) && current() ? 'off' : 'revoking';
  }
  if (!supported(m, peer)) return m.status === 'online' ? 'unsupported' : 'offline';
  try {
    if (!current()) return 'failed';
    const result = await obtain();
    if (held.blocked || !current()) return 'failed';
    // Losing the OS permission must also stop the previous registration.
    const send = async (fields: Record<string, unknown>) => {
      const pending = peer.request('push', fields);
      held.sending.add(pending);
      try {
        const reply = await pending;
        return !held.blocked && current() && !!reply && typeof reply === 'object' && 'enabled' in reply && reply.enabled === fields.enabled;
      } finally {
        held.sending.delete(pending);
      }
    };
    if (typeof result === 'string') {
      if (result === 'permission' && !await disable(peer)) return 'revoking';
      return result;
    }
    if (!validToken(result.token)) return 'token';
    // Whitelist every setting. In particular, never forward the whole settings store.
    const { approval, waiting, error, done, quiet } = settings.notify;
    if (![approval, waiting, error, done, quiet].every(v => typeof v === 'boolean')) return 'failed';
    return await send({
      enabled: true, token: result.token, project: result.project, notify: { approval, waiting, error, done, quiet },
      language, utc_offset: utcOffset,
    }) ? 'registered' : 'failed';
  } catch {
    return 'failed';
  }
}
