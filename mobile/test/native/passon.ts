// The button, the start and the page, with only what they reach outside themselves replaced.
import { mock } from 'bun:test';
import { rn } from '../rn';
import '../lang';

const React = await import('react');
let states: unknown[] = [];
mock.module('react', () => ({
  ...React,
  useState: (v: unknown) => [states.length ? states.shift() : v, () => undefined],
  useRef: (v: unknown) => ({ current: v }),
  useEffect: () => undefined,
}));
mock.module('react-native', () => rn({ Text: 'Text', View: 'View', ScrollView: 'ScrollView', ActivityIndicator: 'ActivityIndicator' }));
let pushed: unknown;
let went: unknown;
let refreshing = '';
const params = { machine: 'mac', session: 's', turn: 'k1', to: 'codex' };
mock.module('expo-router', () => ({
  router: { push: (to: unknown) => { pushed = to; }, replace: (to: unknown) => { went = to; }, back: () => undefined },
  useLocalSearchParams: () => params,
}));
mock.module('../../src/ui/kit', () => ({ Btn: 'Btn', Nav: 'Nav', Notice: 'Notice', Wide: 'Wide', useBottom: () => 0 }));
mock.module('../../src/ui/continuerow', () => ({ ContinueRow: 'ContinueRow' }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}) }));
class RemoteError extends Error {}
mock.module('../../src/remote/client', () => ({ RemoteError }));
type M = { id: string; name: string; status: string; ops: string[]; role?: string; link: { device: string }; agentNames?: Record<string, string> };
const mac: M = { id: 'mac', name: 'Mac', status: 'online', ops: ['passon', 'passonstart'], role: 'full', link: { device: 'pair' }, agentNames: { codex: 'Codex' } };
let machines = [mac];
const calls: { op: string; fields: Record<string, unknown>; options: unknown }[] = [];
let fail: Error | null = null;
mock.module('../../src/remote/hub', () => ({
  NOT_YET: 'x',
  getMachine: () => machines[0],
  refresh: (_machine: string, terminal: string) => { refreshing = terminal; return new Promise<void>(() => {}); },
  remote: () => null,
  supports: (m: M | undefined, op: string) => !!m && m.status === 'online' && m.ops.includes(op),
  useHub: () => ({ machines }),
  write: async (_m: string, op: string, fields: Record<string, unknown>, options: unknown) => {
    calls.push({ op, fields, options });
    if (fail) throw fail;
    return { terminal: 't9' };
  },
}));
const { UnknownWrite } = await import('../../src/remote/named');
const { startHandover } = await import('../../src/remote/passOn');
const { AfterLimit } = await import('../../src/ui/afterlimit');
const { default: PassOn } = await import('../../src/app/passon');

type Node = { type?: unknown; props?: Record<string, unknown> };
const all = (n: unknown): Node[] => Array.isArray(n) ? n.flatMap(all) : n && typeof n === 'object' ? [n as Node, ...all((n as Node).props?.children)] : [];
const buttons = (m: unknown, card: unknown) => all(AfterLimit({ m, card } as never)).filter((n) => n.type === 'Btn');
const card = { id: 't', session: 's', turn: 'k1', pass_on: ['codex'] };
const labels = (m: unknown, c: unknown) => buttons(m, c).map((b) => b.props!.label);
const offered = buttons(mac, card);
(offered[0].props!.onPress as () => void)();

const start = { session: 's', turn: 'k1', to: 'codex', text: 'all of it' };
const ids = () => calls.map((c) => c.fields.request);
const attempt = (more = {}) => startHandover('mac', 'pair', { ...start, ...more }).catch(() => undefined);
fail = new UnknownWrite('?');
await attempt();
fail = null;
const terminal = await attempt();
fail = new Error('refused');
await attempt();
await attempt();
await attempt({ text: 'other' });
const [a, b, c, d, e] = ids();
// The new Agent wrote on the todo meanwhile, so the page reads other words: still the first start.
fail = new UnknownWrite('?');
await attempt();
fail = null;
await attempt({ text: 'with its progress' });
const [lost, again] = calls.slice(-2).map((x) => x.fields);
const sameStart = lost.request === again.request && again.text === start.text;
const { request: _request, ...sent } = calls[1].fields;
fail = null;

const page = (m: M, ...given: unknown[]) => {
  machines = [m];
  states = given;
  const outer = PassOn() as Node;
  const nodes = all((outer.type as (p: unknown) => Node)(outer.props));
  const wide = nodes.find((n) => n.type === 'Wide');
  return { wide, text: nodes.some((n) => n.props?.children === 'all of it'), why: nodes.find((n) => n.type === 'Notice')?.props?.text };
};
const read = { agents: [{ id: 'codex', name: 'Codex' }], text: 'all of it' };
const [empty, loaded, away, viewOnly] = [
  page(mac, null, '', 0, 'codex', false),
  page(mac, read, '', 0, 'codex', false),
  page({ ...mac, status: 'offline' }, read, '', 0, 'codex', false),
  page({ ...mac, role: 'view', ops: [] }, null, '', 0, 'codex', false),
];
(loaded.wide!.props!.onPress as () => void)();
await Bun.sleep(5);
console.log(JSON.stringify({
  offered: offered.map((n) => n.props!.label),
  notOffered: {
    noCard: labels(mac, undefined),
    plain: labels(mac, { ...card, pass_on: [] }),
    oldHost: labels(mac, { ...card, pass_on: undefined }),
    oldHostOps: labels({ ...mac, ops: ['continueafter'] }, card),
    away: labels({ ...mac, status: 'offline' }, card),
    noTurn: labels(mac, { ...card, turn: null }),
  },
  pushed,
  sameId: a === b,
  newAfterRefusal: b !== c && c !== d,
  newForOtherWords: d !== e,
  sameStart,
  sent,
  options: calls[1].options,
  terminal,
  page: {
    loading: { start: !!empty.wide, text: empty.text },
    read: { start: !!loaded.wide, text: loaded.text, label: loaded.wide!.props!.label },
    away: { start: !!away.wide, disabled: away.wide!.props!.disabled, text: away.text },
    viewOnly: { start: !!viewOnly.wide, why: viewOnly.why },
    went, refreshing,
  },
}));
