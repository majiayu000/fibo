import type { ControlTarget } from '../remote/agentControl';
import type { AgentControls } from '../remote/hub';
// What a message sent while the Agent works becomes, per CLI: the phone pastes it and presses
// Enter, and each CLI decides. Measured on the real CLIs (docs/phone-app/cli-turn-input.md):
// Claude Code queues it for after the step at hand, Codex puts it into the step now. A CLI not
// measured is not told either way.
import { tk } from '../i18n';

/** Words here are `tk` keys: say them with `tr` where shown. */
export type BusyWords = {
  /** The composer's placeholder while it works. */
  placeholder: string;
  /** Under the message just sent, until the log has it. */
  note: string;
};

const QUEUES: BusyWords = {
  placeholder: tk('它还在做事：现在发的，做完手头这一步就会看到'),
  note: tk('已排队 · 它做完手头这一步就会看到'),
};

const STEERS: BusyWords = {
  placeholder: tk('它还在做事：现在发的会马上插进这一步'),
  note: tk('已插进去 · 它这一步里就会看到'),
};

const UNKNOWN: BusyWords = {
  placeholder: tk('它还在做事：现在发的会交给它'),
  note: tk('已发给它 · 它还在做事'),
};

export type How = 'queue' | 'steer';

/** The confirmation can only control the turn shown when it was opened. */
export function queuedControlTarget(
  selected: ControlTarget | null, session: string | null, turn: string, available: boolean,
) {
  return available && selected?.session === session && selected.turn === turn ? selected : null;
}

/** Said under a message sent with a `how` the computer pressed the key for. */
export const HOW_NOTE: Record<How, string> = { queue: QUEUES.note, steer: STEERS.note };

/** Whether this CLI was measured to queue and steer on keys the computer knows (host `turn_input`). */
export function steerable(controls: AgentControls | null | undefined) {
  return !!controls?.steer;
}

/** Whether the host adapter can send its queue now with an empty composer. */
export function sendsNow(controls: AgentControls | null | undefined) {
  return !!controls?.send_now;
}

/** Under a queued message the phone can send now; after that is done. */
export const QUEUED_TAP = tk('排队中 · 点一下可以立刻发送');
export const SENT_NOW = tk('已立刻发送 · 它马上会看到');

// An explicit delivery mode takes precedence over the agent's default Enter key.
export function whileBusy(controls: AgentControls | null | undefined, how?: How): BusyWords {
  const mode = how ?? controls?.busy_input;
  if (mode === 'queue') return QUEUES;
  if (mode === 'steer') return STEERS;
  return UNKNOWN;
}

/**
 * After a send the box is empty and the send key turns into 停下 under the same thumb: a second
 * tap meant for 发送 would stop the turn just asked for (11-21 review). It stays deaf this long.
 */
export const STOP_AFTER_SEND_MS = 1000;

/** Whether a tap on 停下 counts, `sentAt` the last send (0 for none). */
export const stopCounts = (sentAt: number, now: number) => now - sentAt >= STOP_AFTER_SEND_MS;
