// Picking the directory a new task runs in: browse the computer's folders level by
// level, search them by name, type a full path, or make a new folder. Folders only; the
// computer gives this to full-control phones alone.
import { router, useFocusEffect, useLocalSearchParams } from 'expo-router';
import { useCallback, useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, ScrollView, StyleSheet, Text, TextInput, View } from 'react-native';
import { oops } from '@/actions';
import { tr } from '@/i18n';
import { type HubState, type Machine, getMachine, NOT_YET, refresh, remote, supports, write } from '@/remote/hub';
import { shallowEqual, useHubSelector } from '@/remote/selectors';
import { setDraft, useDraft } from '@/store/draft';
import { Icon } from '@/ui/icons';
import { Label, Nav, Notice, Wide, mono, noOutline, useBottom } from '@/ui/kit';
import { trail } from '@/ui/parse';
import { SayDialog } from '@/ui/sheets';
import { PathBar } from '@/ui/pathbar';
import { pickDir } from '@/ui/spaces';
import { tilde } from '@/ui/status';
import { type Theme, useTheme } from '@/ui/theme';

type Dir = { name: string; path: string; git?: { branch: string; changes?: number | null; worktree: boolean } | null; sessions?: number; recent?: boolean };
type Listing = { path: string; parent?: string | null; home: string; dirs: Dir[]; recent?: string[]; truncated?: boolean };

/** A worktree is said to be one; otherwise its count, when counting did not time out. */
function changes(g: NonNullable<Dir['git']>): string {
  if (g.worktree) return tr('工作树');
  if (g.changes === undefined || g.changes === null) return '';
  return g.changes ? tr('{n} 个改动', { n: g.changes }) : tr('没有改动');
}

function about(d: Dir): string {
  return d.git ? [d.git.branch || 'git', changes(d.git)].filter(Boolean).join(' · ') : tr('普通文件夹');
}

/** Why a search may have missed some: it ran out of time, or hit the machine's 50. */
function searchLimit(l: Listing): string {
  if (l.truncated) return tr('没搜完，多打几个字再试');
  return l.dirs.length >= 50 ? tr('结果太多，只显示前 50 个') : '';
}

function Mark({ text, query, t }: { text: string; query: string; t: Theme }) {
  const at = query ? text.toLowerCase().lastIndexOf(query.toLowerCase()) : -1;
  if (at < 0) return <>{text}</>;
  return (
    <>
      {text.slice(0, at)}
      <Text style={{ color: t.link }}>{text.slice(at, at + query.length)}</Text>
      {text.slice(at + query.length)}
    </>
  );
}

type DirTarget = {
  device?: string;
  name?: string;
  online: boolean;
  offlineError?: string;
  role?: Machine['role'];
  canDirs: boolean;
  canMkdir: boolean;
  canAddSpace: boolean;
  spaceDirs?: Machine['spaceDirs'];
  spaceList?: Machine['spaceList'];
};

export default function Dirs() {
  const { machine, at, device: openedWith } = useLocalSearchParams<{ machine: string; at?: string; device?: string }>();
  // Subscribe only to directory-picker fields for this machine so card/todo churn does not re-render.
  const selectTarget = useCallback(
    (state: HubState): DirTarget => {
      const m = state.machines.find((x) => x.id === machine);
      return {
        device: m?.link.device,
        name: m?.name,
        online: m?.status === 'online',
        offlineError: m?.status === 'online' ? undefined : m?.error,
        role: m?.role,
        canDirs: supports(m, 'dirs'),
        canMkdir: supports(m, 'mkdir'),
        canAddSpace: supports(m, 'addspace'),
        spaceDirs: m?.spaceDirs,
        spaceList: m?.spaceList,
      };
    },
    [machine],
  );
  const target = useHubSelector(selectTarget, shallowEqual);
  const { device } = target;
  // A path supplied by the new-session form belongs to the pairing that opened the picker.
  const startAt = device && device === openedWith ? at : undefined;
  return <DirectoryPicker key={JSON.stringify([machine, device, startAt])} machine={machine} at={startAt} target={target} />;
}

function DirectoryPicker({ machine, at, target }: { machine: string; at?: string; target: DirTarget }) {
  const t = useTheme();
  const bottom = useBottom();
  const draft = useDraft();
  const { device, online, canDirs: can, canMkdir, canAddSpace, spaceDirs, spaceList, name: machineName, offlineError, role } = target;
  const [location, setLocation] = useState<{ path?: string }>({ path: at || undefined });
  const [list, setList] = useState<Listing | null>(null);
  const hasListed = useRef(false);
  const [query, setQuery] = useState('');
  const [found, setFound] = useState<Dir[] | null>(null);
  const [picked, setPicked] = useState<Dir | null>(null);
  const [error, setError] = useState('');
  const [cut, setCut] = useState('');
  const [making, setMaking] = useState(false);
  const [adding, setAdding] = useState(false);
  // Counting changes in a big tree can take the machine about three seconds.
  const [busy, setBusy] = useState(false);
  const typedPath = /^[~/]/.test(query.trim());
  const visit = useRef<symbol | null>(null);
  // A folder may be created after this picker has been left. Only its own visit
  // can select that folder in the new-session draft and navigate back.
  useFocusEffect(useCallback(() => {
    visit.current = Symbol();
    return () => { visit.current = null; };
  }, []));

  function current(active: typeof visit.current) {
    return !!active && visit.current === active && !!device && getMachine(machine)?.link.device === device;
  }

  function browseTo(path?: string) {
    setPicked(null);
    // Clicking the same directory after a read failure is another attempt.
    setLocation((last) => last.path === path && !error ? last : { path });
    setError('');
  }

  useEffect(() => {
    const r = online && can ? remote(machine) : null;
    if (!r) return;
    let live = true;
    const { path } = location;
    setBusy(true);
    r.request<Listing>('dirs', path ? { path } : {})
      .then((l) => {
        if (!live) return;
        hasListed.current = true;
        setList(l);
        setError('');
      })
      .catch((e) => {
        if (!live) return;
        // The directory it opened at is gone: home, not a screen with nowhere to go.
        if (path && path === at && !hasListed.current) setLocation({});
        else setError((e as Error).message);
      })
      .finally(() => live && setBusy(false));
    return () => {
      live = false;
    };
  }, [online, can, machine, location, at]);

  // Searching by name, a moment after typing stops.
  useEffect(() => {
    const q = query.trim();
    if (!q || typedPath) return setFound(null);
    const r = online && can ? remote(machine) : null;
    if (!r) return;
    let live = true;
    setFound(null);
    const timer = setTimeout(() => {
      r.request<Listing>('dirs', { query: q })
        .then((l) => {
          if (!live) return;
          setFound(l.dirs);
          setCut(searchLimit(l));
        })
        .catch((e) => live && setError((e as Error).message));
    }, 250);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [query, typedPath, online, can, machine]);

  function choose(cwd: string, d?: Dir | null) {
    if (!current(visit.current)) return;
    const space = spaceDirs?.[cwd];
    const known = [d && about(d), space && tr('空间 {name}', { name: space })].filter(Boolean).join(' · ');
    const sameTarget = draft.machine === machine && draft.device === device;
    setDraft({ machine, device, cwd, about: known || undefined,
      space: pickDir(spaceList ?? [], sameTarget ? draft.space : undefined, cwd),
      resume: sameTarget ? draft.resume : undefined,
    });
    router.back();
  }

  async function makeSpace(path: string) {
    const active = visit.current;
    if (!current(active)) return;
    setAdding(true);
    try {
      await write(machine, 'addspace', { path }, { device });
      if (getMachine(machine)?.link.device === device) await refresh(machine);
    } catch (e) {
      if (current(active)) oops((e as Error).message);
    } finally {
      setAdding(false);
    }
  }

  async function mkdir(name: string) {
    const active = visit.current;
    if (!current(active)) return;
    const base = list?.path ?? '';
    const target = name.startsWith('/') || name.startsWith('~') ? name : `${base.replace(/\/$/, '')}/${name}`;
    try {
      const ok = await write<{ path?: string }>(machine, 'mkdir', { path: target }, { device });
      if (current(active)) choose(ok?.path ?? target);
    } catch (e) {
      if (current(active)) oops((e as Error).message);
    }
  }

  const crumbs = list ? trail(list.path, list.home) : [];
  /** `~` for the computer's own home, whatever it is called there. */
  const home = (p: string) => (list?.home && (p === list.home || p.startsWith(`${list.home}/`)) ? `~${p.slice(list.home.length)}` : tilde(p));
  const here = picked?.path ?? list?.path;
  const recent = (list?.recent ?? []).slice(0, 6);
  const spaceHere = here ? spaceDirs?.[here] : undefined;

  return (
    <View style={{ flex: 1, backgroundColor: t.bg }}>
      <Nav
        big
        title={tr('选择目录')}
        sub={
          <View style={{ flexDirection: 'row', alignItems: 'center', gap: 5 }}>
            <View style={[s.dot, { backgroundColor: online ? t.ok : t.dim }]} />
            <Text style={{ fontSize: 13, color: t.dim }}>{machineName ?? tr('电脑')}</Text>
          </View>
        }
      />
      {!online ? (
        <Notice text={offlineError ?? tr('电脑没连上')} />
      ) : !can ? (
        <Notice text={role === 'full' ? tr(NOT_YET) : tr('只有「完全控制」权限的手机能浏览电脑上的目录')} />
      ) : (
        <>
          <ScrollView contentContainerStyle={{ paddingHorizontal: 18, gap: 12, paddingBottom: 16 }} keyboardShouldPersistTaps="handled">
            {!query && list && (
              <PathBar crumbs={crumbs} onGo={browseTo} />
            )}
            <View style={[s.search, { backgroundColor: t.card, borderColor: query ? t.focus : t.line }]}>
              <Icon name="search" size={16} width={2} color={t.dim} />
              <TextInput
                value={query}
                onChangeText={setQuery}
                placeholder={tr('输入路径，或搜文件夹名')}
                placeholderTextColor={t.dim}
                autoCapitalize="none"
                autoCorrect={false}
                style={[{ flex: 1, fontSize: 16, color: t.text, fontFamily: query ? mono : undefined }, noOutline]}
              />
              {!!query && (
                <Pressable onPress={() => setQuery('')} style={[s.clear, { backgroundColor: t.well }]} accessibilityLabel={tr('清空')}>
                  <Icon name="close" size={12} width={2.4} color={t.text} />
                </Pressable>
              )}
            </View>
            {!!error && <Notice tone="danger" text={error} />}
            {!query && !list && !!error && (
              <Wide kind="grey" label={tr('重试')} onPress={() => browseTo(location.path)} />
            )}
            {!query && recent.length > 0 && (
              <>
                <Label>{tr('最近用过')}</Label>
                <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: 8 }}>
                  {recent.map((p) => (
                    <Pressable key={p} onPress={() => browseTo(p)} style={[s.chip, { borderColor: t.line }]}>
                      <Text style={{ color: t.text, fontSize: 14 }}>{p.split('/').filter(Boolean).pop()}</Text>
                    </Pressable>
                  ))}
                </View>
              </>
            )}
            {!query && list && (
              <>
                <View style={{ flexDirection: 'row', alignItems: 'center', gap: 8 }}>
                  <Label>
                    {tr('{name} 里的文件夹 · {n}', { name: crumbs.at(-1)?.label ?? '~', n: list.dirs.length })}
                  </Label>
                  {busy && <ActivityIndicator size="small" />}
                </View>
                <View style={[s.list, { borderColor: t.line, backgroundColor: t.card }]}>
                  {list.dirs.length === 0 && <Notice text={tr('这里没有子文件夹')} />}
                  {list.dirs.map((d, i) => {
                    const on = picked?.path === d.path;
                    return (
                      <View key={d.path} style={[s.li, { borderColor: t.sep }, i === 0 && { borderTopWidth: 0 }, on && { backgroundColor: t.dark ? '#121c2e' : '#eef3ff' }]}>
                        <Pressable style={s.liMain} onPress={() => setPicked(on ? null : d)}>
                          <Icon name="folder" size={20} color={on ? t.link : t.dim} />
                          <View style={{ flex: 1, gap: 2 }}>
                            <Text numberOfLines={1} style={{ fontSize: 16, color: t.text }}>
                              {d.name}
                            </Text>
                            <Text numberOfLines={1} style={{ fontSize: 12, color: t.dim }}>
                              {d.git ? (
                                <>
                                  <Text style={{ fontFamily: mono }}>{d.git.branch || 'git'}</Text>
                                  {changes(d.git) ? ` · ${changes(d.git)}` : ''}
                                </>
                              ) : (
                                tr('普通文件夹')
                              )}
                              {!!d.sessions && <Text style={{ color: t.run }}>{` · ${tr('{n} 个会话', { n: d.sessions })}`}</Text>}
                            </Text>
                          </View>
                          {on && (
                            <View style={[s.tick, { backgroundColor: t.link }]}>
                              <Icon name="check" size={14} width={3} color={t.bg} />
                            </View>
                          )}
                        </Pressable>
                        <Pressable onPress={() => browseTo(d.path)} style={[s.enter, { borderColor: t.sep }]} accessibilityLabel={tr('打开 {name}', { name: d.name })}>
                          <Icon name="right" size={14} width={2} color={t.dim} />
                        </Pressable>
                      </View>
                    );
                  })}
                </View>
              </>
            )}
            {!list && !error && !query && <ActivityIndicator style={{ marginTop: 30 }} />}
            {!!query && !typedPath && (
              <>
                <Label>
                  {tr('家目录下名字里有「{q}」的文件夹', { q: query.trim() })}
                  {found ? ` · ${found.length}` : ''}
                </Label>
                {!found ? (
                  <ActivityIndicator />
                ) : (
                  <View style={[s.list, { borderColor: t.line, backgroundColor: t.card }]}>
                    {found.length === 0 && <Notice text={tr('没找到')} />}
                    {found.map((d, i) => (
                      <Pressable key={d.path} onPress={() => choose(d.path, d)} style={[s.found, { borderColor: t.sep }, i === 0 && { borderTopWidth: 0 }]}>
                        <Text numberOfLines={1} style={{ fontFamily: mono, fontSize: 15, color: t.text }}>
                          <Mark text={tilde(d.path)} query={query.trim()} t={t} />
                        </Text>
                        <Text numberOfLines={1} style={{ fontSize: 12, color: t.dim }}>
                          {[d.git ? 'git' : '', about(d), d.sessions ? tr('{n} 个会话', { n: d.sessions }) : '', d.recent ? tr('最近用过') : ''].filter(Boolean).join(' · ')}
                        </Text>
                      </Pressable>
                    ))}
                  </View>
                )}
                {!!found && !!cut && <Notice text={cut} />}
              </>
            )}
            {!!query && typedPath && (
              <>
                <Label>{tr('直接用这个路径')}</Label>
                <Pressable onPress={() => choose(query.trim())} style={[s.found, s.list, { borderColor: t.line, backgroundColor: t.card }]}>
                  <Text style={{ fontFamily: mono, fontSize: 15, color: t.text }}>{query.trim()}</Text>
                  <Text style={{ fontSize: 13, color: t.dim, lineHeight: 19 }}>
                    {tr('以 ~ 开头的路径按电脑上的家目录展开。路径不存在时用下面的「新建文件夹」。')}
                  </Text>
                </Pressable>
              </>
            )}
            {!!query && (
              <View style={[s.lockNote, { borderColor: t.line }]}>
                <Icon name="lock" size={16} width={2} color={t.dim} />
                <Text style={{ flex: 1, fontSize: 13, color: t.dim, lineHeight: 19 }}>
                  {tr('只列文件夹，不读文件内容；跳过 node_modules、.git 和隐藏文件夹。只有「完全控制」权限的手机能浏览和开新会话。')}
                </Text>
              </View>
            )}
          </ScrollView>
          {!query && <View style={[s.foot, { borderColor: t.sep, paddingBottom: bottom + 4 }]}>
            <Wide
              disabled={!here}
              label={here ? tr('在 {path} 开始', { path: home(here) }) : tr('选一个文件夹')}
              cut="head"
              onPress={() => here && choose(here, picked)}
              textStyle={{ fontFamily: mono, fontSize: 15 }}
            />
            <View style={{ flexDirection: 'row', gap: 8 }}>
              <View style={{ flex: 1 }}>
                <Wide kind="grey" height={40} label={tr('新建文件夹')} disabled={!canMkdir} onPress={() => setMaking(true)} textStyle={{ fontSize: 15 }} />
              </View>
              <View style={{ flex: 1 }}>
                <Wide
                  kind="grey"
                  height={40}
                  label={spaceHere ? tr('空间 {name}', { name: spaceHere }) : adding ? tr('正在设置…') : tr('设为空间')}
                  disabled={!here || !!spaceHere || adding || !canAddSpace}
                  onPress={() => here && makeSpace(here)}
                  textStyle={{ fontSize: 15 }}
                />
              </View>
            </View>
          </View>}
        </>
      )}
      <SayDialog
        visible={making}
        name
        title={tr('在 {path} 里新建文件夹', { path: list ? home(list.path) : '~' })}
        placeholder={typedPath ? query.trim() : tr('文件夹名，或者完整路径')}
        action={tr('新建并在这里开始')}
        onClose={() => setMaking(false)}
        onSend={(name) => {
          setMaking(false);
          mkdir(name);
        }}
      />
    </View>
  );
}

const s = StyleSheet.create({
  dot: { width: 7, height: 7, borderRadius: 4 },
  search: { height: 48, borderRadius: 14, borderWidth: 1, flexDirection: 'row', alignItems: 'center', gap: 10, paddingHorizontal: 14 },
  clear: { width: 28, height: 28, borderRadius: 14, alignItems: 'center', justifyContent: 'center' },
  chip: { height: 36, borderRadius: 18, borderWidth: 1, paddingHorizontal: 14, justifyContent: 'center' },
  list: { borderWidth: 1, borderRadius: 16, overflow: 'hidden' },
  li: { flexDirection: 'row', alignItems: 'stretch', borderTopWidth: 1 },
  liMain: { flex: 1, flexDirection: 'row', alignItems: 'center', gap: 12, paddingVertical: 12, paddingLeft: 14, paddingRight: 10, minHeight: 64 },
  tick: { width: 22, height: 22, borderRadius: 11, alignItems: 'center', justifyContent: 'center' },
  enter: { width: 48, alignItems: 'center', justifyContent: 'center', borderLeftWidth: 1 },
  found: { gap: 4, paddingVertical: 12, paddingHorizontal: 14, borderTopWidth: 1 },
  lockNote: { flexDirection: 'row', gap: 10, borderWidth: 1, borderStyle: 'dashed', borderRadius: 16, padding: 14 },
  foot: { borderTopWidth: 1, paddingHorizontal: 18, paddingTop: 12, gap: 8 },
});
