// A copy button's work: the text goes to the clipboard, and a note says so for a moment.
import * as Clipboard from 'expo-clipboard';
import { tr } from '../i18n';

/** On web the clipboard can decline a write by returning false, without throwing. */
export async function tryCopy(text: string): Promise<boolean> {
  try {
    return await Clipboard.setStringAsync(text);
  } catch {
    return false;
  }
}

/** How long 「已复制」 stays. */
export const NOTE_MS = 3000;

/** A button's latest tap owns both its result and the timer that clears it. */
export function createCopyNotice(setNote: (note: string) => void) {
  let attempt = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  function cancel() {
    attempt++;
    clearTimeout(timer);
  }
  async function copy(text: string, note: string) {
    cancel();
    const mine = attempt;
    setNote('');
    const ok = await tryCopy(text);
    if (mine !== attempt) return;
    setNote(ok ? note : tr('复制失败，重试'));
    timer = setTimeout(() => {
      if (mine === attempt) setNote('');
    }, NOTE_MS);
  }
  return { copy, cancel };
}
