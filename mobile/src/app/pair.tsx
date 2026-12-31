// Pairing: scan the QR code the computer shows, or paste its link. Scanning it with the
// phone's own camera opens this screen too, since the app owns the `mooring://` scheme.
import { CameraView, useCameraPermissions } from 'expo-camera';
import { router, useFocusEffect, useLocalSearchParams, useNavigation } from 'expo-router';
import { type ComponentRef, useCallback, useEffect, useRef, useState } from 'react';
import { Platform, Pressable, ScrollView, StyleSheet, Text, TextInput, View } from 'react-native';
import { tr } from '@/i18n';
import { usePush } from '@/push/provider';
import { pair } from '@/remote/hub';
import { escape, type Link, parseLink } from '@/remote/link';
import { whatFailed } from '@/remote/close';
import { Nav, TITLE_WEIGHT, Wide, useBottom } from '@/ui/kit';
import { useTheme } from '@/ui/theme';

export default function Pair() {
  const { detach } = usePush();
  const t = useTheme();
  const bottom = useBottom();
  const [pasting, setPasting] = useState(Platform.OS === 'web');
  const navigation = useNavigation();
  const params = useLocalSearchParams<Record<string, string>>();
  const [permission, requestPermission] = useCameraPermissions();
  const [text, setText] = useState('');
  // What went wrong in the person's words, and the exact reason for support, shown on request.
  const [error, setError] = useState('');
  const [detail, setDetail] = useState('');
  const [showDetail, setShowDetail] = useState(false);
  const content = useRef<ComponentRef<typeof ScrollView>>(null);
  const fail = (e: unknown, lead?: (why: string) => string) => {
    const f = whatFailed(e);
    setError(lead ? lead(f.text) : f.text);
    setDetail(f.detail);
    setShowDetail(false);
  };
  const [busy, setBusy] = useState(false);
  const done = useRef(false);
  const visit = useRef<symbol | null>(null);
  useFocusEffect(useCallback(() => {
    visit.current = Symbol();
    return () => { visit.current = null; };
  }, []));
  // A scanned or opened link waits here until the person says yes (plan stage 4): a
  // link someone else sent never pairs this phone on its own.
  const [candidate, setCandidate] = useState<Link | null>(null);

  function use(linkText: string) {
    if (done.current || busy || candidate) return;
    try {
      setCandidate(parseLink(linkText));
      setError('');
      setDetail('');
    } catch (e) {
      fail(e);
    }
  }

  async function confirm(link: Link) {
    const started = visit.current;
    if (done.current || busy || !started) return;
    done.current = true;
    setBusy(true);
    try {
      const paired = await pair(link, m => detach(m, true));
      if (paired && visit.current === started) router.dismissTo('/');
      else {
        done.current = false;
        setCandidate(null);
      }
    } catch (e) {
      done.current = false;
      setCandidate(null);
      if (visit.current === started) fail(e, (reason) => tr('没配上：{reason}', { reason }));
    } finally {
      setBusy(false);
    }
  }

  // Opened from mooring://pair?…: the link arrives as this route's params.
  useEffect(() => {
    if (params.code && params.key) {
      const query = Object.entries(params)
        .map(([k, v]) => `${k}=${escape(String(v))}`)
        .join('&');
      use(`mooring://pair?${query}`);
      // Consume this tap without replacing the page or losing pasted text.
      // Another tap on the same link must ask for confirmation again.
      navigation.replaceParams(undefined);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [params.code, params.key]);

  const title = <Text style={[s.title, { color: t.text }]}>{tr('配对电脑')}</Text>;
  if (candidate) {
    const relay = candidate.relay.replace(/^\w+:\/\//, '');
    return (
      <View style={[s.page, { backgroundColor: t.bg }]}>
        <Nav title={title} />
        <ScrollView key="confirmation" style={s.grow} contentContainerStyle={s.body}>
          <Text style={{ color: t.text, fontSize: 19, fontWeight: TITLE_WEIGHT }}>{tr('和「{name}」配对？', { name: candidate.name || tr('这台电脑') })}</Text>
          <Text style={[s.hint, { color: t.dim }]}>
            {tr('经过中继 {relay}。只在你刚在自己电脑的 Fibo 里点了「配对新手机」时才确认；别人发来的链接不要配。', { relay })}
          </Text>
        </ScrollView>
        <View style={[s.foot, { paddingBottom: bottom + 4 }]}>
          <Wide wrap label={busy ? tr('正在连接…') : tr('配对')} disabled={busy} onPress={() => confirm(candidate)} />
          <Wide wrap label={tr('取消')} kind="grey" disabled={busy} onPress={() => setCandidate(null)} />
        </View>
      </View>
    );
  }

  // The bold 「这里」 sits inside the sentence, wherever the language puts it.
  const stepThree = tr('3. 用{here}对准它。微信和系统相机打不开这种码').split('{here}');
  return (
    <View style={[s.page, { backgroundColor: t.bg }]}>
      <Nav title={title} />
      <ScrollView
        ref={content}
        style={s.grow}
        contentContainerStyle={s.body}
        keyboardShouldPersistTaps="handled"
        onContentSizeChange={() => {
          if (error) content.current?.scrollToEnd({ animated: false });
        }}
      >
        <View style={[s.camera, { borderColor: t.line, backgroundColor: t.card }]}>
          {permission?.granted ? (
            <CameraView
              style={StyleSheet.absoluteFill}
              facing="back"
              barcodeScannerSettings={{ barcodeTypes: ['qr'] }}
              onBarcodeScanned={busy ? undefined : (r) => use(r.data)}
            />
          ) : (
            Platform.OS !== 'web' && (
              <View style={s.center}>
                <Wide label={tr('允许使用相机来扫码')} kind="grey" height={44} onPress={requestPermission} />
              </View>
            )
          )}
          <View pointerEvents="none" style={s.frame}>
            {(['tl', 'tr', 'bl', 'br'] as const).map((c) => (
              <View
                key={c}
                style={[
                  s.corner,
                  { borderColor: permission?.granted ? '#fff' : t.text },
                  c[0] === 't' ? { top: 0, borderTopWidth: 3 } : { bottom: 0, borderBottomWidth: 3 },
                  c[1] === 'l' ? { left: 0, borderLeftWidth: 3 } : { right: 0, borderRightWidth: 3 },
                  { [`border${c[0] === 't' ? 'Top' : 'Bottom'}${c[1] === 'l' ? 'Left' : 'Right'}Radius`]: 12 },
                ]}
              />
            ))}
          </View>
        </View>
        <View style={{ gap: 10 }}>
          <Text style={[s.step, { color: t.dim }]}>{tr('1. 在电脑的 Fibo 里点标题栏的手机图标')}</Text>
          <Text style={[s.step, { color: t.dim }]}>{tr('2. 选「配对新手机」，屏幕上会出现二维码')}</Text>
          <Text style={[s.step, { color: t.dim }]}>
            {stepThree[0]}
            <Text style={{ color: t.text, fontWeight: '700' }}>{tr('这里')}</Text>
            {stepThree[1]}
          </Text>
        </View>
        <Text style={{ textAlign: 'center', fontSize: 12, color: t.dim, lineHeight: 18 }}>
          {tr('手机经中继连到电脑，不用在同一个 Wi‑Fi；内容端到端加密')}
        </Text>
        {pasting && (
          <TextInput
            value={text}
            onChangeText={(v) => {
              setText(v);
              setError('');
              setDetail('');
            }}
            placeholder="mooring://pair?…"
            placeholderTextColor={t.dim}
            autoCapitalize="none"
            autoCorrect={false}
            style={[s.input, { color: t.text, borderColor: t.line, backgroundColor: t.card }]}
          />
        )}
        {!!error && <Text style={{ color: t.err, lineHeight: 20 }}>{error}</Text>}
        {!!error && !!detail && (
          <Pressable accessibilityRole="button" onPress={() => setShowDetail(!showDetail)} hitSlop={8}>
            <Text selectable style={{ color: t.dim, fontSize: 12 }}>
              {showDetail ? tr('详情：{detail}', { detail }) : tr('详情')}
            </Text>
          </Pressable>
        )}
      </ScrollView>
      <View style={[s.foot, { paddingBottom: bottom + 4 }]}>
        <Wide
          wrap
          kind="grey"
          label={pasting ? tr('下一步') : tr('粘贴配对链接')}
          disabled={pasting && (!text || busy)}
          onPress={() => (pasting ? use(text) : setPasting(true))}
        />
      </View>
    </View>
  );
}

const s = StyleSheet.create({
  page: { flex: 1 },
  grow: { flex: 1 },
  title: { fontSize: 18, fontWeight: TITLE_WEIGHT },
  body: { paddingHorizontal: 18, paddingTop: 8, paddingBottom: 8, gap: 20 },
  hint: { fontSize: 14, lineHeight: 21 },
  camera: { aspectRatio: 1.05, borderRadius: 22, overflow: 'hidden', borderWidth: 1 },
  center: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0, alignItems: 'center', justifyContent: 'flex-end', padding: 20 },
  frame: { position: 'absolute', left: '22%', right: '22%', top: '19%', bottom: '25%' },
  corner: { position: 'absolute', width: 34, height: 34 },
  step: { fontSize: 15, lineHeight: 22 },
  input: { borderWidth: 1, borderRadius: 12, padding: 12, fontSize: 14 },
  foot: { paddingHorizontal: 18, gap: 10 },
});
