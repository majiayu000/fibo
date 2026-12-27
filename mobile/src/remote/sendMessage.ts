// A chat message leaving this phone, and what becomes of one the computer holds back: words
// somebody left in the terminal's input box would go out joined to it, so the computer types
// nothing and says what they are (`senddraft`).
import { tr } from '../i18n';
import { type HeldDraft, enqueue, unsent } from '../store/outbox';
import type { Picture } from '../ui/pictures';
import { type Machine, getMachine, supports, write } from './hub';
import type { Card, SendReply } from './types';

/**
 * A join still asks the writer to check the box. Only the revision the person saw
 * may go out with this message. An ordinary send never carries that permission.
 */
export async function sendMessage(
  m: Machine | undefined,
  machine: string,
  fields: Record<string, unknown>,
  device: string | undefined,
  draftInstance?: string,
): Promise<HeldDraft | undefined> {
  const check = supports(m, 'senddraft');
  if (draftInstance && !check) throw new Error(tr('电脑无法核对原来的草稿，请先在电脑上处理'));
  const reply = await write<SendReply | undefined>(
    machine, 'send', { ...fields, ...(check ? { draft: 'ask' } : {}), ...(draftInstance ? { draft_instance: draftInstance } : {}) }, { device },
  );
  if (typeof reply?.draft === 'string') return { held: reply.draft, draftInstance: reply.draft_instance };
}

export type Message = { machine: string; device: string; terminal: string; session: string; text: string; images?: string[]; steer?: boolean };

/** Sends from a page, returning why the message stayed in the outbox, if it did. */
export async function sendOrKeep(m: Machine | undefined, msg: Message, how?: 'queue' | 'steer'): Promise<'queued' | 'held' | undefined> {
  const { machine, device, terminal, session, text, images } = msg;
  const kept = { machine, device, terminal, session, text, ...(images?.length ? { images } : {}), ...(how === 'steer' ? { steer: true as const } : {}) };
  // The link can be back while the first message is still waiting for a receipt or a retry.
  if (session && unsent().some((u) => u.machine === machine && u.device === device && u.terminal === terminal && u.session === session)) {
    await enqueue(kept).catch(() => {
      throw new Error(tr('未能保存待发送消息，草稿已保留，请重试'));
    });
    return 'queued';
  }
  const held = await sendMessage(m, machine, {
    terminal, session, text, enter: true, ...(images?.length ? { images } : {}), ...(how ? { how } : {}),
  }, device);
  if (held === undefined) return;
  await enqueue({ ...kept, ...held, error: heldBack() }).catch(() => {
    throw new Error(tr('电脑的输入框里有没发的字，这条也没能存进「未发送」，草稿已保留，请重试'));
  });
  return 'held';
}

/** Feedback belongs to the conversation shown when the action started, even after a reconnect. */
export function sendToConversation(machine: string, card: Pick<Card, 'id' | 'session'>, text: string) {
  const m = getMachine(machine);
  return sendOrKeep(m, { machine, device: m?.link.device ?? '', terminal: card.id, session: card.session ?? '', text });
}

/** Why a held message did not go, short enough for the inbox; the words themselves show beside it. */
export const heldBack = () => tr('电脑的输入框里有没发的字');

/** Uploads what the message shows first; the computer pastes each path before the words. */
export async function upload(machine: string, terminal: string, pictures: Picture[], device: string) {
  const images: string[] = [];
  for (const p of pictures) images.push((await write<{ path: string }>(machine, 'image', { terminal, data: p.base64 }, { device })).path);
  return images;
}
