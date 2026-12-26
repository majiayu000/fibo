// Driven by remote::consistency_tests::host_and_phone. These are actual serialized
// list replies. Keep expected outcomes independent of the production selectors.
import { appendFileSync } from 'node:fs';
import { listed } from '../src/remote/snapshot';
import type { ListReply, Machine, Todo } from '../src/remote/types';
import { arrange, shelve } from '../src/ui/inbox';
import { shelveTodos } from '../src/ui/todos';

type SessionCase = { state: string; label: string; session: string; needs: boolean; phase: string; column: string | null; list: ListReply };
type TodoCase = { state: string; label: string; rank: number; todos: Todo[] };
const { sessions, todos }: { sessions: SessionCase[]; todos: TodoCase[] } = await Bun.stdin.json();
const summary = ['### Fibo · 主机输出与手机分组', '', '会话 | 需要处理（核心 / 主机 / 手机） | 阶段 | 手机位置 | 结果', '--- | --- | --- | --- | ---'];
const failures: string[] = [];
function check(name: string, actual: unknown, expected: unknown) {
  if (JSON.stringify(actual) === JSON.stringify(expected)) return;
  failures.push(`${name}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
}

const groups = ['pinned', 'ahead', 'running', 'review', 'behind', 'later', 'done', 'ended', 'external'] as const;
const expectedGroup = {
  waiting: 'pinned', error: 'ahead', running: 'running', background: 'running', review: 'review',
  fresh: 'behind', paused: 'ahead', stale: 'ended', deferred: 'later', closed: 'done',
};
check('session states', sessions.map(s => s.state).sort(), Object.keys(expectedGroup).sort());
function machine(list: ListReply): Machine {
  return { id: 'fixture', status: 'online', ops: [], link: { device: 'test' }, name: 'Test', spaces: {},
    ...listed(list, 'Test'), cards: list.terminals, others: list.others ?? [] } as Machine;
}

for (const s of sessions) {
  const before = failures.length;
  const m = machine(s.list);
  const candidates = [...m.cards, ...(m.others ?? [])].filter(c => c.session === s.session);
  const host = candidates[0];
  const phone = shelve(arrange([m], []), null);
  const found = groups.flatMap(group => phone[group].filter(i => i.c.session === s.session).map(() => group));
  const expected = ['waiting', 'error', 'review', 'paused'].includes(s.state);
  const phase = s.state === 'running' ? 'working' : s.state === 'waiting' ? 'waiting' : 'idle';
  const counts = [s.needs, host?.needs_you, phone.waiting];
  check(s.state + '/identity', candidates.length, 1);
  check(s.state + '/status', host?.status, s.state);
  check(s.state + '/attention', counts, [expected, expected, Number(expected)]);
  check(s.state + '/phase', [s.phase, host?.phase], [phase, phase]);
  if (host && !('kind' in host)) check(s.state + '/column', host.column ?? null, s.column);
  check(s.state + '/group', found, [expectedGroup[s.state as keyof typeof expectedGroup]]);
  summary.push([s.label, counts.map(n => n == null ? '?' : Number(n)).join(' / '), host?.phase, found.join(', '), failures.length === before ? '✓' : '✗'].join(' | '));
}

const order = ['claimed', 'proven', 'settled', 'working', 'noted', 'not_started', 'idle', 'deferred', 'completed', 'abandoned'];
todos.sort((a, b) => a.rank - b.rank);
check('todo rank', todos.map(t => t.state), order);
// One space, no deadline. Reverse input so preserving wire order cannot pass.
const visible = order.slice(0, 7);
const rows = todos.flatMap(t => t.todos.map(todo => ({ ...todo, id: t.state })));
check('listed todos', rows.map(t => t.state), visible);
const shelf = shelveTodos([machine({ terminals: [], todos: rows.reverse() })], null);
const sorted = shelf.groups.flatMap(g => g.items.map(i => i.todo.state));
check('phone todo order', sorted, visible);
summary.push('', '待办 | 核心顺序 | 手机顺序（同一紧急度）', '--- | --- | ---');
for (const t of todos) summary.push([t.label, t.rank + 1, sorted.indexOf(t.state) + 1 || '未列出'].join(' | '));
if (failures.length) summary.push('', '### 差异', ...failures.map(f => '- ' + f));
const report = summary.join('\n') + '\n';
console.log(report);
if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, report);
if (failures.length) process.exitCode = 1;
