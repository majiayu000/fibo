// Screenshot fixture: three computers answering from canned data shaped like the design's
// mockups (docs/phone-app/design.html), so every screen can be laid beside its mockup.
// Loaded only when the bundle is built with EXPO_PUBLIC_FIXTURE=1 (`_layout.tsx`); a normal
// build drops it. Nothing here reaches a real computer.
import { RemoteError } from './remote/client';
import { refresh, stage } from './remote/hub';
import type { Link } from './remote/link';
import { enqueue, outboxReady, unsent } from './store/outbox';

const now = () => Math.floor(Date.now() / 1000);
const link = (machine: string, name: string, relay: string): Link => ({
  relay,
  code: new Uint8Array(32),
  device: `fixture-${machine}`,
  key: new Uint8Array(32),
  machine,
  name,
});

// EXPO_PUBLIC_FIXTURE=promo: the website's sample day instead (scripts/promo-fixture.py with
// MOORING_PROMO_FAR=1), so the phone shot shows the same sessions as the desktop one.
const PROMO = process.env.EXPO_PUBLIC_FIXTURE === 'promo';
const LINKS = PROMO
  ? [link('mac1', 'This Mac', 'wss://relay.example.com'), link('dev-linux', 'mac2', 'wss://relay.example.com')]
  : [
      link('mac1', 'Mac1', 'ws://192.168.1.20:8790'),
      link('dev-linux', 'dev-linux', 'wss://relay.example.com'),
      link('air', 'MacBook Air', 'wss://relay.example.com'),
    ];

function promoCards(machine: string) {
  const t = now();
  const ask = (o: Record<string, unknown>) => card({ column: 'needs', phase: 'waiting', status: 'waiting', status_label: '等你回答', needs_you: true, agent: 'codex', ...o });
  const review = (o: Record<string, unknown>) => card({ column: 'review', status: 'review', status_label: '等你验收', needs_you: true, ...o });
  const run = (o: Record<string, unknown>) => card({ column: 'running', phase: 'working', status: 'running', status_label: '在跑', agent: 'claude', ...o });
  if (machine === 'dev-linux') {
    return [
      ask({ id: 'm1', space: 's-ci', cwd: '/Users/demo/ci-runner', title: 'Bump the macOS runner image', waiting: 'macos-14 goes away on 2026-12-01. macOS 15 now?\n❯ 1. Move to macos-15\n  2. Wait for Xcode 27', updated: t - 120 }),
      review({ id: 'm2', space: 's-blog', cwd: '/Users/demo/blog', agent: 'claude', title: 'Draft the v0.1 launch post', updated: t - 420 }),
    ];
  }
  return [
    ask({ id: 'p0', space: 's-fibo', cwd: '/Users/demo/projects/fibo', title: 'Fix flaky reconnect test in host handover', waiting: 'Two ways to fix this. Which one should I take?\n❯ 1. Wait for the old host\n  2. Hand the socket over', updated: t - 60 }),
    review({ id: 'p2', space: 's-fibo', cwd: '/Users/demo/projects/fibo', agent: 'codex', title: 'Speed up sidebar redraw on large workspaces', updated: t - 240 }),
    review({ id: 'p4', space: 's-web', cwd: '/Users/demo/projects/web', agent: 'codex', title: 'Dark mode for the pricing page', updated: t - 420 }),
    run({ id: 'p1', space: 's-fibo', cwd: '/Users/demo/projects/fibo', title: 'Add English UI for the settings window', updated: t - 600 }),
    run({ id: 'p3', space: 's-api', cwd: '/Users/demo/projects/api-server', title: 'Rate-limit the public upload endpoint', updated: t - 780 }),
  ];
}
const PROMO_SPACES: Record<string, { id: string; name: string; cwd: string }[]> = {
  'mac1': [
    { id: 's-fibo', name: 'fibo', cwd: '/Users/demo/projects/fibo' },
    { id: 's-api', name: 'api-server', cwd: '/Users/demo/projects/api-server' },
    { id: 's-web', name: 'web', cwd: '/Users/demo/projects/web' },
  ],
  'dev-linux': [
    { id: 's-ci', name: 'ci-runner', cwd: '/Users/demo/ci-runner' },
    { id: 's-blog', name: 'blog', cwd: '/Users/demo/blog' },
  ],
};

const LEVELS = ['low', 'medium', 'high', 'xhigh', 'max'];
const model = (key: string, label: string, detail = '', efforts = LEVELS, older = false) => ({ key, label, detail, efforts, older });
const agent = (id: string, name: string, o: Record<string, unknown> = {}) => ({ id, name, installed: true, message: true, images: false, last: true, last_message: true, models: [], default_model: null, ...o });
/** As this many models come from the real CLIs (2026-12-24). */
const AGENTS = {
  default: 'claude',
  agents: [
    agent('codex', 'Codex', {
      images: true,
      default_model: 'gpt-6.3-astra',
      models: [
        model('gpt-6.3-astra', 'GPT-6.3-Astra', 'Our most capable and intuitive model.', [...LEVELS, 'ultra', 'persistent']),
        model('gpt-6.2-sol', 'GPT-6.2-Sol', 'Fast, go-to model for coding and everyday work.', [...LEVELS, 'ultra']),
        model('gpt-6-luna', 'GPT-6-Luna', 'Fast and affordable model for easier tasks.'),
      ],
    }),
    agent('claude', 'Claude Code', {
      images: true,
      default_model: 'claude-opus-5-6',
      models: [
        model('claude-opus-5-6', 'Opus 5.6', 'For complex work and everyday tasks'),
        model('claude-fable-5-2', 'Fable 5.2', 'For your toughest challenges'),
        model('claude-sonnet-5-6', 'Sonnet 5.6', 'Most efficient for simpler tasks'),
        model('claude-haiku-5-5', 'Haiku 5.5', 'Fastest for quick answers'),
        ...['Opus 5.5', 'Sonnet 5.5', 'Fable 5.1', 'Opus 5', 'Sonnet 5'].map((l) => model(`claude-${l.toLowerCase().replace(/[ .]/g, '-')}`, l, '', LEVELS, true)),
        model('claude-haiku-4-5-20251001', 'Haiku 4.5', '', [], true),
      ],
    }),
    agent('grok', 'Grok Build'),
    agent('kimi', 'Kimi Code', { message: false }),
    agent('droid', 'Factory Droid', { installed: false }),
  ],
};

const ALL_OPS = ['hello', 'list', 'read', 'send', 'keys', 'answer', 'approvalscope', 'agentcontrol', 'ask', 'trust', 'update', 'hooks', 'chat', 'events', 'open', 'end', 'outcome', 'close', 'ping', 'diff', 'dirs', 'mkdir', 'quota', 'stop', 'backfill', 'suggestion', 'todoadd', 'todooutcome', 'spacequiet', 'continueafter', 'passon', 'passonstart', 'search', 'turndiff', 'file', 'filemedia', 'toolcalls', 'senddraft', 'agents', 'openmodel', 'lastsession', 'image', 'openimages'];

const card = (o: Record<string, unknown>) => ({
  space: 's-mooring',
  tab: 'tab',
  cwd: '/Users/demo/code/mooring',
  phase: 'idle',
  agent: 'claude',
  session: `sess-${o.id}`,
  turn: 'turn-1',
  run: `run-${o.id}`,
  ...(o.phase === 'waiting' && { wait_instance: `wait-${o.id}` }),
  outcome: 'open',
  needs_you: false,
  ...o,
});

function cards(machine: string) {
  const t = now();
  if (machine === 'dev-linux') {
    return [card({ id: 'b1', column: 'running', space: 's-blog', cwd: '/home/demo/blog', title: '整理十月的周报草稿', phase: 'working', status: 'running', status_label: '在跑', updated: t - 26 * 60 })];
  }
  return [
    card({ id: 'a1', column: 'needs', title: '把 main 推到远端', phase: 'waiting', approval: 'Do you want to proceed?', status: 'waiting', status_label: '等你回答', needs_you: true, updated: t - 120 }),
    card({ id: 'a2', column: 'needs', title: '侧栏额度条换成竖条纹', agent: 'codex', cwd: '/Users/demo/code/mooring-quota', phase: 'waiting', waiting: '用竖条纹还是保持平滑？\n❯ 1. 竖条纹\n  2. 保持平滑', wait_kind: 'choices', choice_notes: ['一眼看出用了几格，和参考图一致', '不改现在的画法，数字更醒目'], own_answer: true, status: 'waiting', status_label: '等你回答', needs_you: true, updated: t - 300 }),
    card({ id: 'a3', column: 'needs', title: 'cargo test 失败 3 个用例', cwd: '/Users/demo/code/mooring-pty', status: 'error', status_label: '出错了', needs_you: true, updated: t - 500, error: 'API Error: 529 {"type":"overloaded_error","message":"Overloaded"}\n' + Array.from({ length: 12 }, (_, i) => `    at retry (client.ts:${i + 40})`).join('\n') }),
    card({ id: 'a3b', column: 'needs', title: '给侧栏加一个按空间筛选的开关', cwd: '/Users/demo/code/mooring-sidebar', branch: 'feat/sidebar-scope-filter', status: 'error', status_label: '出错了', doing: '额度用完 · 今天 22:20 恢复', needs_you: true, updated: t - 9000, continue_after: { ticked: false, line: '额度预计 22:20 恢复' }, pass_on: ['codex'] }),
    card({ id: 'a4', column: 'running', title: '手机端键盘挡住输入框', phase: 'working', status: 'running', status_label: '在跑', doing: '等 2 个子代理', subagents_line: '子代理 2 在跑 · 1 中断 · 1 完成', subagents: [['查键盘事件', 300, null], ['读 RN 源码', 90, null], ['跑真机', 400, 60, true], ['看截图', 500, 45]].map(([name, ago, took, stopped], i) => ({ id: `sub-${i}`, name, started: t - Number(ago), ended: took === null ? null : t - Number(ago) + Number(took), foreground: true, stopped: !!stopped })), updated: t - 12 * 60 }),
    card({ id: 'a5', column: 'review', title: '合并 feat/ux-polish', status: 'review', status_label: '等你验收', needs_you: true, doing: '后台留着 1 个服务', updated: t - 3600 }),
    card({ id: 'a6', title: '诊断页取消采样改临时文件', status: 'review', status_label: '等你验收', outcome: 'deferred', updated: t - 7200 }),
    card({ id: 'a7', title: '中继加心跳和断线重连', agent: 'codex', status: 'review', status_label: '等你验收', outcome: 'deferred', updated: t - 9000 }),
    ...['配对链接带上电脑名', '审批条显示终端最后几行', '图标全集加第 12 轮', '修 CI 的 rustfmt', '侧栏分组标题上色'].map((title, i) =>
      card({ id: `d${i}`, column: 'done', title, status: 'closed', status_label: '做完了', outcome: 'done', updated: t - 1800 * (i + 1) }),
    ),
    card({ id: 's1', column: 'stale', title: '旧的图标草稿', status: 'stale', status_label: '很久没动', updated: t - 9 * 86400 }),
    card({ id: 'sh', agent: null, session: null, phase: 'shell', title: null }),
  ];
}

const SCREEN = `╭───────────────────────────────────────────╮
│ Bash command                              │
│                                           │
│   git push origin main                    │
│   Push 6 commits to origin                │
│                                           │
│ Do you want to proceed?                   │
│ ❯ 1. Yes                                  │
│   2. Yes, and don't ask again for git push commands │
│   3. No, and tell Claude what to do differently (esc) │
╰───────────────────────────────────────────╯`;

function chat(terminal: string) {
  const t = now();
  if (terminal === 'a4') {
    return {
      session: 'sess-a4',
      more: false,
      messages: [
        { seq: 1, at: t - 260, role: 'user', text: '安卓上键盘弹出来把输入框挡住了，看不到自己在打什么' },
        {
          seq: 2,
          at: t - 120,
          role: 'agent',
          text: 'RN 0.88 在 Android 上强制全屏绘制，键盘弹出时窗口不再缩小。改了两处：\n- `KeyboardAvoidingView` 两个平台都用 padding\n- 偏移量取真实的标题栏高度\n\n类型检查通过。要我重新打包装到手机上吗？',
          tools: { commands: 3, files: [{ path: 'src/app/chat.tsx', added: 6, removed: 2 }] },
        },
      ],
    };
  }
  if (terminal === 'a5') {
    return {
      session: 'sess-a5',
      more: false,
      messages: [
        { seq: 1, at: t - 3900, role: 'user', text: '做个对照页，截图放一起' },
        {
          seq: 2,
          at: t - 3600,
          role: 'agent',
          text: '做好了，已提交。\n- 页面：[compare.html](docs/compare.html)，本机预览 http://localhost:5173/compare\n- 截图：![改后](docs/after.png)\n- 主要改动在 `src/ui/kit.tsx:96`，跑的是 `bun test`',
          tools: { commands: 2, files: [{ path: 'src/ui/kit.tsx', added: 3, removed: 1 }] },
        },
      ],
    };
  }
  return {
    session: `sess-${terminal}`,
    more: false,
    messages: [
      { seq: 1, at: t - 400, role: 'user', text: '测完把 main 推上去' },
      { seq: 2, at: t - 130, role: 'agent', text: '本地检查都过了，准备推送。' },
    ],
  };
}

const PATCH = `@@ -190,8 +191,12 @@
   <KeyboardAvoidingView
-    behavior={ios ? 'padding' : undefined}
-    keyboardVerticalOffset={ios ? 90 : 0}
+    // Android draws edge to edge…
+    behavior={web ? undefined : 'padding'}
+    keyboardVerticalOffset={header}
   >
`;

const DIFF = {
  cwd: '/Users/demo/code/mooring/mobile',
  branch: 'main',
  added: 9,
  removed: 3,
  truncated: false,
  files: [
    { path: 'src/app/chat.tsx', added: 6, removed: 2, status: 'M', patch: PATCH, truncated: false },
    { path: 'app.json', added: 3, removed: 1, status: 'M', patch: '@@ -1,3 +1,5 @@\n {\n-  "a": 1\n+  "a": 2,\n+  "b": 3\n }\n', truncated: false },
  ],
};

/** A committed turn: the work tree is clean, the conversation's own changes are not gone. */
const TURN_DIFF = () => ({
  ...DIFF,
  branch: '',
  turn_began: now() - 3900,
  files: [
    { ...DIFF.files[0], note: '这是 Agent 当时的改动。文件后来又变了，和磁盘上的内容可能不一样。' },
    { path: 'data/table.csv', added: 40, removed: 0, status: 'M', patch: '', truncated: false, note: '这个文件只有行数，没有改动内容' },
  ],
});

/** A 2 × 1 picture. */
const PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAEUlEQVR4nGP4z8DwHwQZYAwAR8oH+dfKXJ8AAAAASUVORK5CYII=';
const SOURCE = `<!doctype html>\n<meta charset="utf-8">\n<title>对照</title>\n${'<p>改前和改后</p>\n'.repeat(60)}`;

const HOME = '/Users/demo';
function dirs(fields: Record<string, unknown>) {
  if (fields.query) {
    const q = String(fields.query);
    return {
      path: HOME,
      home: HOME,
      dirs: [
        { name: 'keepline', path: `${HOME}/code/AI/tools/keepline`, git: { branch: 'main', changes: 0, worktree: false }, sessions: 3, recent: true },
        { name: 'keepline-mobile', path: `${HOME}/code/AI/tools/keepline-mobile`, git: { branch: 'feat/mobile', changes: 0, worktree: true }, sessions: 0 },
        { name: 'keepline-t3-titlebar', path: `${HOME}/code/AI/tools/keepline-t3-titlebar`, git: { branch: 'feat/t3-titlebar', changes: 0, worktree: true }, sessions: 0 },
        { name: 'keep-notes', path: `${HOME}/Documents/keep-notes`, sessions: 0 },
      ].filter((d) => d.name.includes(q)),
      recent: [],
      // Only this query, so the screen's 「没搜完」 line can be looked at.
      truncated: q === 'keep',
    };
  }
  const path = String(fields.path ?? `${HOME}/code/AI/tools`);
  return {
    path,
    parent: path.split('/').slice(0, -1).join('/') || '/',
    home: HOME,
    dirs: [
      { name: 'fibo', path: `${path}/fibo`, git: { branch: 'main', changes: 2, worktree: false }, sessions: 3 },
      { name: 'fibo-mobile', path: `${path}/fibo-mobile`, git: { branch: 'feat/mobile', changes: 0, worktree: true }, sessions: 0 },
      { name: 'fibo-relay', path: `${path}/fibo-relay`, git: { branch: 'main', changes: 0, worktree: false }, sessions: 0 },
      { name: 'scratch', path: `${path}/scratch`, sessions: 0 },
    ],
    recent: [`${HOME}/code/fibo`, `${HOME}/code/blog`, `${HOME}/code/fibo-relay`],
  };
}

function quota() {
  const t = now();
  const weekday = (d: number) => {
    const x = new Date();
    x.setDate(x.getDate() + ((d - x.getDay() + 7) % 7 || 7));
    return Math.floor(x.getTime() / 1000);
  };
  return {
    agents: [
      { agent: 'claude', plan: 'max', at: t - 60, windows: [{ minutes: 300, used: 62, resets_at: t + 100 * 60 }, { minutes: 10080, used: 38, resets_at: weekday(4) }] },
      { agent: 'codex', plan: 'pro', at: t - 60, windows: [{ minutes: 300, used: 15, resets_at: 0 }, { minutes: 10080, used: 81, resets_at: weekday(6) }] },
    ],
  };
}

/** Conversations with no running terminal: one of each kind, the background one asking. */
const OTHERS = () => {
  const t = now();
  const other = (session: string, o: Record<string, unknown>) => ({
    session, kind: 'ended', agent: 'claude', agent_name: 'Claude Code', space: 's-mooring', cwd: '/Users/demo/code/mooring', phase: 'idle',
    status: 'review', status_label: '等你验收', needs_you: false, detail: 'Agent 已退出', resumable: true, updated: t - 3600,
    turn: 'turn-1', outcome: 'open', outcome_seen: 'Open', outcome_version: 'v1', ...o,
  });
  return [
    other('o1', { kind: 'background', title: '夜里跑一遍全部验收', phase: 'waiting', status: 'waiting', status_label: '等你回答', needs_you: true, detail: '有两处截图对不上，按新的算吗？', updated: t - 240 }),
    other('o2', { title: '给导出加进度条' }),
    other('o3', { title: '整理发布说明', agent: 'codex', agent_name: 'Codex', status: 'error', status_label: '出错了', detail: '终端已关闭 · 额度用完 · 今天 22:20 恢复', updated: t - 7200 }),
    other('o4', { kind: 'external', title: '在别处开着的调研', phase: 'working', status: 'running', status_label: '在跑', detail: '运行 cargo test', resumable: false, outcome: null, outcome_seen: null, outcome_version: null }),
  ];
};

/** The 待办 tab's todos: one of each state, one from a computer before 11-08 (four fields). */
const TODOS = () => {
  const t = Date.now() / 1000;
  const todo = (o: Record<string, unknown>) => ({ space: 's-mooring', agent: 'claude', said: '', acceptance: [], notes: [], ...o });
  return [
    todo({ id: 'td1', title: '侧栏：在跑全在屏幕下方时要不要加底部提示', state: 'settled', state_label: '会话都做完了', created: t - 3 * 86400, notes: [{ at: t - 20 * 3600, text: '已修三种布局整列滚动；底部提示要不要加，等你看过再定。' }] }),
    todo({ id: 'td2', title: '完成开源项目 Search Console 收录验证，并在上线 2–4 周后复查搜索数据', state: 'working', state_label: '进行中', terminal: 'a1', waiting: 1, waiting_label: '1 个要你处理', created: t - 86400, said: '站点上线了，先让 Google 收录，过两周看搜索数据。', acceptance: ['Search Console 显示已验证', '两周后有一次搜索数据复查'], notes: [{ at: t - 86400, text: '先在本地生成 sitemap。' }, { at: t - 2 * 3600, text: '站点已提交，等 Google 验证通过。' }] }),
    todo({ id: 'td3', title: '11-20 复盘手机下一句建议，并决定收尾卡片做不做', state: 'not_started', state_label: '未开始', due: '2026-11-20', due_label: '已到期 3 天', overdue: true, created: t - 2 * 86400 }),
    todo({ id: 'td4', space: 's-blog', title: '整理十月的周报草稿', agent: 'codex', state: 'not_started', state_label: '未开始', created: t - 5 * 3600 }),
    { id: 'td5', space: 's-blog', title: '老电脑发来的待办，只有标题', agent: 'claude' },
  ];
};

/** For a browser driving the fixture: cards it sets show on `refresh`, answers land in `answers`. */
const driver: { list?: Record<string, unknown>; cards?: Record<string, unknown>[]; answers: unknown[]; asks?: Record<string, unknown>; refresh: () => void; card: typeof card } = {
  answers: [],
  refresh: () => void refresh('mac1'),
  card,
};

const HANDOVER = `接手一段对话：原来是 Claude Code 在做，额度用完停在半路。你在同一台电脑上接着做。

用户最近说的，从旧到新：
- 给侧栏加一个按空间筛选的开关
- 开关放在标题右边，别再多一行

它停下前最后说的：
开关已经画出来，筛选也接上了。还差：切换空间后记住上次的选择，和英文文案。

它改过的文件，最近的在前：
- src/sidebar/scope.rs
- src/sidebar/view.rs

原来的完整记录：
/Users/demo/.claude/projects/mooring-sidebar/3f0c.jsonl
每行一条 JSON，末尾是停下的地方。可能很大，只看末尾或搜关键词。

先读那份记录的末尾，再核对现状，然后接着做；用户没叫停的就直接做下去，不必先问要不要开始。发消息、部署、合并、付费这类动作可能已经做过，先查清楚，不要重做。`;

function found(machine: string, query: string, older: boolean) {
  if (query.includes('没有')) return { matches: [] };
  const hit = (o: Record<string, unknown>) => ({ space: 's-mooring', cwd: '/Users/demo/code/mooring', agent: 'claude', agent_name: 'Claude Code', role: 'agent', at: now() - 5400, ...o });
  if (machine === 'dev-linux') return { matches: [hit({ session: 'old-b', title: '九月周报', space: 's-blog', cwd: '/home/demo/blog', role: 'user', text: `把${query}这一段写短一点`, at: now() - 40 * 86400 })] };
  return older
    ? { matches: [hit({ session: 'old-2', title: '输入框重写', agent: 'codex', agent_name: 'Codex', text: `第一版的${query}只在 iOS 上对`, at: now() - 12 * 86400 })] }
    : {
        matches: [
          hit({ session: 'sess-a4', terminal: 'a4', title: '手机端键盘挡住输入框', text: `…RN 0.88 在 Android 上强制全屏绘制，${query}弹出时窗口不再缩小。偏移量取真实的标题栏高度…` }),
          hit({ session: 'old-1', title: '修复分屏后画面错位', role: 'user', text: `${query}收起来以后画面还是错的`, at: now() - 3 * 86400 }),
        ],
        next: 'older',
      };
}

function remote(machine: string) {
  const answer = (op: string, f: Record<string, unknown>): unknown => {
    if (op === 'answer' || op === 'trust' || op === 'update' || op === 'hooks') driver.answers.push({ op, ...f });
    if (op === 'ask' && driver.asks) return driver.asks;
    if (op === 'list' && driver.cards && machine === 'mac1') {
      return { machine: { id: machine, name: 'Mac1' }, spaces: [{ id: 's-mooring', name: 'mooring', cwd: '/Users/demo/code/mooring' }], terminals: driver.cards, ...driver.list };
    }
    switch (op) {
      case 'hello':
        return { version: 2, machine: { id: machine, name: LINKS.find((l) => l.machine === machine)?.name }, ops: ALL_OPS, role: machine === 'dev-linux' && !PROMO ? 'answer' : 'full', requests: true, os: machine === 'dev-linux' ? 'linux' : 'macos', app_version: '0.1.0' };
      case 'list':
        return {
          machine: { id: machine, name: LINKS.find((l) => l.machine === machine)?.name },
          spaces: PROMO
            ? PROMO_SPACES[machine]
            : [
                { id: 's-mooring', name: 'mooring', cwd: '/Users/demo/code/mooring' },
                { id: 's-blog', name: 'blog', cwd: '/home/demo/blog' },
              ],
          terminals: PROMO ? promoCards(machine) : cards(machine),
          todos: machine === 'mac1' && !PROMO ? TODOS() : [],
          ...(machine === 'mac1' && !PROMO && { others: OTHERS(), others_more: 12 }),
          quiet: machine === 'mac1' && !PROMO ? [{ id: 's-old', name: 'old-site', cwd: '/Users/demo/old-site', waiting: 2 }] : [],
          warnings: machine === 'dev-linux' && !PROMO ? ['工作区保存失败：磁盘已满'] : [],
        };
      case 'read':
        return { text: SCREEN };
      case 'ask':
        return { session: f.session, turn: f.turn, instance: `wait-${f.terminal}`, question: 'Do you want to proceed?', kind: 'Bash command', subject: 'git push origin main', note: '推送 main 到远端', always: '允许，git push 命令以后不再询问' };
      case 'send':
        // Starting with 「草稿」 it meets words somebody left in the computer's input box.
        return f.draft === 'ask' && f.draft_instance !== 'demo-draft' && String(f.text).startsWith('草稿') ? { draft: '把侧栏的额度条换成', draft_instance: 'demo-draft' } : {};
      case 'suggestion':
        return { session: `sess-${f.terminal}`, text: '跑一下测试再提交' };
      case 'chat':
        return f.after || f.before ? { session: f.session, more: false, messages: [] } : chat(String(f.terminal));
      case 'diff':
        return f.turn ? TURN_DIFF() : f.terminal === 'a5' ? { ...DIFF, added: 0, removed: 0, files: [] } : DIFF;
      case 'file':
        return { path: `/Users/demo/code/mooring/${f.path}`, text: /png$/.test(String(f.path)) ? '' : SOURCE, markdown: false, truncated: false, ...(/png$/.test(String(f.path)) ? { image: PNG, mime: 'image/png' } : {}) };
      case 'toolcalls':
        return { calls: [{ id: 'c1', name: 'Edit', kind: 'edit', label: 'src/ui/kit.tsx', at: now() - 3800, failed: false }], tools: { files: [{ path: 'src/ui/kit.tsx', added: 3, removed: 1 }], calls: 1 } };
      case 'dirs':
        return dirs(f);
      case 'agents':
        return AGENTS;
      case 'quota':
        return quota();
      case 'passon':
        return { agents: [{ id: 'codex', name: 'Codex' }], text: HANDOVER };
      case 'passonstart':
        return { terminal: 'a2', tab: 'tab', space: 's-mooring' };
      case 'search':
        return found(machine, String(f.query), !!f.before);
      case 'ping':
        return {};
      default:
        return {};
    }
  };
  return {
    ended: null,
    request: (op: string, f: Record<string, unknown> = {}) =>
      new Promise((done) => setTimeout(() => done(answer(op, f)), op === 'ping' ? (machine === 'dev-linux' ? 64 : 18) : 20)),
    stream: async () => ({ stream: 1, close: async () => undefined }),
    onEnded: () => undefined,
    close: () => undefined,
  };
}

export function install() {
  (globalThis as { fixture?: typeof driver }).fixture = driver;
  stage(LINKS, async (l) => {
    if (l.machine === 'air') throw new RemoteError('电脑上的 Fibo 不在线', 1012);
    return remote(l.machine) as never;
  });
  outboxReady.then(() => {
    if (!PROMO && !unsent().length) return enqueue({ machine: 'air', terminal: 'x', session: 'fixture-air', text: '测完把 APK 装到手机上', device: 'fixture-air' });
  }).catch(() => console.warn('Could not save the screenshot outbox fixture'));
}
