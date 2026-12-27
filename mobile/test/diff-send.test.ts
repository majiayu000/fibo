import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('Changes sends one instruction while pending and unlocks after rejection, success or cancel', () => {
  const output = execFileSync(process.execPath, [new URL('./native/diff-send.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  const send = (text: string) => ['m', { id: 't', session: 's' }, text];
  expect(JSON.parse(output)).toEqual({
    held: ['没发出去：电脑的输入框里有没发的字。这条在对话的「未发送」里，可以在那里选择一起发'],
    queued: ['前面还有消息待发，这条已存到对话的「未发送」里'],
    writes: [send('提交吧'), send('fix title'), send('提交吧')],
    errors: ['declined'],
    commitPending: [true, true], retry: [false, false],
    changePending: [true, true], ready: [false, false], end: [false, false],
  });
});
