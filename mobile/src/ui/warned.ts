import type { Machine } from '../remote/types';

/** What a computer says is broken on it. Offline, what it last said is no news. */
export const warned = (m: Machine): string[] => (m.status === 'online' ? m.warnings ?? [] : []);
