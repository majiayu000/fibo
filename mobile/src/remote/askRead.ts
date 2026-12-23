// Reading an approval until it is read: the computer's reason when it could not, and when to try
// again. Apart from the hook so tests run it without a screen.
import type { Ask } from '../ui/parse';

/** After a failed read: soon at first, then every half minute, while the screen is open. */
export const retryDelay = (failures: number) => Math.min(30_000, 2000 * 2 ** Math.max(0, failures - 1));

/** What was read stays to look at, but a read that failed since may mean the computer has moved
 *  on: without `device` and `instance` nothing can answer it (`canAnswer`). */
export function unanswerable(ask: Ask): Ask {
  const { device: _device, instance: _instance, ...shown } = ask;
  return shown;
}

/**
 * Calls `read` now and, each time it fails, again after `retryDelay`. `failed` hears the reason.
 * Stops at the first success, or when the returned function is called; what comes back after that
 * is dropped.
 */
export function untilRead<T>(read: () => Promise<T>, got: (reply: T) => void, failed: (why: string) => void): () => void {
  let live = true;
  let failures = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const go = () => {
    read().then(
      (reply) => { if (live) got(reply); },
      (e: Error) => {
        if (!live) return;
        failures++;
        failed(e.message);
        timer = setTimeout(go, retryDelay(failures));
      },
    );
  };
  go();
  return () => {
    live = false;
    clearTimeout(timer);
  };
}
