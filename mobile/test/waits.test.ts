// Every way an Agent can wait on you gets a way forward on the phone. The waits are the
// host's own list (crates/fibo-core/assets/reasons.json): one added there fails here until
// it has a sample below and the phone's answer to it is decided (2026-11-08: a question the
// phone could not read left 「等你回答」 and Esc, and the conversation stuck).
import { describe, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { otherKey, sendBlocked, stillBlocks, waitView, longWait } from '../src/ui/waits';

// 2026-12-08 walk: Claude's menu had 4. Type something else under red/green/blue; the card
// offered only the three, and no way to answer in words.
test("Claude's question can be answered in words through its own last option", () => {
  const asked = waitView('【Color】Pick one color?\n1. red\n2. green\n3. blue');
  expect(otherKey(asked, 'claude')).toBe('4');
  expect(otherKey(asked, 'codex')).toBeNull();
  expect(otherKey(waitView('等你处理'), 'claude')).toBeNull();
  // A menu read off the screen lists the option itself.
  expect(otherKey(waitView('Pick?\n1. red\n2. Type something else'), 'claude')).toBeNull();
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
test('a plan offers its two starts by their own keys and its 3 for what to change', () => {
  const plan = waitView('【计划】按这个计划开始做吗？\nPlan: add plan-ok\n1、Append', 'plan')!;
  expect(plan.plan).toBe(true);
  expect(plan.keys).toBe(false);
  expect(plan.options).toEqual([
    { key: '2', label: '开始（改动逐个问我）' },
    { key: '1', label: '开始并切 auto' },
  ]);
  expect(otherKey(plan, 'claude')).toBe('3');
  // A host from before says `menu`: no button presses 1, the keys are the way as before.
  const old = waitView('【计划】按这个计划开始做吗？\nPlan: add plan-ok\n1、Append', 'menu')!;
  expect(old.plan).toBeFalsy();
  expect(old.options).toEqual([]);
  expect(old.keys).toBe(true);
});

// 2026-12-10 walk (L23): when Claude allows bypass permissions, option 1 switches to BYPASS
// PERMISSIONS; the phone hides option 1 and offers only safe option 2 and option 3 (改计划…).
test('a bypass-mode plan hides option 1 and offers only safe manual start (2) and change (3)', () => {
  const text = '【计划】按这个计划开始做吗？\nPlan: add plan-ok\n1、Append';
  const manual = waitView(text, 'plan_manual')!;
  expect(manual.plan).toBe(true);
  expect(manual.keys).toBe(false);
  expect(manual.options).toEqual([{ key: '2', label: '开始（改动逐个问我）' }]);
  expect(manual.options.some((o) => o.key === '1')).toBe(false);
  expect(otherKey(manual, 'claude')).toBe('3');
  expect(sendBlocked(manual, text, false, 'plan_manual')).toContain('Esc');
  // Unknown wait_kind on an older phone falls back safely to ↑ ↓ Enter keys, never offering 1.
  const legacy = waitView(text, 'future_plan' as never)!;
  expect(legacy.plan).toBeFalsy();
  expect(legacy.options).toEqual([]);
  expect(legacy.keys).toBe(true);
});
