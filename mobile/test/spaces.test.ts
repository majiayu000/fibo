// Where a new task lands: what the phone shows is what it sends, and a folder in no space
// says where it is going instead of quietly going to the first space.
import { describe, expect, test } from 'bun:test';
import { addSpaceAsk, asideLabel, asideSpaces, chipSpace, folderName, holds, ignoredPick, landing, landingNote, pickDir, pickSpace, spaceOf, temporary, worktreeFolderInSpace } from '../src/ui/spaces';

const work = { id: 'w', name: '工作空间', cwd: '/Users/me' };
const app = { id: 'a', name: 'mooring', cwd: '/Users/me/code/mooring' };
const mobile = { id: 'm', name: 'phone', cwd: '/Users/me/code/mooring/mobile' };
const spaces = [work, app, mobile];

describe('which space holds a folder', () => {
  test('by whole folder names, the closest one', () => {
    expect(holds('/a/b', '/a/b/c')).toBe(true);
    expect(holds('/a/b/', '/a/b')).toBe(true);
    expect(holds('/a/b', '/a/bc')).toBe(false);
    expect(holds('', '/a')).toBe(false);
    expect(spaceOf(spaces, '/Users/me/code/mooring/mobile/src')?.id).toBe('m');
    expect(spaceOf(spaces, '/Users/me/code/mooringx')?.id).toBe('w');
    expect(spaceOf([app], '/tmp')).toBeUndefined();
  });

  test('a POSIX root space holds absolute folders without displacing a closer space', () => {
    const root = { id: 'root', name: 'Root', cwd: '/' };
    const list = [app, root];
    expect(holds('/', '/')).toBe(true);
    expect(holds('/', '/srv/demo')).toBe(true);
    expect(holds('/', 'srv/demo')).toBe(false);
    expect(holds('/', '')).toBe(false);
    expect(holds('', '/')).toBe(false);
    expect(landing(list, undefined, '/srv/demo')).toEqual({ space: root, why: 'folder' });
    expect(pickDir(list, app.id, '/srv/demo')).toBe(root.id);
    expect(pickSpace(root, '/srv/demo')).toEqual({ space: root.id, cwd: '/srv/demo', reset: false });
    expect(pickDir(list, root.id, app.cwd + '/src')).toBe(app.id);
  });

  test('a Windows subfolder picks the closest space and stays selected when picking it again', () => {
    const root = { id: 'root', name: 'Code', cwd: 'C:\\Code' };
    const repo = { id: 'repo', name: 'Fibo', cwd: 'C:\\Code\\Fibo' };
    const cwd = 'C:\\Code\\Fibo\\mobile';
    const list = [work, root, repo];
    expect(pickDir(list, work.id, cwd)).toBe(repo.id);
    expect(landing(list, undefined, cwd)).toEqual({ space: repo, why: 'folder' });
    expect(landingNote(landing(list, repo.id, cwd), cwd)).toBe('');
    expect(pickSpace(repo, cwd)).toEqual({ space: repo.id, cwd, reset: false });
    expect(holds('C:/Code/Fibo/', cwd)).toBe(true);
    expect(holds('\\\\host\\share\\', '\\\\host\\share\\repo')).toBe(true);
    expect(holds(repo.cwd, 'C:\\Code\\Fibo-other')).toBe(false);
    expect(holds('/code/fibo\\archive', '/code/fibo/archive')).toBe(false);
    expect(holds('/code/fibo\\archive', '/code/fibo\\archive/mobile')).toBe(true);
  });

  test('the worktree switch recognizes Windows child folders without changing POSIX names', () => {
    expect(worktreeFolderInSpace('C:\\Code\\Fibo', 'c:/code/fibo/mobile')).toBe(true);
    expect(worktreeFolderInSpace('C:\\Code\\Fibo', 'C:\\Code\\Fibo-other')).toBe(false);
    expect(worktreeFolderInSpace('\\\\host\\share\\', '\\\\?\\UNC\\HOST\\SHARE\\repo')).toBe(true);
    expect(worktreeFolderInSpace('/code/fibo\\archive', '/code/fibo/archive')).toBe(false);
    expect(worktreeFolderInSpace('/code/fibo\\archive', '/code/fibo\\archive/mobile')).toBe(true);
  });
});

describe('where it lands', () => {
  test('what you picked, else the folder, else the first', () => {
    expect(landing(spaces, 'a', '/tmp')).toEqual({ space: app, why: 'picked' });
    expect(landing(spaces, undefined, '/Users/me/code/mooring/crates')).toEqual({ space: app, why: 'folder' });
    expect(landing([app, mobile], undefined, '/tmp')).toEqual({ space: app, why: 'first' });
    expect(landing(spaces, 'gone', '/Users/me/code/mooring')).toEqual({ space: app, why: 'folder' });
    expect(landing([], undefined, '/tmp').space).toBeUndefined();
  });
  test('a folder in none says so, before it opens', () => {
    expect(landingNote(landing([app], undefined, '/tmp/x'), '/tmp/x')).toContain('不在任何空间里');
    expect(landingNote(landing([app], 'a', '/tmp/x'), '/tmp/x')).toContain('也会放进这个空间');
    expect(landingNote(landing(spaces, undefined, '/Users/me/code/mooring'), '/Users/me/code/mooring')).toBe('');
    expect(landingNote(landing([], undefined, '/tmp/x'), '/tmp/x')).toContain('第一个');
    expect(landingNote(landing([], undefined, undefined), undefined)).toBe('');
  });
});

describe('picking', () => {
  test('a space brings its folder, unless the directory is already inside it', () => {
    expect(pickSpace(app, '/tmp')).toEqual({ space: 'a', cwd: app.cwd, reset: true });
    expect(pickSpace(app, '/Users/me/code/mooring/crates')).toEqual({ space: 'a', cwd: '/Users/me/code/mooring/crates', reset: false });
    expect(pickSpace({ id: 'n', name: 'n', cwd: '' }, '/tmp')).toEqual({ space: 'n', cwd: '/tmp', reset: false });
  });
  test('a directory moves the space to the one holding it, else keeps the pick', () => {
    expect(pickDir(spaces, 'a', '/Users/me/code/mooring/mobile')).toBe('m');
    expect(pickDir([app], 'a', '/tmp')).toBe('a');
    expect(pickDir([app], undefined, '/tmp')).toBeUndefined();
  });
});

describe('an older computer that does not read the space', () => {
  test('says where it went when that is not what was shown', () => {
    expect(ignoredPick([work, app], 'a', '/tmp', {})).toContain('工作空间');
    expect(ignoredPick([work, app], 'a', '/Users/me/code/mooring', {})).toBe('');
    expect(ignoredPick([work, app], 'a', '/tmp', { space: 'a' })).toBe('');
  });
});

describe('the spaces put aside', () => {
  test('say how many wait in each and in all, and nothing when none does or the computer is older', () => {
    const m = { status: 'online', quietSpaces: [{ id: 'y', name: 'youtube', cwd: '', waiting: 2 }, { id: 'h', name: 'her', cwd: '', waiting: 1 }, { id: 'o', name: 'old', cwd: '' }] };
    const aside = asideSpaces([m]);
    expect(aside.map((a) => [a.name, a.waiting])).toEqual([['her', 1], ['old', 0], ['youtube', 2]]);
    expect(asideLabel(aside)).toBe('先不管的空间 · 3 · 3 个在等');
    expect(asideLabel(aside.slice(1, 2))).toBe('先不管的空间 · 1');
  });
  test('every online computer names its own, by name; one gone away or saying none lists none', () => {
    const on = { name: 'mac', status: 'online', quietSpaces: [{ id: 'y', name: 'youtube', cwd: '/y' }, { id: 'h', name: 'her', cwd: '/h' }] };
    const old = { name: 'old', status: 'online' };
    const away = { name: 'away', status: 'offline', quietSpaces: [{ id: 'v', name: 'vsr', cwd: '/v' }] };
    expect(asideSpaces([on, old, away]).map((a) => `${a.m.name}/${a.name}`)).toEqual(['mac/her', 'mac/youtube']);
  });
});

describe('chipSpace', () => {
  const a = { id: 'a', name: 'vsr', cwd: '/w/vsr' };
  const b = { id: 'b', name: 'vsr', cwd: '/x/vsr' };
  const mac = { id: 'mac', status: 'online', spaceList: [a], cards: [] };
  const pc = { id: 'pc', status: 'online', spaceList: [b], cards: [] };
  test('the chip shown on home is the space 新会话 opens in', () => {
    expect(chipSpace([mac, pc], 'vsr', undefined)).toEqual({ machine: 'mac', space: 'a' });
    expect(chipSpace([mac, pc], 'vsr', 'pc')).toEqual({ machine: 'pc', space: 'b' });
  });
  test('全部, or a name no computer lists, picks nothing', () => {
    expect(chipSpace([mac], null, 'mac')).toBeUndefined();
    expect(chipSpace([mac], 'some-folder', 'mac')).toBeUndefined();
    expect(chipSpace([{ ...mac, status: 'offline' }], 'vsr', undefined)).toBeUndefined();
  });
  test('a space with no folder starts where its latest conversation is', () => {
    const bare = { id: 'm', name: 'mooring', cwd: '' };
    const cards = [
      { space: 'm', cwd: '/code/old', updated: 1 },
      { space: 'm', cwd: '/code/mooring', updated: 9 },
      { space: 'other', cwd: '/elsewhere', updated: 99 },
    ];
    expect(chipSpace([{ id: 'mac', status: 'online', spaceList: [bare], cards }], 'mooring', 'mac')).toEqual({ machine: 'mac', space: 'm', cwd: '/code/mooring' });
    expect(chipSpace([{ id: 'mac', status: 'online', spaceList: [bare], cards: [] }], 'mooring', 'mac')).toEqual({ machine: 'mac', space: 'm' });
    expect(landingNote({ space: bare, why: 'picked' }, '/code/mooring')).toBe('');
  });

  test('a temp folder conversation is not where a new task starts', () => {
    const bare = { id: 'm', name: 'mooring', cwd: '' };
    const walk = '/private/var/folders/3_/x/T/phone-walk-abc';
    const cards = [
      { space: 'm', cwd: '/code/mooring', updated: 1 },
      { space: 'm', cwd: walk, updated: 9 },
      { space: 'm', cwd: '/tmp/scratch', updated: 8 },
    ];
    expect(chipSpace([{ id: 'mac', status: 'online', spaceList: [bare], cards }], 'mooring', 'mac')).toEqual({ machine: 'mac', space: 'm', cwd: '/code/mooring' });
    expect(chipSpace([{ id: 'mac', status: 'online', spaceList: [bare], cards: [cards[1]] }], 'mooring', 'mac')).toEqual({ machine: 'mac', space: 'm' });
    expect(temporary('/tmpfiles/x')).toBe(false);
  });
});

test('making a folder a space asks first, by the folder’s name, and says it is undone on the computer', () => {
  expect(folderName('/Users/me/work/api/')).toBe('api');
  const ask = addSpaceAsk('/Users/me/work/api/');
  expect(ask.title).toBe('把「api」设为新空间？');
  expect(ask.detail).toContain('电脑上删');
  expect(ask.ok).toBe('设为新空间');
});
