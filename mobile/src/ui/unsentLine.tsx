import { Pressable } from 'react-native';
import { oops } from '../actions';
import { tr } from '../i18n';
import { type Unsent, drop, retry } from '../store/outbox';
import { Mine } from './message';

export function UnsentLine({ item, device, onHoldChange }: {
  item: Unsent;
  device?: string;
  onHoldChange: (held: boolean) => void;
}) {
  const { id, text, error } = item;
  const samePairing = !!device && item.device === device;
  const canRetry = samePairing && !!error;
  const reason = samePairing ? error : tr('这条消息的配对已更换或无法确认。请先检查原对话，再手动发送。');
  // Put the available action before the error, which can be several lines long.
  const note = canRetry
    ? tr('没发出去（点一下重发，按住删除）：{why}', { why: reason })
    : reason ? tr('没发出去（按住删除）：{why}', { why: reason }) : tr('重连后发送（按住删除）');
  const remove = () => drop(id).catch(() => oops(tr('未能删除待发送消息，请重试')));
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={text}
      accessibilityHint={canRetry ? tr('点一下重发，按住删除') : note}
      accessibilityActions={[{ name: 'delete', label: tr('删除') }]}
      onAccessibilityAction={({ nativeEvent }) => {
        if (nativeEvent.actionName === 'delete') void remove();
      }}
      onPress={canRetry ? () => retry(id).catch(() => oops(tr('未能保存重试状态，请重试'))) : undefined}
      onLongPress={() => {
        onHoldChange(true);
        void remove();
      }}
      onPressOut={() => onHoldChange(false)}
    >
      <Mine text={text} note={note} tone={reason ? 'error' : 'pending'} />
    </Pressable>
  );
}
