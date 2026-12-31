// Run in its own process: exercise the screen's handlers from the same render.
import { mock } from 'bun:test';
import type { ReactElement } from 'react';
import { rn } from '../rn';

const cells: unknown[] = [];
let slot = 0;
const once = (run: () => unknown) => {
  const i = slot++;
  if (!(i in cells)) cells[i] = run();
};
const React = await import('react');
mock.module('react', () => ({
  ...React,
  useCallback: (fn: unknown) => fn,
  useLayoutEffect: once,
  useEffect: once,
  useState: (initial: unknown) => {
    const i = slot++;
    if (!(i in cells)) cells[i] = initial;
    return [cells[i], (value: unknown) => {
      cells[i] = typeof value === 'function' ? value(cells[i]) : value;
    }];
  },
  useRef: (initial: unknown) => {
    const i = slot++;
    return cells[i] ??= { current: initial };
  },
}));
mock.module('react-native', () => rn({
  ActivityIndicator: 'spinner', Pressable: 'press', ScrollView: 'scroll', Text: 'text',
  View: 'view', FlatList: 'files', StyleSheet: { create: (s: unknown) => s },
}));
mock.module('expo-router', () => ({
  useIsFocused: () => true,
  useLocalSearchParams: () => ({ machine: 'm', terminal: 't' }),
}));
const machine = { id: 'm', link: { device: 'D1' }, status: 'online', cards: [{ id: 't', session: 's', phase: 'idle' }] };
const writes: unknown[][] = [];
const saved: unknown[] = [];
const errors: string[] = [];
let finish!: (fail: boolean, held?: 'held') => void;
mock.module('../../src/remote/selectors', () => ({
  useHubSelector: (select: (state: unknown) => unknown) => select({ machines: [machine] }),
  shallowEqual: () => false,
}));
mock.module('../../src/remote/hub', () => ({
  supports: () => true, NOT_YET: '',
  getMachine: () => machine,
  remote: () => ({ request: async () => ({ cwd: '/dir', files: [{ path: 'a.ts' }] }) }),
  write: (host: string, op: string, fields: Record<string, unknown>) => {
    if (op !== 'send') throw Error('unexpected write');
    writes.push([host, { id: fields.terminal, session: fields.session }, fields.text]);
    return new Promise((resolve, reject) => {
      finish = (fail, held) => fail ? reject(Error('declined')) : resolve(held ? { draft: 'unfinished' } : {});
    });
  },
}));
mock.module('../../src/store/reviewed', () => ({ useReviewed: () => ({ has: () => false, toggle: () => {} }) }));
mock.module('../../src/actions', () => ({
  oops: (message: string) => errors.push(message),
}));
mock.module('../../src/store/outbox', () => ({
  unsent: () => saved,
  enqueue: async (row: unknown) => { saved.push(row); },
}));
mock.module('../../src/ui/kit', () => ({
  Btn: 'btn', Nav: 'nav', Notice: 'notice', useBottom: () => 0, TITLE_WEIGHT: '600', mono: 'mono',
}));
mock.module('../../src/ui/icons', () => ({ Icon: 'icon' }));
mock.module('../../src/ui/sheets', () => ({ SayDialog: 'dialog' }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}), clock: String }));
mock.module('../../src/ui/status', () => ({ tilde: (s: string) => s }));
mock.module('../../src/i18n', () => ({ tr: (s: string) => s, notUi: (s: string) => s, tk: (s: string) => s }));
const { default: DiffScreen } = await import('../../src/app/diff');

type Props = {
  children?: unknown; label?: string; visible?: boolean; disabled?: boolean; busy?: boolean;
  onPress: () => void; onClose: () => void; onSend: (text: string) => void;
};
function draw() {
  slot = 0;
  const controls: Record<string, Props> = {};
  function see(node: unknown): void {
    if (Array.isArray(node)) return node.forEach(see);
    if (!node || typeof node !== 'object' || !('props' in node)) return;
    const { type, props } = node as ReactElement<Props>;
    if (type === 'btn' && props.label) controls[props.label] = props;
    if (type === 'dialog') controls.dialog = props;
    see(props.children);
  }
  const screen = DiffScreen();
  see((screen.type as (p: unknown) => unknown)(screen.props));
  return controls;
}
const flush = () => new Promise((done) => setTimeout(done, 0));
const disabled = () => {
  const ui = draw();
  return [!!ui['要求修改'].disabled, !!ui['让它提交'].disabled];
};
draw();
await flush();
const first = draw();
first['让它提交'].onPress();
first['让它提交'].onPress();
const commitPending = disabled();
finish(true);
await flush();
const retry = disabled();
const second = draw();
second['要求修改'].onPress();
const edit = draw().dialog;
if (!edit.visible) throw Error('missing change request dialog');
edit.onSend('fix title');
edit.onSend('fix title');
edit.onClose();
const changePending = disabled();
// SayDialog resets its text when reopened. Keep this instance visible throughout
// the request so a rejected edit can be retried without retyping it.
const pending = draw().dialog;
if (!pending.visible || !pending.busy) throw Error('the pending edit closed its dialog');
finish(true);
await flush();
const rejected = draw().dialog;
if (!rejected.visible || rejected.busy) throw Error('the rejected edit is no longer editable');
if (errors.pop() !== 'declined') throw Error('the rejection was not shown');
writes.pop();
rejected.onSend('fix title');
finish(false);
await flush();
if (draw().dialog.visible) throw Error('the saved edit did not close');
const ready = disabled();
draw()['要求修改'].onPress();
draw().dialog.onClose();
draw()['让它提交'].onPress();
finish(false);
await flush();
const before = errors.length;
draw()['让它提交'].onPress();
finish(false, 'held');
await flush();
const held = errors.splice(before);
writes.pop();
draw()['让它提交'].onPress();
await flush();
const queued = errors.splice(before);
if (saved.length !== 2) throw Error('the held and queued feedback should both be saved');

// The original editor may still receive a tap before React commits the new pairing.
// Neither a live send nor an outbox save may see this text under the new device.
const oldKey = DiffScreen().key;
const count = writes.length;
const oldCommit = draw()['让它提交'];
draw()['要求修改'].onPress();
const oldDialog = draw().dialog;
machine.link = { device: 'D2' };
oldDialog.onSend('feedback from D1');
await flush();
if (writes.length !== count || saved.length !== 2) throw Error('old feedback reached delivery after a pairing change');
if (!errors.pop()?.includes('配对')) throw Error('the pairing change was not explained');
oldDialog.onClose();
machine.status = 'offline';
oldCommit.onPress();
await flush();
if (writes.length !== count || saved.length !== 2) throw Error('old commit request reached delivery after a pairing change');
if (!errors.pop()?.includes('配对')) throw Error('the pairing change was not explained');
machine.status = 'online';
if (DiffScreen().key === oldKey) throw Error('the replacement pairing reused the previous editor');
console.log(JSON.stringify({ held, queued, writes, errors, commitPending, retry, changePending, ready, end: disabled() }));
