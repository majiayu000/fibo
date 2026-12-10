// This phone's counts of Claude's next-prompt suggestions; see `suggestionCounts`.
import { useSyncExternalStore } from 'react';
import { rememberedFile } from './fileKv';
import { NONE, type SuggestionStats } from './suggestionCounts';

export const suggestionStats = rememberedFile<SuggestionStats>('mooring.suggestions', NONE);
export const useSuggestionStats = () => useSyncExternalStore(suggestionStats.subscribe, suggestionStats.get);
