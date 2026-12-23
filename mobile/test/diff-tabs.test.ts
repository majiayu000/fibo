import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('the 改动 page: 这一轮 from a line of work, 未提交 from the header, 让它提交 only for the second', () => {
  const output = execFileSync(process.execPath, [new URL('./native/diff-tabs.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 10_000, env: { ...process.env, FIBO_PHONE_LANG: 'zh' },
  });
  const got = JSON.parse(output);
  const tree = { terminal: 't' };
  const turn = { terminal: 't', turn: true };
  const both = ['要求修改', '让它提交'];
  const thisTurn = { title: '改动', part: 'turn', files: ['this-turn.ts'], buttons: ['要求修改'], notices: [] };
  const missing = '用命令或脚本改的文件不在这里';
  expect(got.fromLine).toEqual({ ...thisTurn, note: missing, asked: [turn] });
  // Work of an earlier turn: whose changes these are is said, not left to be guessed.
  expect(got.fromOlderLine).toEqual({ ...thisTurn, note: `这里是最近一轮（at 100 开始）的改动，不是你点的那一段\n${missing}`, asked: [turn] });
  expect(got.fromHeader).toEqual({ title: '改动', part: 'tree', files: ['uncommitted.ts'], buttons: both, notices: [], note: '', asked: [tree] });
  expect(got.picked).toEqual({ ...thisTurn, note: missing, asked: [tree, turn] });
  // Committed, or no repository: the header opens on the turn; the other part is a tap away.
  expect(got.committed).toEqual({ ...thisTurn, note: missing, asked: [tree, turn] });
  expect(got.committedPicked).toMatchObject({ part: 'tree', files: [], buttons: [], notices: ['没有未提交的改动'], asked: [tree, turn, tree] });
  expect(got.noGit).toEqual({ ...thisTurn, note: missing, asked: [tree, turn] });
  // An older computer, and a lesser pairing: no parts, asked and shown as before.
  expect(got.oldHost).toEqual({ title: '未提交的改动', part: '', files: ['uncommitted.ts'], buttons: both, notices: [], note: '', asked: [tree] });
  expect(got.lesser).toEqual({ title: '这一轮改了哪些文件', part: '', files: ['names.ts'], buttons: [], notices: [], note: '这台手机的权限只显示文件名和行数', asked: [tree] });
});
