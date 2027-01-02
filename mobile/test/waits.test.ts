// Every way an Agent can wait on you gets a way forward on the phone. The waits are the
// host's own list (crates/fibo-core/assets/reasons.json): one added there fails here until
// it has a sample below and the phone's answer to it is decided (2026-11-08: a question the
// phone could not read left 「等你回答」 and Esc, and the conversation stuck).
import { describe, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { cardWait, noKeysLine, sendBlocked, stillBlocks, waitView, longWait, starting } from '../src/ui/waits';

test('a numbered question offers only the choices that were actually reported', () => {
  const asked = waitView('【Color】Pick one color?\n1. red\n2. green\n3. blue');
  expect(asked?.options.map((o) => o.key)).toEqual(['1', '2', '3']);
});

test('a numbered question cannot replace the label of a choice with the same number', () => {
  const question = '2) 只部署预发吗？';
  const view = waitView(`${question}\n1. staging\n2. production`, 'choices')!;
  expect(view.options).toEqual([
    { key: '1', label: 'staging' },
    { key: '2', label: 'production' },
  ]);
  expect(view.text).toBe(question);
});

type Rule = { id: string; kind: string; match: string };
const rules: Rule[] = JSON.parse(readFileSync(new URL('../../crates/fibo-core/assets/reasons.json', import.meta.url), 'utf8')).rules ?? [];

/** What the host puts in `waiting` for each, as written by the code or CLI that says it. */
const SAMPLES: Record<string, string> = {
  subagent: '子 Agent worker：等待你的输入',
  'question-header': '【下一步】接下来怎么继续？\n1. 新对话继续\n2. 就在这里继续',
  'claude-use-tool': 'Claude requested permissions to use mcp__github__create_issue',
  'claude-read-path': 'Claude requested permissions to read from /etc/hosts',
  'claude-write-path': 'Claude requested permissions to write to /tmp/a.txt',
  'bash-part': 'This command requires approval: rm -rf build',
  'program-read': 'approve Read: /etc/hosts',
  'program-write': 'approve Edit: /tmp/a.txt',
  'program-bash': 'approve Bash: rm -rf build',
  'program-plan': 'approve plan',
  'program-tool': 'approve mcp__github__create_issue',
  'command-approval': 'Waiting for approval',
  'screen-edit': 'Do you want to make this edit to main.rs?',
  'screen-create': 'Do you want to create notes.md?',
  'screen-proceed': 'Would you like to proceed?',
  'hook-permission': 'CLI 请求工具审批（Hook）',
  'hook-mcp-form': 'MCP 表单等待填写（Hook）',
  'hook-mcp-browser': 'MCP 请求在浏览器中完成（Hook）',
  'official-sandbox': '等待沙箱授权',
  'official-worker': '后台任务在等你回应',
  'official-dialog': '有对话框打开',
  'generic-input': 'Agent 等待你的输入（Hook）',
};

/** reasons.json is read by Rust: `(?P<name>` and a leading `(?i)` in JavaScript's words. */
function regex(r: Rule): RegExp {
  const insensitive = r.match.startsWith('(?i)');
  return new RegExp(r.match.replace(/^\(\?i\)/, '').replace(/\(\?P</g, '(?<'), insensitive ? 'i' : '');
}

const waits = rules.filter((r) => r.kind === 'waiting');

describe('every wait has a way forward on the phone', () => {
  test('the host lists waits, and each one has a sample here', () => {
    expect(waits.length).toBeGreaterThan(10);
    expect(waits.map((r) => r.id).filter((id) => !(id in SAMPLES))).toEqual([]);
  });
  for (const r of waits) {
    test(r.id, () => {
      const sample = SAMPLES[r.id];
      expect(regex(r).test(sample)).toBe(true);
      const v = waitView(sample)!;
      expect(v.text.length).toBeGreaterThan(0);
      // Buttons, or the terminal and its keys, or a plain word that it takes the computer.
      expect(v.options.length > 0 || v.keys || v.computer.length > 0).toBe(true);
    });
  }
  test('only what a phone cannot do says to go to the computer', () => {
    expect(waitView(SAMPLES['hook-mcp-browser'])!.computer).toContain('浏览器');
    expect(waitView(SAMPLES['hook-mcp-form'])!.computer).toContain('电脑');
    expect(waitView(SAMPLES['hook-permission'])!.computer).toBe('');
  });
});

describe('typing while a menu is open', () => {
  const held = (id: string, again = false) => sendBlocked(waitView(SAMPLES[id]), SAMPLES[id], again);
  test('with options on screen it waits until one is picked, however often it is sent', () => {
    expect(held('question-header')).toContain('Esc');
    expect(held('question-header', true)).toContain('Esc');
  });
  test('a menu the phone cannot read warns once, and the same text sent again goes', () => {
    expect(held('hook-permission')).toContain('再点一次');
    expect(held('hook-permission', true)).toBe('');
  });
  test('a wait for words takes them at once', () => {
    expect(held('generic-input')).toBe('');
    expect(held('subagent')).toBe('');
    expect(sendBlocked(null, null, false)).toBe('');
  });
});

describe('the line that stopped a send', () => {
  // 2026-11-17 phone walk: 「它在等你批准」 stayed after the approval was allowed and the turn ended.
  test('stays while the approval or the menu is open', () => {
    expect(stillBlocks(true, null, null)).toBe(true);
    expect(stillBlocks(false, waitView(SAMPLES['hook-permission']), SAMPLES['hook-permission'])).toBe(true);
  });
  test('goes once nothing is asked any more', () => {
    expect(stillBlocks(false, null, null)).toBe(false);
    expect(stillBlocks(false, waitView(SAMPLES['generic-input']), SAMPLES['generic-input'])).toBe(false);
  });
});

test('a plan longer than the panel offers 看全文, a short question does not', () => {
  // 2026-11-26 walk: a plan's steps were cut at six lines with only 「看终端」 to read them by.
  const plan = '【计划】按这个计划开始做吗？\nPlan: add a line\n\nContext\nA marker line for the walk.\n\nSteps\n1、Append\n2、Diff';
  expect(longWait(plan)).toBe(true);
  expect(longWait('x'.repeat(300))).toBe(true);
  expect(longWait('Which color do you want?')).toBe(false);
});

describe('machine-readable wait_kind works across host locales', () => {
  test('English host waits classify browser, form, and free input without Chinese regexes', () => {
    const browser = waitView('Complete the MCP request in a browser (hook)', 'browser')!;
    expect(browser.computer).toContain('浏览器');
    expect(browser.keys).toBe(false);

    const form = waitView('An MCP form needs an answer (hook)', 'form')!;
    expect(form.computer).toContain('电脑');
    expect(form.keys).toBe(false);

    const free = waitView('The agent needs your input (hook)', 'free_input')!;
    expect(free.computer).toBe('');
    expect(sendBlocked(free, 'The agent needs your input (hook)', false, 'free_input')).toBe('');
    expect(stillBlocks(false, free, 'The agent needs your input (hook)', 'free_input')).toBe(false);

    const menu = waitView('CLI requested tool approval (hook)', 'menu')!;
    expect(menu.keys).toBe(true);
    expect(sendBlocked(menu, 'CLI requested tool approval (hook)', false, 'menu')).toContain('再点一次');
    expect(sendBlocked(menu, 'CLI requested tool approval (hook)', true, 'menu')).toBe('');
  });
});

// v0.1.6 walk (card.plan): Claude 2.1.340's plan menu read as an approval, and 允许 pressed 1,
// 「Yes, and use auto mode」. Its starts are two buttons now, the one that asks first first.
test('a plan offers only its two supported starts', () => {
  const plan = waitView('【计划】按这个计划开始做吗？\nPlan: add plan-ok\n1、Append', 'plan')!;
  expect(plan.plan).toBe(true);
  expect(plan.keys).toBe(false);
  expect(plan.options).toEqual([
    { key: '2', label: '开始（改动逐个问我）' },
    { key: '1', label: '开始并切 auto' },
  ]);
  // A host from before says `menu`: no button presses 1, the keys are the way as before.
  const old = waitView('【计划】按这个计划开始做吗？\nPlan: add plan-ok\n1、Append', 'menu')!;
  expect(old.plan).toBeFalsy();
  expect(old.options).toEqual([]);
  expect(old.keys).toBe(true);
});

// 2026-12-10 walk (L23): when Claude allows bypass permissions, option 1 switches to BYPASS
// PERMISSIONS; the phone offers only the safe manual start.
test('a bypass-mode plan offers only the manual start', () => {
  const text = '【计划】按这个计划开始做吗？\nPlan: add plan-ok\n1、Append';
  const manual = waitView(text, 'plan_manual')!;
  expect(manual.plan).toBe(true);
  expect(manual.keys).toBe(false);
  expect(manual.options).toEqual([{ key: '2', label: '开始（改动逐个问我）' }]);
  expect(manual.options.some((o) => o.key === '1')).toBe(false);
  expect(sendBlocked(manual, text, false, 'plan_manual')).toContain('Esc');
  // Unknown wait_kind on an older phone falls back safely to ↑ ↓ Enter keys, never offering 1.
  const legacy = waitView(text, 'future_plan' as never)!;
  expect(legacy.plan).toBeFalsy();
  expect(legacy.options).toEqual([]);
  expect(legacy.keys).toBe(true);
});

test('a first prompt the host cannot identify only offers a computer handoff', () => {
  const base = { id: 'q', space: 's', cwd: '/test', tab: '' };
  const prompt = starting({ ...base, phase: 'waiting' });
  expect(prompt?.keys).toBe(false);
  expect(prompt?.computer).toContain('电脑');
  expect(prompt?.options).toEqual([]);
  expect(starting({ ...base, phase: 'waiting', session: 'current' })).toBeNull();
  expect(starting({ ...base, phase: 'shell' })).toBeNull();
  expect(starting({ ...base, phase: 'shell', agent: 'codex' })?.computer).toContain('电脑');
});

test('an Agent whose conversation cannot be read says why, never that it has not started', () => {
  const working = { id: 'q', space: 's', cwd: '/test', tab: '', phase: 'shell' as const, agent: 'claude', note: 'claude · 没有保存记录' };
  const told = starting({ ...working, note_why: '关掉这个终端重开' })!;
  expect([told.text, told.computer]).toEqual([working.note, '关掉这个终端重开']);
  // A computer that sends the note alone: still no claim about when it started.
  const older = starting(working)!;
  expect(older.text).toBe(working.note);
  expect(older.computer).toContain('终端');
  expect(starting({ ...working, note: null })?.text).toBe('Agent 还没开始对话');
});

test('a folded Codex question keeps the main prompt open for an explicit message', () => {
  const title = 'Codex 提出了一个问题';
  const view = waitView(title, 'queued_question')!;
  expect(view.options).toEqual([{ key: 'shift-left', label: '展开问题' }]);
  expect(view.keys).toBe(false);
  expect(view.queued).toBe(true);
  expect(sendBlocked(view, title, false, 'queued_question')).toBe('');
  expect(sendBlocked(view, title, true, 'queued_question')).toBe('');
  expect(stillBlocks(false, view, title, 'queued_question')).toBe(true);
});

test('an expanded Codex question offers the reported choices and a scoped text reply, never Esc', () => {
  for (const [waiting, labels] of [
    ['How should we compare?', []],
    ['2. Which one?\n1. A', ['A']],
    ['2. Which one?\n1. A\n2. B', ['A', 'B']],
  ] as const) {
    const view = waitView(waiting, 'question')!;
    expect(view.question).toBe(true);
    expect(view.text).toBe(waiting.split('\n')[0]);
    expect(view.options.map(o => o.label)).toEqual([...labels]);
    expect(view.keys).toBe(false);
    expect(sendBlocked(view, waiting, false, 'question')).toBe('');
    expect(stillBlocks(false, view, waiting, 'question')).toBe(true);
  }
});

test('each option carries what the Agent wrote under it, and an own answer only where there is a row for it', () => {
  const asked = 'Which color?\n1. red\n2. green';
  const view = cardWait({ choice_notes: ['', 'Calm'], own_answer: true }, asked, 'choices')!;
  expect(view.options).toEqual([{ key: '1', label: 'red' }, { key: '2', label: 'green', note: 'Calm' }]);
  expect(view.own).toBe(true);
  // The composer answers it, so words are let through; a queued message never is.
  expect(sendBlocked(view, asked, false, 'choices')).toBe('');
  expect(stillBlocks(false, view, asked, 'choices')).toBe(true);
  // An older computer says neither: as before.
  const old = cardWait({}, asked, 'choices')!;
  expect(old).toEqual(waitView(asked, 'choices')!);
  expect(sendBlocked(old, asked, false, 'choices')).not.toBe('');
  expect(cardWait({ choice_notes: ['x'], own_answer: true }, 'Proceed?', 'plan')!.own).toBeUndefined();
});

test('a menu the computer is still reading is not one the phone cannot answer', () => {
  // The log says it asks seconds before the screen is still enough to read its options.
  expect(noKeysLine(true, false)).toBe('正在读取电脑上的选项…');
  expect(noKeysLine(true, true)).toContain('请在电脑上处理');
  // An older computer, or no conversation tied: nothing is coming.
  expect(noKeysLine(false, false)).toContain('请在电脑上处理');
  const chat = readFileSync(new URL('../src/app/chat.tsx', import.meta.url), 'utf8');
  const panel = chat.slice(chat.indexOf('<WaitPanel'));
  expect(panel.slice(0, panel.indexOf('/>'))).toContain('!!card?.session && !instance}');
});
