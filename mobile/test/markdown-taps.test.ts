import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('a tap in a reply opens, previews or copies and says so; the computer’s own address never opens here', () => {
  const output = execFileSync(process.execPath, [new URL('./native/markdown-taps.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 10_000, env: { ...process.env, FIBO_PHONE_LANG: 'zh' },
  });
  const got = JSON.parse(output);
  const copied = (path: string) => [['copy', path], ['say', `已复制路径 ${path}`]];
  const here = (url: string) => [['copy', url], ['say', `这个地址只能在电脑上打开，已复制 ${url}`]];
  const addresses = [
    ['web', ['open', 'https://fibo.page']],
    ['dev', ...here('http://localhost:3000/a')],
    ['http://127.0.0.1:8080', ...here('http://127.0.0.1:8080')],
  ];
  // The path inside a link's words goes where the link goes.
  const last = [['docs/a.md', ['open', 'https://fibo.page/a']]];
  expect(got.media).toEqual([
    ...addresses,
    ['page', ['preview', 'out/page.html', 'link']],
    ['pdf', ...copied('out/a.pdf')],
    ['shot', ['preview', 'out/shot.png', 'link']],
    ['gone', ...copied('out/a.psd')],
    ['src/a.ts:12', ['preview', 'src/a.ts', 'code']],
    ...last,
  ]);
  // An older computer: links copy as before, pictures and backticks are words.
  expect(got.kept).toEqual([...addresses, ['page', ...copied('out/page.html')], ['pdf', ...copied('out/a.pdf')], ...last]);
});
