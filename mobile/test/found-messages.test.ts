import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

const run = (file: string) => JSON.parse(execFileSync(process.execPath, [new URL(`./native/${file}`, import.meta.url).pathname], {
  cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
}));

test('each computer says whether it is searching, found nothing, is away or is too old', () => {
  expect(run('found-messages.ts')).toEqual({
    asked: ['消息', '正在搜消息'],
    nothing: ['消息', '没有消息提到它'],
    away: ['消息 · Mac', '没连上，搜不了这台的消息'],
    dialing: ['消息', '连上后会搜这台的消息'],
    old: ['消息', '这台电脑的 Fibo 还不支持，更新后可用'],
    failed: ['消息', '没搜成：忙', '[重试]'],
    // The space filter narrows them as it does the conversations above; older ones may hold more.
    narrowed: ['消息', '[更早的消息]'],
    hits: ['one', 'two'],
    opened: [{ machine: 'mac', terminal: 't1', session: 'one' }, { machine: 'mac', session: 's2' }],
  });
});

test('交给另一个 Agent shows all of it first, sends back what was read, and opens what started', () => {
  expect(run('passon.ts')).toEqual({
    offered: ['交给 Codex 接着做'],
    notOffered: { noCard: [], plain: [], oldHost: [], oldHostOps: [], away: [], noTurn: [] },
    pushed: { pathname: '/passon', params: { machine: 'mac', session: 's', turn: 'k1', to: 'codex' } },
    // The reply was lost: the same id goes again, also from the page opened anew.
    sameId: true,
    // Refused, or other words: another start.
    newAfterRefusal: true,
    newForOtherWords: true, sameStart: true,
    sent: { session: 's', turn: 'k1', to: 'codex', text: 'all of it' },
    options: { device: 'pair', capability: 'passonstart' },
    terminal: 't9',
    page: {
      loading: { start: false, text: false },
      read: { start: true, text: true, label: '发给 Codex，开始' },
      away: { start: true, disabled: true, text: true },
      viewOnly: { start: false, why: '这台手机的配对权限不能开始新会话' },
      refreshing: 't9',
      went: { pathname: '/chat', params: { machine: 'mac', terminal: 't9', newConversation: '1' } },
    },
  });
});
