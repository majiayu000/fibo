import { mock } from 'bun:test';
import type { ReactElement } from 'react';
import type { PressableProps } from 'react-native';
import type { Unsent } from '../../src/store/outbox';
import { rn } from '../rn';

const actions: string[][] = [];
const gesture: string[] = [];
mock.module('react-native', () => rn({ Pressable: 'fixture-pressable', View: 'fixture-view' }));
mock.module('../../src/ui/message', () => ({ Mine: 'fixture-bubble' }));
mock.module('../../src/ui/kit', () => ({ Btn: 'fixture-button' }));
let agreed = false;
mock.module('../../src/actions', () => ({
  confirm: async () => { actions.push(['asked']); return agreed; },
  oops: (message: string) => actions.push(['notice', message]),
}));
mock.module('../../src/store/outbox', () => ({
  retry: async (id: string) => { actions.push(['retry', id]); },
  join: async (id: string, instance: string) => { actions.push(['join', id, instance]); },
  drop: async (id: string) => {
    actions.push(['delete', id]);
    if (id === 'waiting') gesture.push('dequeued');
  },
}));

const { UnsentLine } = await import('../../src/ui/unsentLine');
const { setLanguage } = await import('../../src/i18n');
setLanguage('en');

const row = { machine: 'synthetic-host', terminal: 'synthetic-pane', session: 'synthetic-conversation',
  text: 'Queued text', error: 'Reason from the outbox', at: 1 };
const event = {} as Parameters<NonNullable<PressableProps['onPress']>>[0];
async function probe(item: Unsent, device?: string, online = true) {
  const onHoldChange = (held: boolean) => {
    if (item.id === 'waiting') gesture.push(held ? 'held' : 'released');
  };
  const { props } = UnsentLine({ item, device, online, onHoldChange }) as ReactElement<PressableProps & {
    children: ReactElement<{ text: string; note: string }>;
  }>;
  await props.onPress?.(event);
  await props.onLongPress?.(event);
  props.onPressOut?.(event);
  if (item.id === 'changed') {
    const action = (actionName: string) => ({ nativeEvent: { actionName } }) as Parameters<NonNullable<PressableProps['onAccessibilityAction']>>[0];
    await props.onAccessibilityAction?.(action('activate'));
    await props.onAccessibilityAction?.(action('delete'));
  }
  return {
    text: props.children.props.text, note: props.children.props.note, hint: props.accessibilityHint,
    action: !!props.onPress, label: props.accessibilityLabel, role: props.accessibilityRole,
    accessibilityActions: props.accessibilityActions,
  };
}

const same = await probe({ ...row, id: 'same', device: 'current' }, 'current');
const changed = await probe({ ...row, id: 'changed', device: 'previous' }, 'current');
const unknown = await probe({ ...row, id: 'unknown', device: null }, 'current');
const unpaired = await probe({ ...row, id: 'unpaired' });
const waiting = await probe({ ...row, id: 'waiting', device: 'current', error: undefined }, 'current', false);
const queued = await probe({ ...row, id: 'queued', device: 'current', error: undefined }, 'current');
const changedBeforeError = await probe({ ...row, id: 'changed-before-error', device: 'previous', error: undefined }, 'current');
const unknownBeforeError = await probe({ ...row, id: 'unknown-before-error', error: undefined }, 'current');
// A used-up id may mean the words are already there: only a yes sends them again.
const before = actions.length;
await probe({ ...row, id: 'spent', device: 'current', spent: true }, 'current');
agreed = true;
await probe({ ...row, id: 'spent', device: 'current', spent: true }, 'current');
const spent = actions.splice(before);
// Held over words in the computer's box: they show, and one button sends both.
const parts = (item: Partial<Unsent>, device: string) => {
  const { props } = UnsentLine({ online: true, item: { ...row, id: 'held', device: 'current', held: 'half a sentence', draftInstance: 'preview', ...item }, device, onHoldChange: () => undefined }) as ReactElement<{ children: ReactElement<any>[] }>;
  return props.children;
};
const [line, choice] = parts({}, 'current');
const button = choice.props.children.props;
await button.onPress();
await line.props.onPress(event);
const held = { note: line.props.children.props.note, button: button.label, actions: actions.splice(before), otherPairing: Array.isArray(parts({}, 'previous')), noInstance: Array.isArray(parts({ draftInstance: undefined }, 'current')) };
console.log(JSON.stringify({ held, spent, same, changed, unknown, unpaired, waiting, queued, changedBeforeError, unknownBeforeError, actions, gesture }));
