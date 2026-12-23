// The new task being written: which computer, directory and Agent, and what to ask. Kept
// in memory while you go off to pick a directory and come back.
import { useSyncExternalStore } from 'react';
import { type DraftBody, MAX_SAVED_DRAFTS } from './chatDraft';

export type Draft = {
  machine?: string;
  device?: string;
  cwd?: string;
  /** What the picker knew of the directory: 「git · main · 2 个改动」. */
  about?: string;
  /** The space it goes in, when chosen or read off the directory; none means the computer's first. */
  space?: string;
  /** The Agent picked, by the id its computer gives it; none means that computer's default. */
  agent?: string;
  /** The model picked for that Agent, and how hard it thinks; none means the computer's default. */
  model?: string;
  effort?: string;
  prompt: string;
  /** The conversation to pick back up instead of starting one. */
  resume?: { id: string; title: string; updated: number };
  /** What was asked for in tasks that failed after their page or its choices had changed. */
  failed?: DraftBody[];
};

let draft: Draft = { prompt: '' };
const listeners = new Set<() => void>();

export function setDraft(patch: Partial<Draft>) {
  draft = { ...draft, ...patch };
  listeners.forEach((l) => l());
}

export const getDraft = () => draft;

/** Kept beside the box and offered there: never written over what is in it now. */
export function keepFailed(task: DraftBody) {
  if (task.text || task.pictures.length) setDraft({ failed: [...(draft.failed ?? []), task].slice(-MAX_SAVED_DRAFTS) });
}

export const resetDraft = () => setDraft({ cwd: undefined, about: undefined, space: undefined, prompt: '', resume: undefined });

export const useDraft = () =>
  useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => draft,
  );
