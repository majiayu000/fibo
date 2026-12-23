import { expect, test } from 'bun:test';
import type { Card } from '../src/remote/types';
import { rowDetail, stateLine, statusWord } from '../src/ui/status';

const card = (more: Partial<Card>): Card =>
  ({ id: 'a', space: 's', tab: '', cwd: '/w', phase: 'idle', agent: 'claude', status: 'error', status_label: '出错了', ...more }) as Card;

test('a turn a usage limit ended says so and when it renews, once', () => {
  const c = card({ doing: '额度用完 · 今天 22:20 恢复' });
  expect(stateLine(c)).toBe('额度用完 · 今天 22:20 恢复');
  expect(rowDetail(c)).toBe('claude');
  // Counts over the list stay in the computer's state word.
  expect(statusWord(c)).toBe('出错了');
});

test('an older computer, or an error it does not know, still reads 出错了', () => {
  expect(stateLine(card({}))).toBe('出错了');
  expect(stateLine(card({ doing: null }))).toBe('出错了');
});

test('what a running or finished turn does stays in the detail', () => {
  const run = card({ status: 'running', status_label: '在跑', doing: '运行 cargo test' });
  expect(stateLine(run)).toBe('在跑');
  expect(rowDetail(run)).toBe('运行 cargo test');
  const left = card({ status: 'review', status_label: '等你验收', doing: '后台留着 1 个服务' });
  expect(stateLine(left)).toBe('等你验收');
  expect(rowDetail(left)).toBe('后台留着 1 个服务');
});
