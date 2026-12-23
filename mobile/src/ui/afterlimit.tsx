// What a conversation its usage limit stopped offers above the composer: going on by itself once
// the limit renews, and handing it to another Agent now. The card says which there are.
import { router } from 'expo-router';
import { View } from 'react-native';
import { type Card, type Machine, supports } from '../remote/hub';
import { ContinueRow } from './continuerow';
import { Btn } from './kit';
import { tr } from '../i18n';

export function AfterLimit({ m, card }: { m: Machine | undefined; card: Card | undefined }) {
  if (m?.status !== 'online' || !card) return null;
  const { session, turn } = card;
  const to = session && turn && supports(m, 'passon') && supports(m, 'passonstart') ? (card.pass_on ?? []) : [];
  return (
    <>
      <ContinueRow machine={m.id} device={m.link.device} card={card} can={supports(m, 'continueafter')} />
      {to.length > 0 && (
        <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: 8, paddingHorizontal: 18, paddingBottom: 10 }}>
          {to.map((id) => (
            <Btn
              key={id}
              label={tr('交给 {agent} 接着做', { agent: m.agentNames?.[id] ?? id })}
              onPress={() => router.push({ pathname: '/passon', params: { machine: m.id, session: String(session), turn: String(turn), to: id } })}
              style={{ minHeight: 44, justifyContent: 'center' }}
            />
          ))}
        </View>
      )}
    </>
  );
}
