import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import type { Card } from '../src/remote/types';
import { keepNewest, messageTargets, pairLogged, picturesFor, sameWords, shownWords, wordsBeside, type SentPictures } from '../src/ui/sent';

test('a message with pictures is found wherever the CLI put their tags', () => {
  // Claude Code on the real phone, 11-08: the words first, the tag after.
  expect(sameWords('what colors?[Image #1]', 'what colors?', 1)).toBe(true);
  expect(sameWords('[Image #1] [Image #2] 看这两张', '看这两张', 2)).toBe(true);
  expect(sameWords('[Image 1]  图是什么颜色', '图是什么颜色', 1)).toBe(true);
  expect(sameWords('[Image #1]', '', 1)).toBe(true);
  expect(sameWords('what colors?', 'what colors?', 1)).toBe(false);
  expect(sameWords('[Image #1] something else', 'what colors?', 1)).toBe(false);
});

test('a message without pictures needs the same words', () => {
  expect(sameWords(' 继续 ', '继续')).toBe(true);
  expect(sameWords('继续吧', '继续')).toBe(false);
});

test('a logged message shows its pictures the way it read while sending', () => {
  expect(shownWords('phone-walk: what is on it?[Image #1]')).toBe('[1 张图片] phone-walk: what is on it?');
  expect(shownWords('[Image #1] [Image #2] 看这两张')).toBe('[2 张图片] 看这两张');
  expect(shownWords('[Image #1]')).toBe('[1 张图片]');
  expect(shownWords('没有图')).toBe('没有图');
  // A new task's pictures, as Claude Code logs its first message.
  expect(shownWords('看这两张\n\n@/u/.local/share/fibo/phone-images/a.jpg @/u/.local/share/fibo/phone-images/b.jpg')).toBe('[2 张图片] 看这两张');
  expect(shownWords('@me 你好')).toBe('@me 你好');
});

test('logging a picture does not flatten the text displayed and copied from the bubble', () => {
  const text = 'Compare:\n  first  value\n\tsecond\n\n说明';
  for (const line of [text + '[Image #1]', '[Image 1] ' + text, text + '\n\n@/u/phone-images/a.jpg']) {
    expect(wordsBeside(line)).toBe(text);
    expect(shownWords(line)).toBe('[1 张图片] ' + text);
    expect(sameWords(line, text, 1)).toBe(true);
  }
  expect(wordsBeside('[Image #1] [Image #2]')).toBe('');
  expect(shownWords('one [Image #1] two  words')).toBe('[1 张图片] one two  words');
  expect(shownWords(text)).toBe(text);
});

test('picture-only bubbles have no copy gesture, but captions and tap actions still work', () => {
  const output = execFileSync(process.execPath, [new URL('./native/picture-copy.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  // Disabled, tap, copy: no copy gesture for a thumbnail without words.
  expect(JSON.parse(output)).toEqual([
    [true, false, false], [false, false, true], [false, false, true],
    [false, true, false], [false, true, true], [true, false, false],
  ]);
});

test('written while the computer is away, a message still knows its conversation', () => {
  const live = { state: 'live', session: 's2', card: { session: 's2' } as Card } as const;
  expect(messageTargets('s1', true, live)).toEqual({ draftSession: 's1', sendSession: 's1' });
  expect(messageTargets(null, false, live)).toEqual({ draftSession: 's2', sendSession: 's2' });
  expect(messageTargets(null, true, live)).toEqual({ draftSession: 's2', sendSession: null });
  expect(messageTargets(null, false, { ...live, card: undefined })).toEqual({ draftSession: 's2', sendSession: null });
  expect(messageTargets(null, false, { state: 'live', session: undefined })).toEqual({ draftSession: null, sendSession: null });
});

test('a bubble uses exact uploaded paths, and keeps ambiguous image tags as labels', () => {
  const a = '/u/fibo/phone-images/a.png';
  const b = '/u/fibo/phone-images/b.png';
  const sent: SentPictures[] = [
    { machine: 'm', terminal: 't', session: 's', paths: [a], files: ['a.jpg'] },
    { machine: 'm', terminal: 't', session: 's', paths: [b], files: ['b.jpg'] },
    { machine: 'm', terminal: 't', files: ['unknown.jpg'] },
  ];
  expect(picturesFor(sent, 'm', 't', 's', `看图 @${a}`)).toEqual(['a.jpg']);
  expect(picturesFor(sent, 'm', 't', 's', `看图 @${b}`)).toEqual(['b.jpg']);
  expect(picturesFor(sent, 'm', 't', 's', '看图[Image #1]')).toBeNull();
  expect(picturesFor(sent, 'm', 't', 's', `看图 @${b} [Image #2]`)).toBeNull();
  expect(picturesFor(sent, 'm', 't', 'other', `看图 @${a}`)).toBeNull();
  expect(picturesFor(sent, 'other', 't', 's', `看图 @${a}`)).toBeNull();
  expect(wordsBeside('[Image #1] [Image #2] 看这两张')).toBe('看这两张');
});

test('a running conversation logs only [Image #1]; the line its bubble was retired by shows the copies', () => {
  // 2026-12-08 walk: the bubble read 「[1 张图片]」 with the picture on the phone.
  const line = 'phone-walk: what text is on it?[Image #1]';
  let sent: SentPictures[] = [{ machine: 'm', terminal: 't', session: 's', paths: ['/u/a.png'], files: ['a.jpg'], id: 'k' }];
  expect(picturesFor(sent, 'm', 't', 's', line, 100)).toBeNull();
  sent = pairLogged(sent, 'k', 100, line);
  // Read again later (the chat reopened, the history loaded from the computer): the same line.
  expect(picturesFor(sent, 'm', 't', 's', line, 100)).toEqual(['a.jpg']);
  // The same words sent again, or another conversation, keep their label.
  expect(picturesFor(sent, 'm', 't', 's', line, 160)).toBeNull();
  expect(picturesFor(sent, 'm', 't', 'other', line, 100)).toBeNull();
  // Two tags never take one copy.
  expect(picturesFor(sent, 'm', 't', 's', '[Image #1][Image #2]', 100)).toBeNull();
  // The first pairing stands.
  expect(pairLogged(sent, 'k', 160, line)).toBe(sent);
});

test('the oldest sends fall off, so their copies can be deleted', () => {
  const s = (n: number): SentPictures => ({ machine: 'm', terminal: 't', files: [`${n}.jpg`] });
  const { kept, dropped } = keepNewest([s(1), s(2), s(3)], 2);
  expect(kept.flatMap((x) => x.files)).toEqual(['2.jpg', '3.jpg']);
  expect(dropped.flatMap((x) => x.files)).toEqual(['1.jpg']);
});

test('picturesFor reuses the stored files array reference for exact single-send matches', () => {
  const a = '/u/fibo/phone-images/a.png';
  const b = '/u/fibo/phone-images/b.png';
  const files = ['a.jpg', 'b.jpg'];
  const sent: SentPictures[] = [{ machine: 'm', terminal: 't', session: 's', paths: [a, b], files }];
  const first = picturesFor(sent, 'm', 't', 's', `看这两张 @${a} @${b}`);
  const second = picturesFor(sent, 'm', 't', 's', `看这两张 @${a} @${b}`);
  expect(first).toBe(files);
  expect(second).toBe(first);
});
