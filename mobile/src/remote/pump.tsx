// Sends what waits in the outbox as soon as its computer is online again; nothing to draw.
import { useEffect, useRef } from 'react';
import { claim, drop, hold, mark, useOutbox } from '../store/outbox';
import { Refused } from './client';
import { supports, useHub } from './hub';
import { heldBack, sendMessage } from './sendMessage';
import { oops } from '../actions';
import { tr } from '../i18n';
import { steerable } from '../ui/busy';
import { stillBlocks, waitView } from '../ui/waits';

export function Pump() {
  const { loaded, machines } = useHub();
  const items = useOutbox();
  const flying = useRef(new Set<string>());
  const storageFailed = useRef(new Set<string>());
  useEffect(() => {
    if (!loaded) return;
    // Drain strictly FIFO per (machine, terminal): a flying, failed, or waiting item blocks
    // later items for the same terminal so messages cannot overtake each other.
    const blockedLanes = new Set<string>();
    for (const u of items) {
      const lane = `${u.machine}\0${u.terminal}`;
      if (flying.current.has(u.id) || storageFailed.current.has(u.id)) {
        blockedLanes.add(lane);
        continue;
      }
      const failed = () => {
        storageFailed.current.add(u.id);
        oops(tr('未能保存待发送消息的状态，已暂停自动重试。请重启 Fibo 后再试；原消息编号会保留，避免重复执行。'));
      };
      const m = machines.find((x) => x.id === u.machine);
      // Its computer was removed from this phone: nowhere for it to go.
      if (!m) {
        flying.current.add(u.id);
        drop(u.id).catch(failed).finally(() => flying.current.delete(u.id));
        continue;
      }
      if (u.error) {
        blockedLanes.add(lane);
        continue;
      }
      const device = u.device;
      if (!device || device !== m.link.device) {
        blockedLanes.add(lane);
        flying.current.add(u.id);
        mark(u.id, tr('这条消息的配对已更换或无法确认。请先检查原对话，再手动发送。'))
          .catch(failed).finally(() => flying.current.delete(u.id));
        continue;
      }
      if (blockedLanes.has(lane)) continue;
      if (m.status !== 'online' || !m.ops.includes('send')) {
        blockedLanes.add(lane);
        continue;
      }
      const card = m.cards.find((c) => c.id === u.terminal);
      // A queued message cannot confirm a menu warning on the user's behalf.
      const waiting = card?.phase === 'waiting' ? card.waiting : null;
      const kind = card?.wait_kind;
      if (card?.trust || card?.update || card?.hooks || stillBlocks(!!card?.approval, waitView(waiting, kind), waiting, kind)) {
        blockedLanes.add(lane);
        continue;
      }
      blockedLanes.add(lane);
      flying.current.add(u.id);
      // As the box sends it while the Agent works: after this turn, not into the step at hand
      // unless that was picked.
      const how = card?.phase === 'working' && supports(m, 'steer') && steerable(card.controls) ? (u.steer ? 'steer' : 'queue') : undefined;
      void claim(u.id, how).then((sending) => {
        if (!sending) return;
        const fields: Record<string, unknown> = {
          terminal: u.terminal, text: u.text, enter: true, request: u.id,
          ...(u.session ? { session: u.session } : {}), ...(sending.how ? { how: sending.how } : {}),
          ...(sending.images?.length ? { images: sending.images } : {}),
        };
        return sendMessage(m, u.machine, fields, device, sending.draftInstance)
          .then((held) => (held === undefined ? drop(u.id) : hold(u.id, held, heldBack())), (e) => mark(u.id, (e as Error).message, e instanceof Refused));
      })
        .catch(failed)
        .finally(() => flying.current.delete(u.id));
    }
  }, [items, loaded, machines]);
  return null;
}
