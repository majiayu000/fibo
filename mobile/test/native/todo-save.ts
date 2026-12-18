// Isolated by todo-save.test.ts. Exercise both handlers from the same render.
import { mock } from 'bun:test';
import type { ReactElement } from 'react';
import { rn } from '../rn';

const cells: unknown[] = [];
let slot = 0;
let focused = false;
const React = await import('react');
mock.module('react', () => ({
  ...React,
  useState: (initial: unknown) => {
    const i = slot++;
    if (!(i in cells)) cells[i] = initial;
    return [cells[i], (next: unknown) => { cells[i] = next; }];
  },
  useRef: (initial: unknown) => {
    const i = slot++;
    return cells[i] ??= { current: initial };
  },
  useCallback: (fn: unknown) => fn,
  useEffect: (run: () => void) => run(),
}));
mock.module('react-native', () => rn({
  Pressable: 'chip', ScrollView: 'scroll', Text: 'text', TextInput: 'input', View: 'view',
  StyleSheet: { create: (styles: unknown) => styles },
}));
let backs = 0;
let errors = 0;
mock.module('expo-router', () => ({
  router: { back: () => backs++ },
  useFocusEffect: (run: () => void) => {
    if (!focused) { focused = true; run(); }
  },
}));
const machine = { id: 'm', link: { device: 'd' }, spaces: { s: 'Space' } };
const writes: unknown[][] = [];
let reject = true;
mock.module('../../src/remote/hub', () => ({
  getMachine: () => machine, useHub: () => ({ machines: [machine] }), supports: () => true,
  write: async (...args: unknown[]) => {
    writes.push(args);
    if (reject) throw new Error('refused');
  },
  refresh: async () => {},
}));
mock.module('../../src/actions', () => ({ oops: () => errors++ }));
mock.module('../../src/i18n', () => ({ tr: (s: string) => s }));
mock.module('../../src/ui/kit', () => ({ Label: 'label', Nav: 'nav', Wide: 'save', noOutline: {} }));
mock.module('../../src/ui/keyboard', () => ({ KeyboardSafe: 'safe', useBottomOverKeyboard: () => 0 }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}) }));
const { default: TodoNew } = await import('../../src/app/todonew');

type Props = {
  children?: unknown; editable?: boolean; disabled?: boolean;
  onChangeText: (value: string) => void;
  onSubmitEditing: () => Promise<void>;
  onPress: () => Promise<void>;
};
function render() {
  slot = 0;
  const inputs: Props[] = [];
  const buttons: Props[] = [];
  function walk(value: unknown) {
    if (Array.isArray(value)) { value.forEach(walk); return; }
    if (!value || typeof value !== 'object' || !('props' in value)) return;
    const el = value as ReactElement<Props>;
    if (el.type === 'input') inputs.push(el.props);
    if (el.type === 'save') buttons.push(el.props);
    walk(el.props.children);
  }
  walk(TodoNew());
  return { inputs, save: buttons[0], editable: inputs.map(p => p.editable !== false) };
}

render(); // Select the initial space.
const initial = render();
initial.inputs[0].onChangeText('  test  ');
initial.inputs[1].onChangeText('  note  ');
const form = render();
const first = Promise.all([form.inputs[0].onSubmitEditing(), form.save.onPress()]);
const pending = render();
await first;
const retry = render();
reject = false;
await Promise.all([retry.save.onPress(), retry.inputs[0].onSubmitEditing()]);
console.log(JSON.stringify({
  pending: pending.editable, disabled: pending.save.disabled,
  retry: retry.editable, enabled: !retry.save.disabled, writes, errors, backs,
}));
