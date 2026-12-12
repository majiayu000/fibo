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
  const enabled = settings.push?.[pairing(m)];
  if (typeof enabled !== 'boolean') return 'off';
  if (!supported(m, peer)) return enabled ? (m.status === 'online' ? 'unsupported' : 'offline') : 'revoking';
  try {
    if (!current()) return 'failed';
    const result = enabled ? await obtain() : null;
    if (!current()) return 'failed';
    // Losing the OS permission must also stop the previous registration.
    const send = async (fields: Record<string, unknown>) => {
      const reply = await peer.request('push', fields);
      return current() && !!reply && typeof reply === 'object' && 'enabled' in reply && reply.enabled === fields.enabled;
    };
    if (!result) return await send({ enabled: false }) ? 'off' : 'revoking';
    if (typeof result === 'string') {
      if (result === 'permission') await send({ enabled: false });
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
    return enabled ? 'failed' : 'revoking';
  }
}
