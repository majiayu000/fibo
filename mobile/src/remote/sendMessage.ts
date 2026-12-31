// A chat message leaving this phone, and what becomes of one the computer holds back: words
// somebody left in the terminal's input box would go out joined to it, so the computer types
// nothing and says what they are (`senddraft`).
import { tk, tr } from '../i18n';
import { chatDraftKey } from '../store/chatDraft';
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

export type Message = { machine: string; device: string; terminal: string; session: string; text: string; images?: string[]; pictures?: Picture[] };

export const CHECK_PREVIOUS = tk('前一条可能已发出，后续消息未发送。重发前请先核对电脑上的对话和输入框。');

// A chat can reopen or send feedback from Diff before its first picture has uploaded.
// Only wait for the previous send or save, never for the outbox to drain.
// A failed upload hasn't touched the terminal. A missing send receipt can
// mean the terminal still contains a picture or words. Stop all waiting sends.
const sending = new Map<string, Promise<boolean>>();

function currentTarget({ machine, device, terminal, session }: Message) {
  const current = getMachine(machine);
  if (!current || current.link.device !== device) throw new Error(tr('这条消息的配对已更换或无法确认。请先检查原对话，再手动发送。'));
  if (current.status === 'online' && session && current.cards.find((c) => c.id === terminal)?.session !== session) {
    throw new Error(tr('这段对话已经不在这个终端里了'));
  }
  return current;
}

/** Sends from a page, returning why the message stayed in the outbox, if it did. */
export function sendOrKeep(m: Machine | undefined, msg: Message, how?: 'queue' | 'steer', uploaded?: (images: string[]) => void) {
  const key = chatDraftKey(msg);
  const previous = sending.get(key);
  // An offline message must be saved immediately or stay in the draft. Saving
  // ahead of an unfinished upload would put it first when the outbox reconnects.
  if (previous && m?.status !== 'online') {
    return Promise.reject(new Error(tr('上一条还在发送，这条未排队。请稍后再发。')));
  }
  let uploading = false;
  async function send() {
    if (previous) {
      if (!(await previous)) throw new Error(tr(CHECK_PREVIOUS));
      m = currentTarget(msg);
    }
    if (msg.pictures?.length) {
      uploading = true;
      const images = await upload(msg.machine, msg.terminal, msg.pictures, msg.device);
      uploading = false;
      m = currentTarget(msg);
      uploaded?.(images);
      // Each CLI shows [Image #1] right before the words.
      msg = { ...msg, text: msg.text ? ` ${msg.text}` : '', images };
    }
    return sendReady(m, msg, how);
  }
  const next = send();
  const canContinue = next.then(() => true, () => uploading);
  sending.set(key, canContinue);
  return next.finally(() => {
    if (sending.get(key) === canContinue) sending.delete(key);
  });
}

async function sendReady(m: Machine | undefined, msg: Message, how?: 'queue' | 'steer'): Promise<'queued' | 'held' | undefined> {
  const { machine, device, terminal, session, text, images } = msg;
  const kept = { machine, device, terminal, session, text, ...(images?.length ? { images } : {}), ...(how === 'steer' ? { steer: true as const } : {}) };
  // The link can be back while the first message is still waiting for a receipt or a retry.
  if (session && device && (m?.status !== 'online' || unsent().some((u) =>
    u.machine === machine && u.device === device && u.terminal === terminal && u.session === session))) {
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
async function upload(machine: string, terminal: string, pictures: Picture[], device: string) {
  const images: string[] = [];
  for (const p of pictures) images.push((await write<{ path: string }>(machine, 'image', { terminal, data: p.base64 }, { device })).path);
  return images;
}
