import { afterEach, expect, jest, test } from 'bun:test';
import { MAX_LINE_BYTES, Remote, REQUEST_TIMEOUT_MS, TRANSCRIBE_TIMEOUT_MS } from '../src/remote/client';
import { LocalClose } from '../src/remote/close';
import { CHUNK, Handshake, respond, type Channel } from '../src/remote/noise';
import { utf8 } from '../src/remote/bytes';

afterEach(() => { jest.useRealTimers(); });
function connected() {
  jest.useFakeTimers();
  jest.setSystemTime(1_000_000);
  const key = new Uint8Array(32);
  const hs = new Handshake(key);
  const host = respond(key, hs.first);
  const sent: Uint8Array[] = [];
  const ws = {
    send: (b: Uint8Array) => { sent.push(b); },
    close: () => {},
    onmessage: (_e: { data: unknown }) => {},
  };
  // Exercise the established connection with real Noise frames; the vectors cover handshake bytes.
  const r = new (Remote as unknown as new (ws: unknown, channel: Channel) => Remote)(ws, hs.finish(host.answer));
  return { r, sent, send: (b: unknown) => ws.onmessage({ data: b }), host: host.channel };
}

test('a slow upload continues across the original deadline while authenticated ACKs arrive', async () => {
  const { r, send, host } = connected();
  const pending = r.request('upload', { data: 'x'.repeat(8192) });
  for (let n = 0; n < 4; n++) {
    jest.advanceTimersByTime(8_000);
    send(host.ack(1024));
    expect(r.ended).toBeNull();
  }
  send(host.data(utf8('{"id":1,"ok":{"saved":true}}\n')));
  expect(await pending).toEqual({ saved: true });
});

test('a stalled upload ends only after a full interval without progress', async () => {
  const { r, send, host } = connected();
  const pending = r.request('upload', { data: 'x'.repeat(8192) }).catch((e: Error) => e);
  jest.advanceTimersByTime(8_000);
  send(host.ack(1024));
  jest.advanceTimersByTime(REQUEST_TIMEOUT_MS - 1);
  expect(r.ended).toBeNull();
  jest.advanceTimersByTime(1);
  expect(r.ended?.code).toBe(4408);
  expect((await pending as Error).message).toContain('传输进展');
});

test('partial reply DATA keeps the request alive until its JSON line finishes', async () => {
  const { r, send, host } = connected();
  const pending = r.request('chat');
  jest.advanceTimersByTime(8_000);
  send(host.data(utf8('{"id":1,"ok":')));
  jest.advanceTimersByTime(8_000);
  expect(r.ended).toBeNull();
  send(host.data(utf8('42}\n')));
  expect(await pending).toBe(42);
});

test('events from another terminal cannot keep an unanswered request alive', async () => {
  const { r, send, host } = connected();
  const pending = r.request('image').catch(e => e);
  jest.advanceTimersByTime(8_000);
  send(host.data(utf8('{"stream":99,"type":"event","event":{}}\n')));
  jest.advanceTimersByTime(2_000);
  expect(r.ended?.code).toBe(4408);
  expect(await pending).toBeInstanceOf(Error);
});

test('ACKs for later requests cannot renew a fully uploaded request', async () => {
  const { r, send, host } = connected();
  const pending = r.request('image').catch(e => e);
  send(host.ack(utf8('{"id":1,"op":"image"}\n').length));
  jest.advanceTimersByTime(8_000);
  const ping = r.request('ping');
  send(host.ack(utf8('{"id":2,"op":"ping"}\n').length));
  send(host.data(utf8('{"id":2,"ok":{}}\n')));
  await ping;
  jest.advanceTimersByTime(2_000);
  expect(r.ended?.code).toBe(4408);
  expect(await pending).toBeInstanceOf(Error);
});

test('a ping queued behind a long reply does not disconnect that progressing download', async () => {
  const { r, send, host } = connected();
  const chat = r.request('chat');
  const ping = r.request('ping');
  send(host.ack(utf8('{"id":1,"op":"chat"}\n{"id":2,"op":"ping"}\n').length));
  jest.advanceTimersByTime(8_000);
  send(host.data(utf8('{"id":1,"ok":{"text":"')));
  jest.advanceTimersByTime(8_000);
  expect(r.ended).toBeNull();
  send(host.data(utf8('done"}}\n{"id":2,"ok":{}}\n')));
  expect(await chat).toEqual({ text: 'done' });
  expect(await ping).toEqual({});
});

test('a request blocked behind a reply still expires when that reply stops arriving', async () => {
  const { r, send, host } = connected();
  const chat = r.request('chat').catch(e => e);
  const ping = r.request('ping').catch(e => e);
  jest.advanceTimersByTime(8_000);
  send(host.data(utf8('{"id":1,"ok":')));
  jest.advanceTimersByTime(10_000);
  expect(r.ended?.code).toBe(4408);
  expect(await chat).toBeInstanceOf(Error);
  expect(await ping).toBeInstanceOf(Error);
});

test('a long reply final frame gives the queued ping time to arrive in a separate frame', async () => {
  const { r, send, host } = connected();
  const chat = r.request('chat');
  const ping = r.request('ping').catch(e => e);
  jest.advanceTimersByTime(8_000);
  send(host.data(utf8('{"id":1,"ok":{"text":"')));
  jest.advanceTimersByTime(8_000);
  send(host.data(utf8('done"}}\n')));
  expect(await chat).toEqual({ text: 'done' });
  jest.advanceTimersByTime(8_000);
  expect(r.ended).toBeNull();
  send(host.data(utf8('{"id":2,"ok":{}}\n')));
  expect(await ping).toEqual({});
});

test('malformed JSON closes cleanly with 4400 instead of throwing out of onmessage', async () => {
  const { r, send, host } = connected();
  const pending = r.request('chat').catch((e) => e);
  expect(() => send(host.data(utf8('{not-json\n')))).not.toThrow();
  expect(r.ended?.code).toBe(4400);
  expect(await pending).toBeInstanceOf(Error);
});

test('unexpected non-binary frame closes cleanly with 4400', async () => {
  const { r, send } = connected();
  const pending = r.request('chat').catch((e) => e);
  expect(() => send('unexpected-text-frame')).not.toThrow();
  expect(r.ended?.code).toBe(4400);
  expect(await pending).toBeInstanceOf(Error);
});

test('multi-chunk reply assembles cleanly and coalesces ACKs across a burst', async () => {
  const { r, sent, send, host } = connected();
  const pending = r.request('chat');
  const sentBefore = sent.length;
  const payload = 'a'.repeat(20_000);
  const full = utf8(`{"id":1,"ok":{"text":"${payload}"}}\n`);
  // Deliver in 4 chunks within one tick: ACKs coalesce rather than sending one per chunk.
  for (let i = 0; i < full.length; i += 6000) {
    send(host.data(full.subarray(i, i + 6000)));
  }
  await Promise.resolve();
  expect(await pending).toEqual({ text: payload });
  const ackFrames = sent.length - sentBefore;
  expect(ackFrames).toBeGreaterThanOrEqual(1);
  expect(ackFrames).toBeLessThan(4);
});

test('an unterminated line past MAX_LINE_BYTES closes cleanly with 4400', async () => {
  const { r, send, host } = connected();
  const pending = r.request('chat').catch((e) => e);
  const chunk = new Uint8Array(CHUNK).fill(97); // 'a' with no newline
  const count = Math.ceil((MAX_LINE_BYTES + 1) / chunk.length);
  for (let i = 0; i < count && !r.ended; i++) {
    send(host.data(chunk));
  }
  expect(r.ended?.code).toBe(4400);
  expect(await pending).toBeInstanceOf(Error);
});

test('a request with a custom timeout survives past REQUEST_TIMEOUT_MS and resolves', async () => {
  const { r, send, host } = connected();
  const pending = r.request<{ text: string }>('transcribe', { audio: 'AAAA' }, TRANSCRIBE_TIMEOUT_MS);
  // Past the default 10 s timeout, well under the 60 s transcribe timeout.
  jest.advanceTimersByTime(45_000);
  expect(r.ended).toBeNull();
  send(host.data(utf8('{"id":1,"ok":{"text":"你好"}}\n')));
  expect(await pending).toEqual({ text: '你好' });
});

test('a request with a custom timeout closes with LocalClose.NO_PROGRESS once its own deadline passes', async () => {
  const { r } = connected();
  const pending = r.request('transcribe', { audio: 'AAAA' }, TRANSCRIBE_TIMEOUT_MS).catch((e: Error) => e);
  jest.advanceTimersByTime(TRANSCRIBE_TIMEOUT_MS - 1);
  expect(r.ended).toBeNull();
  jest.advanceTimersByTime(1);
  expect(r.ended?.code).toBe(LocalClose.NO_PROGRESS);
  expect(await pending).toBeInstanceOf(Error);
});

test('a long-timeout transcribe request does not break concurrent normal-timeout pings', async () => {
  const { r, send, host } = connected();
  const speech = r.request<{ text: string }>('transcribe', { audio: 'AAAA' }, TRANSCRIBE_TIMEOUT_MS);
  jest.advanceTimersByTime(15_000);
  const ping = r.request('ping');
  send(host.data(utf8('{"id":2,"ok":{}}\n')));
  expect(await ping).toEqual({});
  expect(r.ended).toBeNull();
  jest.advanceTimersByTime(15_000);
  send(host.data(utf8('{"id":1,"ok":{"text":"done"}}\n')));
  expect(await speech).toEqual({ text: 'done' });
});

test('primitive JSON values on the wire do not crash onmessage', async () => {
  const { r, send, host } = connected();
  const pending = r.request('ping');
  expect(() => send(host.data(utf8('null\n123\n"hi"\n')))).not.toThrow();
  expect(r.ended).toBeNull();
  send(host.data(utf8('{"id":1,"ok":{}}\n')));
  expect(await pending).toEqual({});
});
