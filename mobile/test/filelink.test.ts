import { expect, test } from 'bun:test';
import { previewLocation, tapOf } from '../src/ui/md/filelink';

test('a file link in a chat opens the preview, a web link the system, other files copy', () => {
  expect(tapOf('https://fibo.page', true)).toEqual({ kind: 'open', url: 'https://fibo.page' });
  expect(tapOf('docs/phone%20unlock.md', true)).toEqual({ kind: 'preview', path: 'docs/phone unlock.md' });
  expect(tapOf('file:///Users/me/p/README.MD#L12', true)).toEqual({ kind: 'preview', path: '/Users/me/p/README.MD' });
  expect(tapOf('notes.txt', true)).toEqual({ kind: 'preview', path: 'notes.txt' });
  expect(tapOf('src/main.rs', true)).toEqual({ kind: 'copy', path: 'src/main.rs' });
  // Nowhere to read it from: copied, as before.
  expect(tapOf('docs/plan.md', false)).toEqual({ kind: 'copy', path: 'docs/plan.md' });
});

test('a link in a Windows preview starts beside that file, not in the conversation folder', () => {
  for (const root of ['C:\\repo', '\\\\team\\docs', '\\\\?\\C:\\repo', '\\\\?\\UNC\\team\\docs']) {
    const { name, near } = previewLocation(root + '\\guides\\index.md');
    expect(name).toBe('index.md');
    const tap = tapOf('images/phone%20setup.txt#L3', true);
    expect(tap.kind === 'preview' && near(tap.path)).toBe(root + '\\guides\\images\\phone setup.txt');
    expect(near('next.md')).toBe(root + '\\guides\\next.md');
    expect(near(root + '\\intro.md')).toBe(root + '\\intro.md');
    expect(near('~/intro.md')).toBe('~/intro.md');
  }
});

test('a backslash in a POSIX filename stays literal', () => {
  const { name, near } = previewLocation('/docs/data\\sheet.md');
  expect(name).toBe('data\\sheet.md');
  expect(near('files/next.md')).toBe('/docs/files/next.md');
  expect(near('/intro.md')).toBe('/intro.md');
});
