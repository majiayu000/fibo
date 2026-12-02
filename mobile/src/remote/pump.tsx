// New messages send on reconnect. Already attempted messages only ask for their old receipt.
import { useEffect, useRef } from 'react';
import { outboxPersistence, outboxState, useOutbox, type Unsent } from '../store/outbox';
import { getMachine, remote, supports, useHub } from './hub';
import { lookupReceipt, sendQueued } from './outbox-flow';
import { oops } from '../actions';
import { tr } from '../i18n';
import type { Link } from './named';

export async function checkOutbox(item: Unsent) {
  const link = remote(item.machine);
  if (!link || link.ended) throw new Error(tr('电脑没连上'));
  if (!supports(getMachine(item.machine), 'receipt')) {
    throw new Error(tr('这台电脑暂不能查回执，请先核对原对话'));
  }
  const state = await lookupReceipt(item, link, outboxPersistence);
  if (state === 'missing') throw new Error(tr('没查到原回执，请先核对原对话'));
  if (state === 'uncertain' || state === 'unavailable') throw new Error(tr('发送结果仍待确认，请先核对原对话'));
}

export function Pump() {
  const { loaded, machines } = useHub();
  const items = useOutbox();
  const flying = useRef(new Set<string>());
  const storageFailed = useRef(new Set<string>());
  // A heartbeat may redraw many times on the same link. Query each item once per link.
  const checked = useRef(new WeakMap<Link, Set<string>>());
  useEffect(() => {
    if (!loaded) return;
    const lookup = async (u: Unsent, link: Link) => {
      if (!supports(getMachine(u.machine), 'receipt') || link.ended) return;
      let seen = checked.current.get(link);
      if (!seen) checked.current.set(link, seen = new Set());
      if (seen.has(u.id)) return;
      seen.add(u.id);
      await lookupReceipt(u, link, outboxPersistence);
    };
    const run = (u: Unsent, work: () => Promise<unknown>) => {
      flying.current.add(u.id);
      work().catch(() => {
        storageFailed.current.add(u.id);
        oops(tr('未能保存待发送消息的状态，已暂停自动重试。请重启 Fibo 后再试；原消息编号会保留，避免重复执行。'));
      }).finally(() => flying.current.delete(u.id));
    };
    for (const u of items) {
      if (flying.current.has(u.id) || storageFailed.current.has(u.id)) continue;
      const m = machines.find((x) => x.id === u.machine);
      if (!m) continue;
      const link = remote(u.machine);
      if (!link || link.ended || m.status !== 'online') continue;
      const state = outboxState(u);
      if (state === 'refused') continue;
      if (state === 'unconfirmed') {
        if (m.ops.includes('receipt') && !checked.current.get(link)?.has(u.id)) {
          run(u, () => lookup(u, link));
        }
        continue;
      }
      if (!m.ops.includes('send')) continue;
      const card = m.cards.find((c) => c.id === u.terminal);
      if (card?.approval || card?.trust || card?.update) continue;
      run(u, async () => {
        if (await sendQueued(u, link, outboxPersistence) === 'uncertain') {
          const current = remote(u.machine);
          if (current) await lookup(u, current);
        }
      });
    }
  }, [items, loaded, machines]);
  return null;
}
