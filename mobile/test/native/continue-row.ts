// The real row, drawn once per card, with only what it reaches outside itself replaced.
import { mock } from 'bun:test';
import { rn } from '../rn';

const React = await import('react');
mock.module('react', () => ({ ...React, useState: (v: unknown) => [v, () => undefined] }));
mock.module('react-native', () => rn({ Text: 'Text', View: 'View' }));
const told: string[] = [];
mock.module('../../src/actions', () => ({ oops: (m: string) => told.push(m) }));
mock.module('../../src/ui/kit', () => ({ Switch: 'Switch' }));
mock.module('../../src/ui/theme', () => ({ useTheme: () => ({}) }));
const calls: unknown[] = [];
let refuse = false;
mock.module('../../src/remote/hub', () => ({
  refresh: async () => { calls.push('refresh'); },
  write: async (...a: unknown[]) => { calls.push(a); if (refuse) throw new Error('来不及改了'); },
}));
const { ContinueRow } = await import('../../src/ui/continuerow');

type Node = { type?: unknown; props?: Record<string, unknown> };
const all = (n: unknown): Node[] => Array.isArray(n) ? n.flatMap(all) : n && typeof n === 'object' ? [n as Node, ...all((n as Node).props?.children)] : [];
const draw = (continue_after: unknown, can = true, turn: string | null = 'k1') => {
  const nodes = all(ContinueRow({ machine: 'mac', device: 'pair', can, card: { id: 't', session: 's', turn, continue_after } } as never));
  return { box: nodes.find((n) => n.type === 'Switch')?.props, line: nodes.filter((n) => n.type === 'Text').map((n) => n.props?.children).at(-1) };
};
const offered = draw({ ticked: false, line: '额度预计 15:01 恢复' });
(offered.box!.onChange as (on: boolean) => void)(true);
await Bun.sleep(0);
const on = draw({ ticked: true, line: '约 15:01 接着做' });
refuse = true;
(on.box!.onChange as (on: boolean) => void)(false);
await Bun.sleep(0);
console.log(JSON.stringify({
  calls, told, on: on.box!.on,
  settled: draw({ ticked: null, line: '已发' }), viewOnly: draw({ ticked: false, line: '额度预计' }, false),
  noTurn: draw({ ticked: false, line: 'x' }, true, null), oldHost: draw(undefined),
}));
