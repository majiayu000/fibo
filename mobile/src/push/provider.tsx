// Mounted once, after the settings and saved pairings are loaded. Only a winning,
// authenticated hub connection can subscribe. No push setup during a relay race.
import { router } from 'expo-router';
import { createContext, type ReactNode, useCallback, useContext, useEffect, useRef, useState } from 'react';
import { AppState } from 'react-native';
import { confirm, oops } from '../actions';
import { tr, useLang } from '../i18n';
import { type Machine, getMachine, refresh, remote, useHub } from '../remote/hub';
import { settings, useSettings } from '../store/settings';
import { type NativePush, attachNative, nativePush } from './native';
import { type Policy, registrationPolicy } from './policy';
import { type Status, beforeDetach, canDisable, choice, pairing, registrationAllowed, supported, sync } from './registration';
import { type ShownReview, type Tap, closeReview, matches, openNotice } from './response';
import { ReviewSheet } from './review';

type State = {
  status: (m: Machine) => Status;
  change: (m: Machine, enabled: boolean) => void;
  available: (m: Machine) => boolean;
  detach: (m: Machine, replacing?: boolean) => Promise<boolean>;
};
const Context = createContext<State>({ status: () => 'build', change: () => {}, available: () => false, detach: async () => false });
export const usePush = () => useContext(Context);
const seconds = () => Math.floor(Date.now() / 1000);
const active = () => AppState.currentState === 'active';
const stale = () => oops(tr('这条提醒已失效或电脑没有连上，请在首页查看。'));

type Mark = (key: string, status: Status) => void;
function Enrollment({ m, driver, revision, mark, policy }: {
  m: Machine; driver: NativePush | null; revision: number; mark: Mark; policy: Policy;
}) {
  const config = policy.effective(useSettings());
  const language = useLang();
  const key = pairing(m);
  const enabled = config.push?.[key];
  const id = m.id;
  const peer = remote(id);
  const ready = enabled === false ? canDisable(m, peer) : supported(m, peer);
  const notify = config.notify;
  useEffect(() => {
    if (!ready || typeof enabled !== 'boolean' || (enabled && !driver)) return;
    let live = true;
    const current = () => {
      const machine = getMachine(id);
      const prefs = policy.effective();
      return live && !!machine && pairing(machine) === key && (enabled ? supported(machine, peer) : canDisable(machine, peer)) && remote(id) === peer
        && prefs.push?.[key] === enabled && prefs.notify === notify;
    };
    const machine = getMachine(id);
    if (!machine || !current()) return;
    mark(key, enabled ? 'syncing' : 'revoking');
    const obtain = () => driver?.obtain() ?? Promise.resolve('build' as const);
    void sync(machine, peer, policy.effective(), language, -new Date().getTimezoneOffset(), obtain, current)
      .then(async status => {
        if (!current()) return;
        mark(key, status);
        if (status === 'off') {
          // Remove the pending unsubscribe only after the device's host acknowledged it.
          await settings.set(v => policy.effective(v).push?.[key] === false ? choice(v, key, undefined) : v);
        }
      }).catch(() => { if (current()) mark(key, enabled ? 'failed' : 'revoking'); });
    return () => { live = false; };
  }, [enabled, id, key, ready, peer, driver, revision, language, notify, mark, policy]);
  return null;
}

export function PushProvider({ children }: { children: ReactNode }) {
  const { machines } = useHub();
  const [native, setNative] = useState<ReturnType<typeof attachNative> | null>(null);
  const driver = native?.driver ?? null;
  const [statuses, setStatuses] = useState<Record<string, Status>>({});
  const [revision, setRevision] = useState(0);
  const [policy] = useState(() => registrationPolicy(settings, kind => oops(kind === 'storage'
    ? tr('设置没有保存，请重试') : tr('无法确认系统推送登记已关闭，请检查通知权限。')),
  () => setRevision(n => n + 1)));
  const prefs = policy.effective(useSettings());
  const [pending, setPending] = useState<Tap | null>(null);
  const [review, show] = useState<ShownReview | null>(null);
  const visit = useRef(0);
  const invalidate = useCallback(() => { visit.current++; }, []);
  const asking = useRef(false);
  const owners = useRef(machines);
  owners.current = machines;
  const mark = useCallback<Mark>((key, status) => {
    setStatuses(previous => previous[key] === status ? previous : { ...previous, [key]: status });
  }, []);

  useEffect(() => {
    const sdk = nativePush(() => owners.current.some(m => policy.effective().push?.[pairing(m)] === true), policy);
    if (!sdk) {
      if (settings.get().pushCleanupPending) oops(tr('无法确认系统推送登记已关闭，请检查通知权限。'));
      return;
    }
    const renew = () => setRevision(n => n + 1);
    const runtime = attachNative(
      sdk,
      tap => owners.current.some(m => policy.effective().push?.[pairing(m)] === true && matches(tap, m)),
      tap => {
        invalidate();
        show(null);
        setPending(tap);
      },
      renew,
      () => {
        invalidate();
        show(null);
      },
    );
    setNative(runtime);
    return () => {
      invalidate();
      runtime.stop();
    };
  }, [invalidate, policy]);

  // Reconcile persisted Expo registration even when there is no online push relay.
  const wanted = machines.some(m => prefs.push?.[pairing(m)] === true);
  useEffect(() => {
    void native?.cleanup.reconcile();
  }, [native, wanted]);

  // Do not keep consent for a deleted or replaced pairing, even if its link is scanned again.
  useEffect(() => {
    const known = new Set(machines.map(pairing));
    const gone = Object.keys(prefs.push ?? {}).filter(key => !known.has(key));
    if (gone.length) {
      void settings.set(v => {
        const push = { ...v.push };
        for (const key of gone) delete push[key];
        return { ...v, push };
      }).catch(() => oops(tr('设置没有保存，请重试')));
    }
  }, [machines, prefs.push]);

  // Cold starts may see a response before any machine is online. Give the matching
  // pairing time to reconnect, without resolving the notice through any other computer.
  useEffect(() => {
    if (!pending) return;
    const timer = setTimeout(() => {
      setPending(null);
      if (active()) stale();
    }, 20_000);
    return () => clearTimeout(timer);
  }, [pending]);
  useEffect(() => {
    if (!driver || !pending || !active()) return;
    const owner = machines.find(m => matches(pending, m) && prefs.push?.[pairing(m)] === true);
    if (!owner) {
      setPending(null);
      return;
    }
    const peer = remote(owner.id);
    if (!supported(owner, peer)) return;
    setPending(null);
    const at = visit.current;
    const read = () => {
      const machine = getMachine(owner.id);
      if (!machine || !active() || visit.current !== at || remote(owner.id) !== peer) return null;
      return { machine, peer, settings: policy.effective() };
    };
    const open = async () => {
      if (await driver.permission(false) !== 'ok') return null;
      await refresh(owner.id);
      return openNotice(pending, read, seconds);
    };
    void open().catch(() => null).then(value => {
      if (visit.current !== at || !active()) return;
      if (!value || !read()) stale();
      else if ('chat' in value) router.push({ pathname: '/chat', params: value.chat });
      else if (value.review.current()) show({ value: value.review, at });
    });
  }, [pending, revision, driver, machines, prefs.push, policy]);

  const available = (m: Machine) => !!driver && !policy.blocked(pairing(m)) && supported(m, remote(m.id));
  const status = (m: Machine): Status => {
    const key = pairing(m);
    if (prefs.push?.[key] === false) return 'revoking';
    if (!driver) return 'build';
    if (m.status !== 'online') return 'offline';
    if (!available(m)) return 'unsupported';
    if (prefs.push?.[key] !== true && statuses[key] === 'registered') return 'off';
    return statuses[key] ?? (prefs.push?.[key] === true ? 'syncing' : 'off');
  };
  const change = async (m: Machine, enabled: boolean) => {
    if (asking.current || (enabled && !available(m))) return;
    const key = pairing(m);
    const allowed = registrationAllowed(key);
    if (!allowed()) return;
    asking.current = true;
    try {
      if (enabled && driver) {
        mark(key, 'syncing');
        const access = await driver.permission(true);
        if (access !== 'ok') return mark(key, access);
      }
      const current = getMachine(m.id);
      if (!allowed() || !current || pairing(current) !== key || (enabled && !available(current))) return mark(key, 'failed');
      await settings.set(v => allowed() ? choice(v, key, enabled) : v);
      if (enabled) setRevision(n => n + 1);
      else await native?.cleanup.clearUnused();
    } catch {
      mark(key, 'failed');
      oops(tr('设置没有保存，请重试'));
    } finally {
      asking.current = false;
    }
  };
  const detach = async (m: Machine, replacing = false) => {
    const key = pairing(m);
    const existed = settings.get().push?.[key] !== undefined;
    if (!existed && m.status === 'online' && !canDisable(m, remote(m.id))) return true;
    return beforeDetach(m, {
      current: () => getMachine(m.id),
      connection: () => remote(m.id),
      save: async enabled => {
        // Queue after any in-progress grant and inspect the committed value, since
        // reading before saving can miss the first opt-in finishing at the same time.
        await settings.set(v => v.push?.[key] === undefined ? v : choice(v, key, enabled));
        if (enabled === false) await native?.cleanup.clearUnused();
      },
      confirmLocal: () => confirm(
        tr('还没有确认「{name}」已停发提醒', { name: m.name || tr('电脑') }),
        tr('这台电脑还可能发来提醒。请在电脑上撤销这次配对以停止推送。'),
        replacing ? tr('仍然更换配对') : tr('仅从手机移除'),
        true,
      ),
    });
  };
  return (
    <Context.Provider value={{ status, change, available, detach }}>
      {children}
      {machines.map(m => (
        <Enrollment key={pairing(m)} m={m} driver={driver} revision={revision} mark={mark} policy={policy} />
      ))}
      {review && <ReviewSheet key={review.at} review={review.value} close={() => closeReview(review, visit, show)} />}
    </Context.Provider>
  );
}
