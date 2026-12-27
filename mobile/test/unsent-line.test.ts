import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

test('chat offers a failed send retry only for the current pairing', () => {
  const output = execFileSync(process.execPath, [new URL('./native/unsent-line.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5000,
  });
  const row = { text: 'Queued text', label: 'Queued text', role: 'button', accessibilityActions: [{ name: 'delete', label: 'Delete' }] };
  const pairingNote = "Not sent (hold to delete): The pairing for this message changed or couldn't be confirmed. Check the original conversation before sending it manually.";
  const stopped = { ...row, action: false, hint: pairingNote, note: pairingNote };
  expect(JSON.parse(output)).toEqual({
    held: {
      note: "Not sent: the computer's input box has unsent words, “half a sentence”. Deal with them there and tap to retry, or hold to delete",
      button: 'Send both together', actions: [['join', 'held', 'preview'], ['retry', 'held']], otherPairing: false, noInstance: false,
    },
    spent: [['asked'], ['delete', 'spent'], ['asked'], ['retry', 'spent'], ['delete', 'spent']],
    same: { ...row, action: true, hint: 'Tap to retry, hold to delete', note: 'Not sent (tap to retry, hold to delete): Reason from the outbox' },
    changed: stopped,
    unknown: stopped,
    unpaired: stopped,
    waiting: { ...row, action: false, hint: 'Sends after reconnecting (hold to delete)', note: 'Sends after reconnecting (hold to delete)' },
    queued: { ...row, action: false, hint: 'Waiting to send (hold to delete)', note: 'Waiting to send (hold to delete)' },
    changedBeforeError: stopped,
    unknownBeforeError: stopped,
    // Delete before reconnect can send the text, but don't unmount the active touch target.
    gesture: ['held', 'dequeued', 'released'],
    actions: [
      ['retry', 'same'], ['delete', 'same'], ['delete', 'changed'], ['delete', 'changed'], ['delete', 'unknown'],
      ['delete', 'unpaired'], ['delete', 'waiting'], ['delete', 'queued'], ['delete', 'changed-before-error'], ['delete', 'unknown-before-error'],
    ],
  });
});
