import { useEffect } from 'react';
import { STOP_UNSURE } from '../remote/named';
import { tr } from '../i18n';

/** 停下 whose answer was lost: once the computer is back and its card says the turn is no longer
 *  under way, the card has answered, and the notice that nobody knows goes. */
export function useStopUnsure(settled: boolean, notice: string, clear: () => void) {
  useEffect(() => {
    if (settled && notice === tr(STOP_UNSURE)) clear();
  }, [settled, notice, clear]);
}
