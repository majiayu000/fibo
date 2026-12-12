// This review is never a routable screen. Its only input is a live Noise response.
import { useEffect, useRef, useState } from 'react';
import { Modal, ScrollView, Text, View } from 'react-native';
import { approveNotification, oops } from '../actions';
import { tr } from '../i18n';
import { cardTitle } from '../ui/format';
import { Wide, mono, useBottom, useTop } from '../ui/kit';
import { useTheme } from '../ui/theme';
import { useSettled } from '../ui/useHold';
import type { Review } from './response';

export function ReviewSheet({ review, close }: { review: Review; close: () => void }) {
  const t = useTheme();
  const top = useTop();
  const bottom = useBottom();
  const { card, ask, name } = review;
  const [busy, setBusy] = useState(false);
  const [expired, setExpired] = useState(false);
  const sending = useRef(false);
  const settled = useSettled(JSON.stringify([name, card.session, review.path, ask.subject, ask.detail]));
  useEffect(() => {
    const timer = setTimeout(() => setExpired(true), Math.max(0, review.expires * 1000 - Date.now()));
    return () => clearTimeout(timer);
  }, [review]);
  const gone = expired || !review.current();
  const send = async () => {
    if (sending.current || gone || !settled.passes() || !review.current()) return;
    sending.current = true;
    setBusy(true);
    try {
      const done = await approveNotification(review.machine, card.id, ask, async () => {
        const result = await review.confirm();
        if (result !== 'sent') throw new Error(result);
      });
      if (done) close();
    } catch (error) {
      setExpired(true);
      oops(error instanceof Error && error.message === 'uncertain'
        ? tr('没有收到审批回执，请在对话中核对结果。')
        : tr('无法核对原审批，请重新查看对话。'));
    } finally {
      sending.current = false;
      setBusy(false);
    }
  };
  return (
    <Modal visible animationType="slide" onRequestClose={() => { if (!busy) close(); }}>
      <View style={{ flex: 1, paddingTop: top + 20, paddingHorizontal: 20, paddingBottom: bottom + 16, gap: 14, backgroundColor: t.bg }}>
        <Text style={{ color: t.dim, fontSize: 14 }}>{name} · {cardTitle(card)}</Text>
        <Text style={{ color: t.text, fontSize: 21 }}>{tr('确认本次审批')}</Text>
        <ScrollView style={{ flex: 1 }} contentContainerStyle={{ gap: 12 }}>
          <Text style={{ color: t.text, fontSize: 16 }}>{tr('允许读取这个文件？')}</Text>
          <Text selectable style={{ fontFamily: mono, color: t.text, backgroundColor: t.well, padding: 14, borderRadius: 12 }}>{review.path}</Text>
          {ask.subject !== review.path && <Text selectable style={{ fontFamily: mono, color: t.dim }}>{ask.subject}</Text>}
        </ScrollView>
        {gone && <Text style={{ color: t.err }}>{tr('无法核对原审批，请重新查看对话。')}</Text>}
        <View style={{ flexDirection: 'row', gap: 12 }}>
          <View style={{ flex: 1 }}><Wide label={tr('取消')} kind="grey" disabled={busy} onPress={close} /></View>
          <View style={{ flex: 1 }}><Wide label={tr('允许一次')} kind="allow" disabled={busy || gone || !settled.ready} onPress={send} /></View>
        </View>
      </View>
    </Modal>
  );
}
