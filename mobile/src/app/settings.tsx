// Push is opt-in per pairing. The appearance and dangerous-command check stay on this phone.
import Constants from 'expo-constants';
import { useLocalSearchParams } from 'expo-router';
import { type ComponentRef, type ReactNode, useRef } from 'react';
import { Pressable, ScrollView, StyleSheet, Text, View } from 'react-native';
import { oops } from '@/actions';
import { notUi, tk, tr } from '@/i18n';
import { usePush } from '@/push/provider';
import { pairing } from '@/push/registration';
import { statusWords } from '@/push/words';
import { type HubState, type Machine, supports } from '@/remote/hub';
import { useHubSelector } from '@/remote/selectors';
import { type Settings, settings, useSettings } from '@/store/settings';
import { statsWords } from '@/store/suggestionCounts';
import { useSuggestionStats } from '@/store/suggestions';
import { Icon } from '@/ui/icons';
import { Label, Nav, Switch, TITLE_WEIGHT, useBottom } from '@/ui/kit';
import { type Theme, useTheme } from '@/ui/theme';

function Item({ t, title, sub, children, last, onPress }: { t: Theme; title: string; sub?: string; children?: ReactNode; last?: boolean; onPress?: () => void }) {
  const body = (
    <>
      <View style={{ flex: 1, gap: 3 }}>
        <Text style={{ fontSize: 16, color: t.text, fontWeight: TITLE_WEIGHT }}>{title}</Text>
        {!!sub && <Text style={{ fontSize: 13, color: t.dim }}>{sub}</Text>}
      </View>
      {children}
    </>
  );
  const style = [s.item, { borderColor: t.sep }, last && { borderBottomWidth: 0 }];
  return onPress ? (
    <Pressable onPress={onPress} style={style}>
      {body}
    </Pressable>
  ) : (
    <View style={style}>{body}</View>
  );
}

const APPEARANCE: Record<Settings['appearance'], string> = { system: tk('跟随系统'), light: tk('浅色'), dark: tk('深色') };
const NEXT: Record<Settings['appearance'], Settings['appearance']> = { system: 'light', light: 'dark', dark: 'system' };
// A language goes by its own name in every language; only 跟随系统 is translated.
const LANGUAGE: Record<Settings['language'], string> = { auto: tk('跟随系统'), zh: notUi('中文'), en: 'English' };
const NEXT_LANGUAGE: Record<Settings['language'], Settings['language']> = { auto: 'zh', zh: 'en', en: 'auto' };

const selectMachines = (state: HubState) => state.machines;

/** Only push-related machine identity, online state, and push capabilities affect Settings. */
function sameSettingsMachines(a: Machine[], b: Machine[]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const x = a[i];
    const y = b[i];
    if (x === y) continue;
    if (
      x.id !== y.id ||
      x.name !== y.name ||
      x.status !== y.status ||
      x.link !== y.link ||
      supports(x, 'push') !== supports(y, 'push') ||
      supports(x, 'pushdisable') !== supports(y, 'pushdisable')
    ) {
      return false;
    }
  }
  return true;
}

export default function SettingsScreen() {
  const t = useTheme();
  const bottom = useBottom();
  // 「外观」 on 我的 opens here at its own section, not at the top, where nothing says 外观.
  const { at } = useLocalSearchParams<{ at?: string }>();
  const list = useRef<ComponentRef<typeof ScrollView>>(null);
  const arrived = useRef(false);
  const v = useSettings();
  const machines = useHubSelector(selectMachines, sameSettingsMachines);
  const push = usePush();
  const registered = machines.some(m => push.status(m) === 'registered');
  const stats = useSuggestionStats();
  // A setting changes once it is saved; a failed save says so rather than showing what was not kept.
  const save = (patch: Partial<Settings> | ((value: Settings) => Settings)) => settings.set(patch).catch(() => oops(tr('设置没有保存，请重试')));
  const notify = (k: keyof Settings['notify']) => (on: boolean) => save((value) => ({ ...value, notify: { ...value.notify, [k]: on } }));

  return (
    <View style={{ flex: 1, backgroundColor: t.bg }}>
      <Nav big title={tr('通知与设置')} />
      <ScrollView ref={list} contentContainerStyle={{ paddingHorizontal: 18, paddingTop: 8, gap: 12, paddingBottom: bottom + 16 }}>
        <Label>{tr('接收哪些电脑的提醒')}</Label>
        {v.pushCleanupPending && <Text accessibilityRole="alert" style={{ color: t.err, lineHeight: 19 }}>
          {tr('系统自动推送登记未能关闭。请检查通知权限，回到 App 时会重试。')}
        </Text>}
        {machines.length === 0 ? (
          <Text style={{ color: t.dim }}>{tr('还没有配对电脑')}</Text>
        ) : (
          <View style={[s.sheet, { backgroundColor: t.card, borderColor: t.line }]}>
            {machines.map((m, i) => {
              const status = push.status(m);
              const wanted = v.push?.[pairing(m)] === true && status !== 'revoking';
              const name = m.name || tr('电脑');
              return (
                <Item key={m.id} t={t} title={name} sub={statusWords(status)} last={i === machines.length - 1}>
                  <Switch label={tr('来自「{name}」的提醒', { name })} on={wanted}
                    onChange={on => push.change(m, on)} disabled={!wanted && (!push.available(m) || status === 'syncing')} />
                </Item>
              );
            })}
          </View>
        )}
        <Text style={{ fontSize: 12, color: t.dim, lineHeight: 18 }}>
          {tr('开启后，所选电脑会收到提醒偏好和推送令牌。中继和 Expo 会收到令牌与通用提醒，不含命令、路径或对话。登记成功后仍可能因系统设置或网络而收不到。')}
        </Text>
        <Label>{tr('什么时候提醒我')}</Label>
        <View style={[s.sheet, { backgroundColor: t.card, borderColor: t.line }]}>
          <Item t={t} title={tr('等你批准')} sub={tr('仅已认证的 OpenCode 单文件读取支持「允许一次」，打开后确认')}>
            <Switch label={tr('等你批准')} on={v.notify.approval} onChange={notify('approval')} disabled={!registered} />
          </Item>
          <Item t={t} title={tr('等你回答')} sub={tr('Agent 问你问题停下来时')}>
            <Switch label={tr('等你回答')} on={v.notify.waiting} onChange={notify('waiting')} disabled={!registered} />
          </Item>
          <Item t={t} title={tr('出错了')} sub={tr('Agent 报告错误时')}>
            <Switch label={tr('出错了')} on={v.notify.error} onChange={notify('error')} disabled={!registered} />
          </Item>
          <Item t={t} title={tr('等你验收')} sub={tr('一轮跑完，等你看结果')} last>
            <Switch label={tr('等你验收')} on={v.notify.done} onChange={notify('done')} disabled={!registered} />
          </Item>
        </View>
        <View style={[s.sheet, { backgroundColor: t.card, borderColor: t.line }]}>
          <Item t={t} title={tr('免打扰')} sub={tr('23:00 – 08:00，审批除外')} last>
            <Switch label={tr('免打扰')} on={v.notify.quiet} onChange={notify('quiet')} disabled={!registered} />
          </Item>
        </View>
        <Text style={{ fontSize: 12, color: t.dim, lineHeight: 18 }}>
          {tr('用「稍后提醒」放下的对话，到点会响一次，一轮跑完的提醒关着也响。上面除「等你批准」外要至少开着一项，免打扰时段里不响；电脑上的 Fibo 较旧时也不响。')}
        </Text>
        <Label style={{ marginTop: 8 }}>{tr('外观与安全')}</Label>
        <View
          onLayout={(e) => {
            if (at !== 'look' || arrived.current) return;
            arrived.current = true;
            list.current?.scrollTo({ y: Math.max(0, e.nativeEvent.layout.y - 40), animated: false });
          }}
          style={[s.sheet, { backgroundColor: t.card, borderColor: t.line }]}>
          <Item t={t} title={tr('外观')} onPress={() => save({ appearance: NEXT[v.appearance] })}>
            <Text style={{ fontSize: 15, color: t.dim }}>{tr(APPEARANCE[v.appearance])}</Text>
            <Icon name="right" size={14} width={2} color={t.dim} />
          </Item>
          <Item t={t} title={tr('语言')} onPress={() => save({ language: NEXT_LANGUAGE[v.language] })}>
            <Text style={{ fontSize: 15, color: t.dim }}>{v.language === 'auto' ? tr(LANGUAGE.auto) : LANGUAGE[v.language]}</Text>
            <Icon name="right" size={14} width={2} color={t.dim} />
          </Item>
          <Item t={t} title={tr('允许前再确认一次')} sub={tr('只对 push、rm、部署这类命令')} last>
            <Switch label={tr('允许前再确认一次')} on={v.confirmDanger} onChange={(on) => save({ confirmDanger: on })} />
          </Item>
        </View>
        <Label style={{ marginTop: 8 }}>{tr('输入建议')}</Label>
        <Text style={{ fontSize: 12, color: t.dim, lineHeight: 18 }}>{statsWords(stats)}</Text>
        <Text style={{ textAlign: 'center', fontSize: 13, color: t.dim, marginTop: 24 }}>
          Fibo {Constants.expoConfig?.version ?? ''}
        </Text>
      </ScrollView>
    </View>
  );
}

const s = StyleSheet.create({
  sheet: { borderWidth: 1, borderRadius: 16, overflow: 'hidden' },
  item: { flexDirection: 'row', alignItems: 'center', gap: 12, paddingHorizontal: 14, paddingVertical: 12, minHeight: 64, borderBottomWidth: 1 },
});
