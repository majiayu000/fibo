// The phone client against a real machine, run by the Rust test
// `the_js_phone_client_chats_through_a_real_relay` (fibo-host/tests/managed_session.rs):
//   bun test/phone-e2e.ts '<pairing link>' <terminal>
// Prints one JSON line of what it saw; the Rust side asserts on it and on the terminal.
import { Remote } from '../src/remote/client';
import { parseLink } from '../src/remote/link';

const [linkText, terminal] = process.argv.slice(2);
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const out: Record<string, unknown> = {};
const t0 = performance.now();
const link = parseLink(linkText);
const remote = await Remote.connect(link);
out.connect_ms = Math.round(performance.now() - t0);
// The device id names this phone for its writes' request ids, as the hub does.
const hello = await remote.request<{ role?: string; ops?: string[] }>('hello', { version: 2, client: link.device });
out.role = hello.role;
out.ops = hello.ops;
const events: string[] = [];
await remote.stream('events', {}, (m) => {
  if (m.type === 'event') {
    const ev = (m.event as { event?: string } | undefined)?.event;
    if (ev) events.push(ev);
  }
});
const list = await remote.request<{ terminals: { id: string }[] }>('list');
out.card = list.terminals.find((t) => t.id === terminal);
let page: any;
for (let i = 0; i < 100; i++) {
  page = await remote.request('chat', { terminal, limit: 50 });
  if (page.messages.length >= 2) break;
  await sleep(100);
}
out.before = page.messages.map((m: any) => `${m.role}:${m.text}`);
const last = page.messages.at(-1).seq;
const sent = performance.now();
// A queued message still belongs to its original conversation, even if its terminal
// is now running another one. Rejection must happen before any bytes are typed.
try {
  await remote.request('send', { terminal, session: 'previous-conversation', text: '不能串进新对话', enter: true, request: 'e2e-stale' });
} catch (e) {
  out.stale = (e as Error).message;
}
if (!String(out.stale).includes('原对话已离开')) throw new Error('stale conversation was not rejected');
const named = { terminal, session: page.session, text: '手机发来的话', enter: true, request: 'e2e-send-1' };
await remote.request('send', named);
out.send_ms = Math.round(performance.now() - sent);
let newer: any;
for (let i = 0; i < 100; i++) {
  newer = await remote.request('chat', { session: page.session, after: last });
  if (newer.messages.some((m: any) => m.role === 'agent')) break;
  await sleep(100);
}
out.reply_ms = Math.round(performance.now() - sent);
out.after = newer.messages.map((m: any) => `${m.role}:${m.text}`);
try {
  await remote.request('chat', {});
} catch (e) {
  out.bad = (e as Error).message;
}
out.events = events;
out.pong = await remote.request('ping');
remote.close();
// The answer was lost, say: a new connection sends the same request again.
const again = await Remote.connect(link);
await again.request('hello', { version: 2, client: link.device });
out.resent = await again.request('send', named);
await sleep(500);
again.close();
console.log(JSON.stringify(out));
process.exit(0);
