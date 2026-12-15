// Renders one pending (in-flight, queued, steered, or delivered-awaiting-log) chat bubble.
import { memo } from 'react';
import { tr } from '../i18n';
import type { AgentControls } from '../remote/hub';
import { type Pending, pendingBubbleState } from '../store/pending';
import { HOW_NOTE, QUEUED_TAP, SENT_NOW, whileBusy } from './busy';
import { Mine } from './message';

/** A message on its way, as its bubble shows it. */
export const pendingText = (p: Pending) =>
  p.pictures ? `${tr('[{n} 张图片]', { n: p.pictures })} ${p.text}`.trim() : p.text;

export const PendingLine = memo(function PendingLine({
  p,
  awaitingLog,
  running,
  waiting,
  currentTurn,
  canSendNow,
  controls,
  onOpenQueued,
}: {
  p: Pending;
  awaitingLog: boolean;
  running: boolean;
  waiting: boolean;
  currentTurn: string;
  canSendNow: boolean;
  controls?: AgentControls | null;
  onOpenQueued: () => void;
}) {
  const text = awaitingLog ? tr('等待会话记录确认…') : pendingText(p);
  // The pictures as picked show while it sends, in place of 「[N 张图片]」.
  const uris = !awaitingLog && p.uris?.length ? p.uris : undefined;
  const bubble = pendingBubbleState(p, { awaitingLog, running, waiting, currentTurn, canSendNow });
  if (bubble.kind === 'queued-tap') {
    return <Mine text={text} note={tr(QUEUED_TAP)} tone="queued" onPress={onOpenQueued} />;
  }
  if (bubble.kind === 'delivered') {
    return <Mine text={uris ? p.text : text} pictures={uris} at={p.at} copyable />;
  }
  const note = bubble.reason === 'sent-now'
    ? tr(SENT_NOW)
    : bubble.reason === 'how' && p.how
      ? tr(HOW_NOTE[p.how])
      : bubble.reason === 'busy'
        ? tr(whileBusy(controls).note)
        : tr('发送中…');
  return <Mine text={uris ? p.text : text} pictures={uris} note={note} tone="pending" />;
});
