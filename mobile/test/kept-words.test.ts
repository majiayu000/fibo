import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('words are kept through a send and a failed task, and a new task starts only what its computer has', () => {
  const output = execFileSync(process.execPath, [new URL('./native/kept-words.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000, env: { ...process.env, FIBO_PHONE_LANG: 'zh' },
  });
  expect(JSON.parse(output)).toEqual({
    spoken: { sent: ['first'], kept: 'second', notices: 1 },
    suggestion: {
      attempts: ['run tests'], uses: 1, beforeReply: '', retry: 'run tests', label: '发送建议：run tests',
      withText: false, withImage: false,
    },
    // The box the person moved on to is not written over.
    task: { handled: true, prompt: 'something else', failed: ['write the report'], told: true },
    offered: ['write the report'],
    agents: {
      // Nothing starts on a guess while the computer has not said what it has.
      reading: { ok: false, writes: [], told: expect.any(String), name: '…' },
      // It had Codex picked for another computer; this one has only its default.
      own: {
        name: 'Gemini CLI', pictures: false, last: false,
        words: { ok: false, writes: [{ op: 'open', agent: 'gemini' }], told: 'stop here' },
        picture: { ok: false, writes: [], told: expect.stringContaining('Gemini CLI') },
      },
      old: { name: 'Codex', pictures: true, last: true, words: { ok: false, writes: [{ op: 'open', agent: 'codex' }], told: 'stop here' } },
      flipped: 'claude',
    },
    models: {
      unsaid: ['Sol', [{ op: 'open', agent: 'codex' }]],
      picked: ['Luna · low', [{ op: 'open', agent: 'codex', model: 'luna', effort: 'low' }]],
      foreign: ['Sol', [{ op: 'open', agent: 'codex' }]],
      resumed: [null, [{ op: 'open' }]],
      older: [null, [{ op: 'open', agent: 'codex' }]],
    },
  });
});
