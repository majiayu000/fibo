import type { AgentControls } from '../remote/hub';
// The words around changing a running Agent's model or permission mode. What is offered and what
// is on come from the computer, which reads them off the CLI; a phone counts no keys.
import { notUi, tr } from '../i18n';

export type ModeKind = 'model' | 'permission' | 'effort';

/** CLIs whose effort the computer reads and sets (host `agents/modes_effort.rs`). */
export const hasEffort = (controls: AgentControls | null | undefined) => !!controls?.effort;

export type ModeOption = { key: string; label: string; detail?: string; current?: boolean; full?: boolean };
export type ModeOptions = { options: ModeOption[]; note?: string };

/** The word the computer uses on a card for the mode that stops asking. */
export const FULL_WORDS = notUi('全部放行');

export const isFull = (full: boolean | null | undefined) => full === true;

/**
 * Whether a list row says so: only when it is the exception. Most of a person's sessions may run
 * this way from the start (the first real inbox had the word on all 24), and then it says nothing
 * and takes the room of what each is doing. The chat's own tag always says.
 */
export const rowSaysFull = (card: { permission_full?: boolean | null }, cards: { permission_full?: boolean | null }[]) =>
  isFull(card.permission_full) && cards.some((c) => c.permission_full === false);

/** What the second confirmation says: the consequence, in so many words. Getters, so the words follow the language. */
export const FULL_CONFIRM = {
  get title() {
    return tr('切到「全部放行」？');
  },
  get detail() {
    return tr('它之后跑命令、改文件都不再问你，手机上也不会再有审批卡片。这次会话一直这样，直到你切回来。');
  },
  get ok() {
    return tr('切到全部放行');
  },
};

export const kindName = (kind: ModeKind) => ({ model: tr('模型'), permission: tr('权限'), effort: tr('强度') })[kind];

/** Live permission read directly from the terminal (`modes` / `setmode`) before the card catches up. */
export type LivePermission = {
  session: string;
  forTurn: string;
  cardPermission: string | null;
  cardPermissionFull: boolean | null;
  label: string;
  full: boolean | null;
};

/** The option marked active in a `modes` response, if the CLI reported one. */
export const currentMode = (got: ModeOptions | null | undefined): ModeOption | null =>
  got?.options.find((o) => o.current) ?? null;

/**
 * Resolves the permission shown in the conversation sheet: uses a live screen reading while
 * the card still holds the exact stale snapshot it was observed against (e.g. Claude exited
 * plan mode back to manual, while the card still lags on 「只做计划」), and drops the local
 * reading immediately once the session, turn, or server card permission moves on.
 */
export function resolvePermission(
  card: { permission?: string | null; permission_full?: boolean | null } | undefined,
  live: LivePermission | null,
  session: string | null,
  forTurn: string,
): { permission: string | null; permissionFull: boolean | null } {
  const cardPermission = card?.permission ?? null;
  const cardPermissionFull = card?.permission_full ?? null;
  if (
    live
    && session !== null
    && live.session === session
    && live.forTurn === forTurn
    && live.cardPermission === cardPermission
    && live.cardPermissionFull === cardPermissionFull
  ) {
    return { permission: live.label, permissionFull: live.full };
  }
  return { permission: cardPermission, permissionFull: cardPermissionFull };
}

/**
 * Claude's `modes(kind: 'permission')` reads the terminal footer without sending any keys,
 * so the sheet can silently sync it when idle. Codex opens `/permissions` in the terminal,
 * so it is only queried when the user explicitly opens the permission picker.
 */
export function canProbeLivePermission(
  card: { agent?: string | null; phase?: string; approval?: string | null; waiting?: string | null; trust?: unknown; update?: unknown; hooks?: unknown } | undefined,
  online: boolean,
  canSetMode: boolean,
): boolean {
  return online
    && canSetMode
    && card?.agent === 'claude'
    && card.phase === 'idle'
    && !card.approval
    && !card.waiting
    && !card.trust
    && !card.update
    && !card.hooks;
}
