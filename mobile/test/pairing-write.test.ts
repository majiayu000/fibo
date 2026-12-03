import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('in-flight and saved writes keep their original pairing across a rescan', () => {
  const output = execFileSync(process.execPath, [new URL('./native/pairing-write.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  expect(JSON.parse(output)).toEqual({
    first: 'old-device', reloaded: 'old-device', refused: true, savedRefused: true, unsupported: true,
    deliveries: [['old-device', 'same-id'], ['new-device', 'new-action']],
  });
});

test('an offline queue item has its original device before the first attempt', () => {
  const output = execFileSync(process.execPath, [new URL('./native/outbox-owner.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
    env: { ...process.env, FIBO_PHONE_LANG: 'zh' },
  });
  const notice = '这条消息的配对已更换或无法确认。请先检查原对话，再手动发送。';
  const send = {
    machine: 'synthetic-host', op: 'send', device: 'first-device',
    fields: { terminal: 'synthetic-pane', session: 'synthetic-conversation', text: 'same pairing', enter: true, request: 'same-first-id' },
  };
  expect(JSON.parse(output)).toEqual({
    callsWhileOffline: 0, ownerBeforeFirstAttempt: 'first-device', firstError: 'synthetic failure', remainingAfterSuccess: 0,
    saved: [
      { id: 'previous', text: 'previous pairing', device: 'first-device', error: notice },
      { id: 'without-owner', text: 'older row', device: 'missing', error: notice },
      { id: 'null-owner', text: 'older row', device: null, error: notice },
    ],
    notices: [], calls: [send, send],
  });
});
