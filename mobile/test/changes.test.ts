import { expect, test } from 'bun:test';
import { type ChangesTab, type Diff, fromEarlier, openChanges } from '../src/remote/changes';
import { diffWords, turnWords } from '../src/ui/parse';

const of = (...paths: string[]): Diff => ({ cwd: '/w', added: 0, removed: 0, files: paths.map((path) => ({ path, added: 1, removed: 0, status: 'M', patch: '' })) });
/** A computer that answers `tree` and `turn` so, or fails; and what it was asked. */
function computer(tree: Diff | Error, turn: Diff | Error) {
  const asked: ChangesTab[] = [];
  const ask = async (tab: ChangesTab) => {
    asked.push(tab);
    const d = tab === 'turn' ? turn : tree;
    if (d instanceof Error) throw d;
    return d;
  };
  return { ask, asked };
}

test('the page opens on what is uncommitted, and on this turn only when that has nothing', async () => {
  const both = computer(of('a'), of('b'));
  expect(await openChanges(both.ask, 'auto', true)).toMatchObject({ tab: 'tree', diff: { files: [{ path: 'a' }] } });
  expect(both.asked).toEqual(['tree']);
  // The Agent committed it, or there is no repository.
  for (const tree of [of(), Error('这里不是 git 仓库')]) {
    expect(await openChanges(computer(tree, of('b')).ask, 'auto', true)).toMatchObject({ tab: 'turn', diff: { files: [{ path: 'b' }] } });
  }
  // Nothing in either: as ever, and what the work tree said is what is said.
  expect(await openChanges(computer(of(), of()).ask, 'auto', true)).toMatchObject({ tab: 'tree', diff: { files: [] } });
  expect(await openChanges(computer(of(), Error('x')).ask, 'auto', true)).toMatchObject({ tab: 'tree' });
  expect(openChanges(computer(Error('这里不是 git 仓库'), Error('x')).ask, 'auto', true)).rejects.toThrow('这里不是 git 仓库');
});

test('a chosen part is that part, whatever it holds; an older computer is asked for no turn', async () => {
  const empty = computer(of('a'), of());
  expect(await openChanges(empty.ask, 'turn', true)).toMatchObject({ tab: 'turn', diff: { files: [] } });
  expect(openChanges(computer(of('a'), Error('读不到')).ask, 'turn', true)).rejects.toThrow('读不到');
  const old = computer(of(), of('b'));
  expect(await openChanges(old.ask, 'tree', false)).toMatchObject({ tab: 'tree', diff: { files: [] } });
  expect(await openChanges(old.ask, 'auto', false)).toMatchObject({ tab: 'tree' });
  expect(old.asked).toEqual(['tree', 'tree']);
});

test('work done before the turn shown is told from it', () => {
  const shown = { started: 1000, session: 's' };
  expect(fromEarlier({ at: 999, session: 's' }, shown)).toBeTrue();
  expect(fromEarlier({ at: 1000, session: 's' }, shown)).toBeFalse();
  expect(fromEarlier({ at: 2000, session: 'another' }, shown)).toBeTrue();
  // Not known, not claimed.
  expect(fromEarlier({ at: NaN }, shown)).toBeFalse();
  expect(fromEarlier({ at: 5, session: 's' }, { started: 0, session: 's' })).toBeFalse();
  expect(turnWords('10:32', true).note).toContain('最近一轮（10:32 开始）');
  expect(turnWords('', true).note).toContain('不是你点的那一段');
  expect(turnWords('10:32', false).note).toBe('用命令或脚本改的文件不在这里');
  expect(turnWords('10:32', false).empty).not.toBe(diffWords(null).empty);
});
