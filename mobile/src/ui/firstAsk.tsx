// What an Agent asks before its first conversation, above the composer: to trust the folder, or
// whether to update itself first.
import { View } from 'react-native';
import { type Card, type Machine, supports } from '@/remote/hub';
import { useTheme } from './theme';
import { TrustAsk } from './trust';
import { UpdateAsk } from './update';

export function FirstAsk({ m, card }: { m: Machine; card: Card }) {
  const t = useTheme();
  if (m.status !== 'online' || (!card.trust && !card.update)) return null;
  const about = { machine: m.id, device: m.link.device, card };
  return (
    <View style={{ marginHorizontal: 12, marginBottom: 10, padding: 14, borderRadius: 20, borderWidth: 1.5, borderColor: t.wait, backgroundColor: t.card }}>
      {card.trust ? <TrustAsk {...about} can={supports(m, 'trust')} /> : <UpdateAsk {...about} can={supports(m, 'update')} />}
    </View>
  );
}
