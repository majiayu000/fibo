import { Pressable, View } from 'react-native';
import { confirm, oops } from '../actions';
import { tr } from '../i18n';
import { type Unsent, drop, join, retry } from '../store/outbox';
import { Btn } from './kit';
import { Mine } from './message';

export function UnsentLine({ item, device, online, onHoldChange }: {
  item: Unsent;
  device?: string;
  online: boolean;
  onHoldChange: (held: boolean) => void;
}) {
  const { id, text, error, draftInstance } = item;
  const samePairing = !!device && item.device === device;
  const canRetry = samePairing && !!error;
  const reason = samePairing ? error : tr('这条消息的配对已更换或无法确认。请先检查原对话，再手动发送。');
  // Put the available action before the error, which can be several lines long.
  const held = canRetry ? item.held : undefined;
  const note = held !== undefined
    ? tr('没发出去：电脑的输入框里有没发的字「{words}」。在电脑上处理完，点一下重发；按住删除', { words: held })
    : canRetry
    ? tr('没发出去（点一下重发，按住删除）：{why}', { why: reason })
    : reason ? tr('没发出去（按住删除）：{why}', { why: reason })
    : online ? tr('等待发送（按住删除）') : tr('重连后发送（按住删除）');
  const again = async () => {
    if (item.spent && !(await confirm(tr('再发一次？'), tr('电脑没有确认上一次的结果，这句话可能已经发出去了。请先看一眼对话，再发可能会重复。'), tr('再发一次')))) return;
    await retry(id).catch(() => oops(tr('未能保存重试状态，请重试')));
  };
  const remove = () => drop(id).catch(() => oops(tr('未能删除待发送消息，请重试')));
  const line = (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={text}
      accessibilityHint={canRetry ? tr('点一下重发，按住删除') : note}
      accessibilityActions={[{ name: 'delete', label: tr('删除') }]}
      onAccessibilityAction={({ nativeEvent }) => {
        if (nativeEvent.actionName === 'delete') void remove();
      }}
      onPress={canRetry ? again : undefined}
      onLongPress={() => {
        onHoldChange(true);
        void remove();
      }}
      onPressOut={() => onHoldChange(false)}
    >
      <Mine text={text} note={note} tone={reason ? 'error' : 'pending'} />
    </Pressable>
  );
  if (held === undefined || !draftInstance) return line;
  const both = () => join(id, draftInstance).catch(() => oops(tr('未能保存重试状态，请重试')));
  return (
    <View style={{ gap: 6 }}>
      {line}
      <View style={{ flexDirection: 'row', justifyContent: 'flex-end' }}>
        <Btn label={tr('接在那些字后面一起发')} onPress={both} />
      </View>
    </View>
  );
}
