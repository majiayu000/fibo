import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import { codeTap, onComputer, previewLocation, previewable, tapOf } from '../src/ui/md/filelink';

/** A computer whose `file` reads documents only, and one that also shows pictures and source. */
const KEPT = { media: false };
const MEDIA = { media: true };

test('a preview ignores late replies and does not reopen the same path in a replacement conversation', () => {
  const result = execFileSync(process.execPath, [new URL('./native/file-preview.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000, env: { ...process.env, FIBO_PHONE_LANG: 'zh' },
  });
  const file = { terminal: 't', session: 'A', path: 'note.md' };
  expect(JSON.parse(result)).toEqual({
    route: { machine: 'mac', ...file }, reads: [file], writes: [],
    switched: '这段对话已经不在这个终端里了', reconnected: '这段对话已经不在这个终端里了',
  });
});

test('shrinking a picture drops both scroll containers so neither can retain a pan offset', () => {
  const result = execFileSync(process.execPath, [new URL('./native/picture-zoom.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  const fitted = { axes: [], size: { width: 320, height: 480 }, uri: 'test.png', mode: 'contain' };
  const enlarged = { ...fitted, axes: ['y', 'x'], size: { width: 960, height: 1440 } };
  expect(JSON.parse(result)).toEqual([fitted, enlarged, fitted]);
});

test('a file link in a chat opens the preview, a web link the system, other files copy', () => {
  expect(tapOf('https://fibo.page', KEPT)).toEqual({ kind: 'open', url: 'https://fibo.page' });
  expect(tapOf('docs/phone%20unlock.md', KEPT)).toEqual({ kind: 'preview', path: 'docs/phone unlock.md' });
  expect(tapOf('file:///Users/me/p/README.MD#L12', KEPT)).toEqual({ kind: 'preview', path: '/Users/me/p/README.MD' });
  expect(tapOf('notes.txt', KEPT)).toEqual({ kind: 'preview', path: 'notes.txt' });
  expect(tapOf('src/main.rs', KEPT)).toEqual({ kind: 'copy', path: 'src/main.rs' });
  // Nowhere to read it from: copied, as before.
  expect(tapOf('docs/plan.md')).toEqual({ kind: 'copy', path: 'docs/plan.md' });
});

test('a Windows drive file URI opens and copies the computer path', () => {
  const uri = 'file:///D:/work/My%20Project/README.md';
  expect(tapOf(uri + '#L3', KEPT)).toEqual({ kind: 'preview', path: 'D:/work/My Project/README.md' });
  expect(tapOf(uri)).toEqual({ kind: 'copy', path: 'D:/work/My Project/README.md' });
  expect(tapOf('file:///c:/src/main.rs:12', MEDIA)).toEqual({ kind: 'preview', path: 'c:/src/main.rs' });
  expect(tapOf('file:///home/me/readme.md', KEPT)).toEqual({ kind: 'preview', path: '/home/me/readme.md' });
  expect(tapOf('/D:/work/README.md', KEPT)).toEqual({ kind: 'preview', path: '/D:/work/README.md' });
});

test('a link in a Windows preview starts beside that file, not in the conversation folder', () => {
  for (const root of ['C:\\repo', '\\\\team\\docs', '\\\\?\\C:\\repo', '\\\\?\\UNC\\team\\docs']) {
    const { name, near } = previewLocation(root + '\\guides\\index.md');
    expect(name).toBe('index.md');
    const tap = tapOf('images/phone%20setup.txt#L3', KEPT);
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

test('with filemedia, pictures and source open too, at the file without its line', () => {
  for (const [url, path] of [
    ['docs/shot.PNG', 'docs/shot.PNG'], ['a/b.webp', 'a/b.webp'], ['src/main.rs#L12', 'src/main.rs'], ['src/main.rs:42:7', 'src/main.rs'],
    ['/p/x.tsx:10-20', '/p/x.tsx'], ['report.html', 'report.html'], ['docs/plan.md:3', 'docs/plan.md'], ['docker/Dockerfile', 'docker/Dockerfile'],
  ]) {
    expect(tapOf(url, MEDIA), url).toEqual({ kind: 'preview', path });
  }
  for (const url of ['out/report.pdf', 'app.zip', 'dist', '.env', 'key.pem']) expect(tapOf(url, MEDIA), url).toEqual({ kind: 'copy', path: url });
  // An older computer: the path is copied as it was written.
  for (const url of ['shot.png', 'src/main.rs:42', 'report.html']) expect(tapOf(url, KEPT), url).toEqual({ kind: 'copy', path: url });
});

test('a path in backticks opens when it is a file, and code stays code', () => {
  for (const [text, path] of [
    ['mobile/src/app/chat.tsx', 'mobile/src/app/chat.tsx'], ['crates/a/b.rs:12', 'crates/a/b.rs'], ['./shots/after.png', './shots/after.png'],
    ['README.md', 'README.md'], ['report.html', 'report.html'], ['~/p/x.json', '~/p/x.json'],
  ]) {
    expect(codeTap(text, MEDIA), text).toEqual({ kind: 'preview', path });
  }
  expect(codeTap('out/report.pdf', MEDIA)).toEqual({ kind: 'copy', path: 'out/report.pdf' });
  for (const text of [
    'Node.js', 'foo.map', 'main.rs', 'cat a/b.rs', 'src/**/*.ts', 'a/{b,c}.ts', '@/ui/kit.tsx', '--out=a/b.png', 'feat/x', 'origin/main', 'application/json',
    'https://x.io/a.png', 'http://localhost:3000/a.html', '$HOME/a.md', 'a/b', '', '1/2', 'fn(a/b.rs)',
  ]) {
    expect(codeTap(text, MEDIA), text).toBeNull();
  }
  // Nothing changes on an older computer, or where no conversation is known.
  expect(codeTap('docs/plan.md', KEPT)).toBeNull();
  expect(codeTap('docs/plan.md')).toBeNull();
});

test('an address of the computer itself is never opened on the phone', () => {
  for (const url of [
    'http://localhost:3000', 'https://LOCALHOST/a?b#c', 'http://127.0.0.1:8080/x', 'http://127.1.2.3', 'http://0.0.0.0:5173/', 'http://[::1]:3000/', 'http://[::]:80',
    'http://app.localhost:3000', 'http://localhost.', 'http://me:pw@localhost:1/', 'http:localhost', 'localhost:3000', 'localhost:3000/a', '127.0.0.1:80',
  ]) {
    expect(tapOf(url, MEDIA), url).toEqual({ kind: 'computer', url });
    expect(tapOf(url), url).toEqual({ kind: 'computer', url });
  }
  expect(tapOf('http://localhost:3000/a。')).toEqual({ kind: 'computer', url: 'http://localhost:3000/a' });
  for (const url of ['https://fibo.page', 'https://localhost.example.com', 'https://notlocalhost', 'http://x.io/?u=http://localhost:3000', 'http://localhost@x.io/', 'http://1270.0.0.1', 'http://192.168.1.2:3000', 'mailto:me@localhost']) {
    expect(onComputer(url), url).toBeFalse();
    expect(tapOf(url).kind, url).toBe('open');
  }
});

// The phone offers what the computer reads: each list is written once on each side.
test('every kind the computer shows opens on the phone, and no other', async () => {
  const host = await Bun.file(new URL('../../crates/fibo-host/src/remote/file.rs', import.meta.url)).text();
  const list = (name: string) => [...host.match(new RegExp(`const ${name}: &\\[&str\\] = &\\[([^\\]]*)\\]`))![1].matchAll(/"([^"]+)"/g)].map((m) => m[1]);
  const kinds = [...list('MARKDOWN'), ...list('PICTURES'), ...list('TEXT')];
  expect(kinds.length).toBeGreaterThan(80);
  for (const ext of kinds) expect(tapOf(`a/b.${ext}`, MEDIA).kind, ext).toBe('preview');
  for (const name of list('NAMED')) expect(tapOf(`a/${name}`, MEDIA).kind, name).toBe('preview');
  for (const ext of list('SECRET_EXTENSIONS')) expect(tapOf(`a/b.${ext}`, MEDIA).kind, ext).toBe('copy');
  expect(list('MARKDOWN').every((ext) => previewable(`a.${ext}`)) && previewable('a.txt') && !previewable('a.rs')).toBeTrue();
});
