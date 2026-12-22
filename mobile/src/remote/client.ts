// A client of one Fibo machine through a relay: the WebSocket, the Noise handshake,
// JSON lines both ways, ACKs, requests by id and streams. What
// `next/crates/fibo-relay/examples/phone.rs` does, for the app. Protocol shapes:
// the Keepline repo's `specs/extensions/remote-protocol.md` (not moved here).
import { tk, tr } from '../i18n';
import { text, utf8 } from './bytes';
import { type Link, linkUrl, relaysOf } from './link';
import { firstThrough } from './race';
import { Close, LocalClose, closeOutcome, unreachedText } from './close';
import { reachRelay } from './reach';
import { CHUNK, type Channel, Handshake } from './noise';

/** Why the connection ended, from the relay's or machine's close code (see `close.ts`). */
export type Ended = { code: number; reason: string };

export class RemoteError extends Error {
  /** The close code, when the socket closed with one before the connection was up. */
  constructor(
    message: string,
    readonly code?: number,
    readonly reason?: string,
    /** What exactly happened, for support; the message is what the person reads. */
    readonly detail?: string,
  ) {
    super(message);
  }
}

/** The computer itself answered no; anything else leaves open whether it got the request. */
export class Refused extends RemoteError {}

/** A dial whose socket ended without a close frame: nothing from the relay says why. */
const noCloseCode = (code: number | undefined) => code === undefined || code === 1005 || code === 1006;

/** The machine's handshake answer did not fit this phone's key. A key: say it with `tr`. */
const HANDSHAKE_FAILED = tk('电脑没认出这台手机，配对信息对不上。请在电脑的 Fibo 里点标题栏的手机图标，选「配对新手机」重新扫码');

/** What a close code means to the person holding the phone; the number stays for support. */
export const closeText = (code: number) => closeOutcome(code).text;

/** WebSocket.send's types want bytes over a plain ArrayBuffer, which these always are. */
const own = (b: Uint8Array) => b as Uint8Array<ArrayBuffer>;

/**
 * Maximum buffered bytes for a single newline-delimited JSON line before closing.
 * Requests sent to the host are capped at `protocol::MAX_LINE` (1 MiB), while host replies
 * such as a 50-message `chat` page with long code blocks or a large terminal snapshot can
 * exceed 1 MiB; 16 MiB accommodates long histories while bounding unbounded memory growth.
 */
export const MAX_LINE_BYTES = 16 * 1024 * 1024;
/** Flush coalesced ACKs immediately once this many bytes have arrived in one turn. */
const ACK_COALESCE_BYTES = 32 * 1024;

function toBytes(data: unknown): Uint8Array | null {
  if (data instanceof Uint8Array) return data;
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  return null;
}

type Pending = { resolve: (ok: unknown) => void; reject: (e: Error) => void; progressedAt: number; uploadEnd: number };
/** How long a request may go unanswered before the link counts as dead (plan stage 4). */
export const REQUEST_TIMEOUT_MS = 10_000;
/** Timeout for long-running local inference RPCs such as whisper `transcribe`. */
export const TRANSCRIBE_TIMEOUT_MS = 60_000;
/** How often a quiet connection asks `ping`, so a dead link shows within a heartbeat. */
export const HEARTBEAT_MS = 15_000;
export type StreamMessage = { stream?: number; type?: string; reason?: string; [key: string]: unknown };
type StreamHandler = (message: StreamMessage) => void;

export class Remote {
  private nextId = 1;
  private pending = new Map<number, Pending>();
  private streams = new Map<number, StreamHandler>();
  private chunks: Uint8Array[] = [];
  private buffered = 0;
  private endedHandlers: ((e: Ended) => void)[] = [];
  ended: Ended | null = null;
  private sentBytes = 0;
  private acknowledgedBytes = 0;
  private unacked = 0;
  private ackScheduled = false;

  private constructor(
    private ws: WebSocket,
    private channel: Channel,
    readonly relay: string,
  ) {
    ws.onmessage = (ev) => {
      const bytes = toBytes(ev.data);
      if (!bytes) {
        this.end({ code: Close.BAD_MESSAGE, reason: 'unexpected frame' });
        this.ws.close(Close.BAD_MESSAGE, 'unexpected frame');
        return;
      }
      this.receive(bytes);
    };
    ws.onclose = (ev) => this.end({ code: ev.code, reason: ev.reason });
    ws.onerror = () => undefined;
  }

  /** [`connect`] through every relay the link names at once; the first handshake done wins. */
  static connectAny(link: Link, timeoutMs = 10_000): Promise<Remote> {
    return firstThrough(relaysOf(link).map((relay) => () => Remote.connect({ ...link, relay }, timeoutMs)));
  }

  /** Races read-only setup as well as transport, then shuts down all losing connections. */
  static async connectReady<T>(link: Link, prepare: (remote: Remote) => Promise<T>, signal: AbortSignal) {
    const handshakes = new AbortController();
    const pending = new Set<Remote>();
    const cancel = () => {
      handshakes.abort();
      for (const remote of pending) remote.close();
      pending.clear();
    };
    signal.addEventListener('abort', cancel, { once: true });
    if (signal.aborted) cancel();
    try {
      const winner = await firstThrough(relaysOf(link).map((relay) => async () => {
        const remote = await Remote.connect({ ...link, relay }, undefined, handshakes.signal);
        if (handshakes.signal.aborted) {
          remote.close();
          throw new RemoteError(tr('连接已断开'));
        }
        pending.add(remote);
        const close = () => { if (pending.delete(remote)) remote.close(); };
        try {
          const value = await prepare(remote);
          if (remote.ended) throw new RemoteError(tr('连接已断开'));
          return { remote, value, close };
        } catch (error) {
          const ended = remote.ended;
          close();
          if (ended) throw new RemoteError(closeOutcome(ended.code, ended.reason).text, ended.code, ended.reason);
          throw error;
        }
      }));
      pending.delete(winner.remote);
      return winner;
    } finally {
      signal.removeEventListener('abort', cancel);
      cancel();
    }
  }

  /** Opens the WebSocket and finishes the handshake; `hello` is the caller's first request. */
  static connect(link: Link, timeoutMs = 10_000, signal?: AbortSignal): Promise<Remote> {
    return new Promise((resolve, reject) => {
      if (signal?.aborted) return reject(new RemoteError(tr('连接已断开')));
      const ws = new WebSocket(linkUrl(link));
      ws.binaryType = 'arraybuffer';
      const hs = new Handshake(link.key);
      const stopped = () => {
        cleanup();
        ws.onclose = null;
        ws.close(1000);
        reject(new RemoteError(tr('连接已断开')));
      };
      const cleanup = () => {
        clearTimeout(timer);
        signal?.removeEventListener('abort', stopped);
      };
      const timer = setTimeout(() => {
        cleanup();
        ws.close();
        reject(new RemoteError(tr('连接超时')));
      }, timeoutMs);
      signal?.addEventListener('abort', stopped, { once: true });
      ws.onopen = () => ws.send(own(hs.first));
      ws.onmessage = (ev) => {
        cleanup();
        try {
          const bytes = toBytes(ev.data);
          if (!bytes) throw new Error('unexpected non-binary handshake frame');
          resolve(new Remote(ws, hs.finish(bytes), link.relay));
        } catch (e) {
          ws.close();
          // The machine answered with a key this phone does not share: the pairing no longer matches.
          reject(new RemoteError(tr(HANDSHAKE_FAILED), undefined, undefined, `handshake: ${(e as Error).message}`));
        }
      };
      ws.onclose = (ev) => {
        cleanup();
        if (!noCloseCode(ev.code)) {
          reject(new RemoteError(closeOutcome(ev.code, ev.reason).text, ev.code, ev.reason));
          return;
        }
        // The socket failed before any close frame (1006 on a phone, whatever the HTTP status):
        // the relay's health check says whether the relay or the computer is the one away.
        const detail = `close ${ev.code}${ev.reason ? `: ${ev.reason}` : ''}`;
        // A browser (the web build) may not read another site's answer; it only tries the UI.
        const ask = (globalThis as { document?: unknown }).document === undefined ? reachRelay(link.relay) : Promise.resolve('unknown' as const);
        ask.then((reach) => reject(new RemoteError(unreachedText(reach), undefined, ev.reason, `${detail}; relay ${reach}`)));
      };
      ws.onerror = () => undefined;
    });
  }

  /**
   * One request; resolves with `ok`, rejects with the machine's `error`. No answer within
   * `timeoutMs` (default REQUEST_TIMEOUT_MS) without progress on its upload or reply ends
   * the link, so the hub reconnects instead of showing answers that never come. Other
   * streams cannot renew it.
   */
  request<T = unknown>(
    op: string,
    fields: Record<string, unknown> = {},
    timeoutMs = REQUEST_TIMEOUT_MS,
  ): Promise<T> {
    if (this.ended) return Promise.reject(new RemoteError(tr('连接已断开')));
    const id = this.nextId++;
    return new Promise<T>((resolve, reject) => {
      const line = utf8(JSON.stringify({ ...fields, id, op }) + '\n');
      this.sentBytes += line.length;
      const check = () => {
        if (!this.pending.has(id)) return;
        const left = timeoutMs - (Date.now() - pending.progressedAt);
        if (left > 0) { timer = setTimeout(check, left); return; }
        this.end({ code: LocalClose.NO_PROGRESS, reason: 'no progress' });
        this.ws.close();
      };
      let timer = setTimeout(check, timeoutMs);
      const done = () => clearTimeout(timer);
      const pending: Pending = {
        progressedAt: Date.now(),
        uploadEnd: this.sentBytes,
        resolve: (ok) => (done(), resolve(ok as T)),
        reject: (e) => (done(), reject(e)),
      };
      this.pending.set(id, pending);
      this.send(line);
    });
  }

  /** Opens `events` or `watch`; `onMessage` gets each stream message until it ends. */
  async stream(
    op: 'events' | 'watch',
    fields: Record<string, unknown>,
    onMessage: StreamHandler,
  ): Promise<{ stream: number; close: () => Promise<void> }> {
    const id = this.nextId;
    this.streams.set(id, onMessage);
    try {
      const ok = await this.request<{ stream: number }>(op, fields);
      return { stream: ok.stream, close: () => this.request<void>('close', { stream: ok.stream }) };
    } catch (e) {
      this.streams.delete(id);
      throw e;
    }
  }

  onEnded(handler: (e: Ended) => void) {
    if (this.ended) handler(this.ended);
    else this.endedHandlers.push(handler);
  }

  close() {
    this.ws.close(1000);
  }

  private send(line: Uint8Array) {
    for (let at = 0; at < line.length; at += CHUNK) {
      this.ws.send(own(this.channel.data(line.subarray(at, at + CHUNK))));
    }
  }

  private queueAck(n: number) {
    if (n <= 0 || this.ended) return;
    this.unacked += n;
    if (this.unacked >= ACK_COALESCE_BYTES) {
      this.flushAck();
    } else if (!this.ackScheduled) {
      this.ackScheduled = true;
      queueMicrotask(() => {
        this.ackScheduled = false;
        this.flushAck();
      });
    }
  }

  private flushAck() {
    if (this.ended || this.unacked <= 0) return;
    const n = this.unacked;
    this.unacked = 0;
    this.ws.send(own(this.channel.ack(n)));
  }

  private headPrefix(limit: number): string {
    if (this.buffered === 0) return '';
    const len = Math.min(limit, this.buffered);
    const out = new Uint8Array(len);
    let off = 0;
    for (const part of this.chunks) {
      const take = Math.min(part.length, len - off);
      out.set(part.subarray(0, take), off);
      off += take;
      if (off >= len) break;
    }
    return text(out);
  }

  private receive(sealed: Uint8Array) {
    let message;
    try {
      message = this.channel.open(sealed);
    } catch {
      // A message this channel cannot open means the stream is broken; start over.
      this.end({ code: 4000, reason: 'undecryptable' });
      this.ws.close(4000, 'undecryptable');
      return;
    }
    if (message.kind === 'ack') {
      const until = Math.min(this.sentBytes, this.acknowledgedBytes + message.n);
      if (until > this.acknowledgedBytes) {
        // Ordered bytes ahead of this request also have to arrive first. Once its whole
        // line is acknowledged, ACKs for later requests must never extend its deadline.
        for (const p of this.pending.values()) {
          if (this.acknowledgedBytes < p.uploadEnd) p.progressedAt = Date.now();
        }
        this.acknowledgedBytes = until;
      }
      return;
    }
    this.queueAck(message.bytes.length);
    const chunk = message.bytes;
    let continued = this.buffered > 0;
    let finishedReply = false;
    let start = 0;
    while (start < chunk.length) {
      const nl = chunk.indexOf(10, start);
      if (nl < 0) {
        const tail = start === 0 ? chunk : chunk.subarray(start);
        if (this.buffered + tail.length > MAX_LINE_BYTES) {
          this.end({ code: Close.BAD_MESSAGE, reason: 'line too large' });
          this.ws.close(Close.BAD_MESSAGE, 'line too large');
          return;
        }
        this.chunks.push(tail);
        this.buffered += tail.length;
        break;
      }
      const seg = chunk.subarray(start, nl);
      if (this.buffered + seg.length > MAX_LINE_BYTES) {
        this.end({ code: Close.BAD_MESSAGE, reason: 'line too large' });
        this.ws.close(Close.BAD_MESSAGE, 'line too large');
        return;
      }
      let raw: Uint8Array;
      if (this.chunks.length === 0) {
        raw = seg;
      } else {
        raw = new Uint8Array(this.buffered + seg.length);
        let off = 0;
        for (const part of this.chunks) {
          raw.set(part, off);
          off += part.length;
        }
        raw.set(seg, off);
        this.chunks = [];
        this.buffered = 0;
      }
      start = nl + 1;
      const line = text(raw);
      if (line.trim()) {
        let value: unknown;
        try {
          value = JSON.parse(line);
        } catch {
          this.end({ code: Close.BAD_MESSAGE, reason: 'bad json' });
          this.ws.close(Close.BAD_MESSAGE, 'bad json');
          return;
        }
        const replyId = value !== null && typeof value === 'object' ? (value as Record<string, unknown>).id : undefined;
        if (continued && typeof replyId === 'number' && this.pending.has(replyId)) finishedReply = true;
        this.line(value);
        if (this.ended) return;
      }
      continued = false;
    }
    // The host writes each reply as one whole JSON line. While a known reply is still
    // arriving, the other pending replies are blocked behind it too. Complete replies
    // and terminal stream events do not extend another request's deadline.
    const id = /^\s*\{\s*"id"\s*:\s*(\d+)\s*,/.exec(this.headPrefix(64))?.[1];
    const receiving = id === undefined ? undefined : this.pending.get(Number(id));
    // Its final frame also releases the queue; the next reply may be in a later frame.
    if (message.bytes.length && (receiving || finishedReply)) {
      for (const p of this.pending.values()) p.progressedAt = Date.now();
    }
  }

  private line(m: unknown) {
    if (!m || typeof m !== 'object') return;
    const msg = m as Record<string, unknown>;
    if (typeof msg.stream === 'number') {
      const handler = this.streams.get(msg.stream);
      if (msg.type === 'end') this.streams.delete(msg.stream);
      handler?.(msg as StreamMessage);
      return;
    }
    const p = typeof msg.id === 'number' ? this.pending.get(msg.id) : undefined;
    if (!p) return;
    this.pending.delete(msg.id as number);
    if ('ok' in msg) p.resolve(msg.ok);
    else p.reject(new Refused(typeof msg.error === 'string' ? msg.error : String(msg.error ?? '')));
  }

  private end(e: Ended) {
    if (this.ended) return;
    this.ended = e;
    this.unacked = 0;
    this.chunks = [];
    this.buffered = 0;
    for (const p of this.pending.values()) p.reject(new RemoteError(closeOutcome(e.code, e.reason).text));
    this.pending.clear();
    for (const h of this.streams.values()) h({ type: 'end', reason: e.reason || String(e.code) });
    this.streams.clear();
    for (const h of this.endedHandlers) h(e);
  }
}
