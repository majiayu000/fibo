use crate::remote::{Activity, Observer};
use fibo_core::protocol::{
    rpc, RelayLive, RemoteAct, RemoteLive, RemotePhone, RemoteState, Request, REMOTE_WORKER_ENV,
};
use fibo_host::devices;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// How long two sessions of one phone must both keep talking before they count as two
/// places. The app keeps one connection and asks `ping` on it every 15 s; the ones a dial or
/// a relay move opens beside it close within seconds, and one the network cut says nothing
/// more: the relay drops it after 75 s of silence, so this is longer.
const TWO_PLACES: Duration = Duration::from_secs(90);

/// Each relay's state and why it is not connected, and the phones on by relay and session.
#[derive(Default)]
struct Now {
    /// In the order [`Live::scoped`] first named them: the setting's order.
    relays: Vec<(String, RemoteState, String)>,
    phones: BTreeMap<(String, String), RemotePhone>,
    /// Phones' sessions only: when each opened and last sent something. A computer holds
    /// several sessions on purpose, so it has none here.
    talk: BTreeMap<(String, String), (Instant, Instant)>,
}

impl Now {
    /// Whether two sessions of `device` both sent something [`TWO_PLACES`] after both were
    /// open. Open alone proves nothing: a phone that changed networks leaves a dead one.
    fn twice(&self, device: &str) -> bool {
        let talk: Vec<_> = (self.phones.iter())
            .filter(|(_, p)| p.device == device)
            .filter_map(|(key, _)| self.talk.get(key))
            .collect();
        talk.iter().enumerate().any(|(i, a)| {
            talk[..i]
                .iter()
                .any(|b| a.1.min(b.1).saturating_duration_since(a.0.max(b.0)) >= TWO_PLACES)
        })
    }
}

/// Who is on now. With `--report` every change goes to the host, a burst at a time,
/// and the host shows it in the app. Each relay's connection writes through its own
/// [`Live::scoped`] copy: session ids are the relay's, so two relays may hand out the same.
#[derive(Clone)]
pub(super) struct Live {
    pub(super) push: super::push::Hub,
    inner: Arc<Mutex<Now>>,
    report: Option<(PathBuf, Option<String>, std_mpsc::Sender<()>)>,
    scope: String,
}

impl Live {
    pub(super) fn new(socket: Option<PathBuf>) -> Self {
        let inner = Arc::new(Mutex::new(Now::default()));
        let report = socket.map(|socket| {
            let (wake, woken) = std_mpsc::channel::<()>();
            let worker = std::env::var(REMOTE_WORKER_ENV).ok();
            let (inner, at, token) = (inner.clone(), socket.clone(), worker.clone());
            thread::spawn(move || {
                while woken.recv().is_ok() {
                    // Changes in the next moment go out together.
                    thread::sleep(Duration::from_millis(100));
                    while woken.try_recv().is_ok() {}
                    publish(&at, token.clone(), snapshot(&inner));
                }
            });
            (socket, worker, wake)
        });
        Self {
            push: Default::default(),
            inner,
            report,
            scope: String::new(),
        }
    }
    /// The same, for the connection to `relay`; it shows as connecting until it says.
    pub(super) fn scoped(&self, relay: &str) -> Self {
        if let Ok(mut i) = self.inner.lock() {
            if i.relays.iter().all(|(r, ..)| r != relay) {
                i.relays
                    .push((relay.to_owned(), RemoteState::Connecting, String::new()));
            }
        }
        Self {
            scope: relay.to_owned(),
            ..self.clone()
        }
    }
    pub(super) fn relay(&self) -> &str {
        &self.scope
    }

    #[cfg(test)]
    pub(super) fn connected(&self) -> bool {
        snapshot(&self.inner).state == RemoteState::Connected
    }

    #[cfg(test)]
    pub(super) fn online_count(&self) -> usize {
        snapshot(&self.inner).online.len()
    }
    #[cfg(test)]
    pub(super) fn heard_from(&self) -> Vec<String> {
        let now = self.inner.lock().unwrap();
        now.talk
            .keys()
            .map(|(_, session)| session.clone())
            .collect()
    }
    fn change(&self, f: impl FnOnce(&mut Now)) {
        if let Ok(mut i) = self.inner.lock() {
            f(&mut i);
        }
        if let Some((_, _, wake)) = &self.report {
            let _ = wake.send(());
        }
    }
    pub(super) fn state(&self, state: RemoteState, detail: String) {
        let scope = self.scope.clone();
        self.change(|i| {
            if state != RemoteState::Connected {
                i.phones.retain(|(relay, _), _| *relay != scope);
                i.talk.retain(|(relay, _), _| *relay != scope);
            }
            match i.relays.iter_mut().find(|(r, ..)| *r == scope) {
                Some(r) => (r.1, r.2) = (state, detail),
                None => i.relays.push((scope, state, detail)),
            }
        });
    }
    /// Sends the last state now, before the process ends.
    pub(super) fn flush(&self) {
        if let Some((socket, worker, _)) = &self.report {
            publish(socket, worker.clone(), snapshot(&self.inner));
        }
    }
    pub(super) fn joined(&self, session: &str, device: &str) {
        let phone = RemotePhone {
            device: device.to_owned(),
            since: devices::now_ms(),
            watching: vec![],
            last: None,
            twice: false,
        };
        let key = (self.scope.clone(), session.to_owned());
        self.change(|i| {
            i.talk.remove(&key);
            i.phones.insert(key, phone);
        });
    }
    /// A phone's session sent something. Told to the host only when it shows the pairing
    /// is in use from two places: this runs for every message.
    pub(super) fn heard(&self, session: &str) {
        self.heard_at(session, Instant::now());
    }
    fn heard_at(&self, session: &str, now: Instant) {
        let key = (self.scope.clone(), session.to_owned());
        let news = self.inner.lock().is_ok_and(|mut i| {
            let Some(device) = i.phones.get(&key).map(|p| p.device.clone()) else {
                return false;
            };
            let before = i.twice(&device);
            i.talk.entry(key).or_insert((now, now)).1 = now;
            !before && i.twice(&device)
        });
        if news {
            log::warn!("一台手机的配对正从两处同时使用");
            self.change(|_| ());
        }
    }
    pub(super) fn left(&self, session: &str) {
        let key = (self.scope.clone(), session.to_owned());
        self.change(|i| {
            i.phones.remove(&key);
            i.talk.remove(&key);
        });
    }
    pub(super) fn observer(&self, session: &str) -> Observer {
        let (live, key) = (self.clone(), (self.scope.clone(), session.to_owned()));
        Arc::new(move |activity| {
            live.change(|i| {
                let Some(p) = i.phones.get_mut(&key) else {
                    return;
                };
                match activity {
                    Activity::Watching(t) => p.watching.push(t),
                    Activity::Unwatched(t) => {
                        if let Some(at) = p.watching.iter().position(|w| *w == t) {
                            p.watching.remove(at);
                        }
                    }
                    Activity::Acted { op, terminal } => {
                        p.last = Some(RemoteAct {
                            op,
                            terminal,
                            at: devices::now_ms(),
                        })
                    }
                }
            })
        })
    }
}

fn publish(socket: &Path, worker: Option<String>, live: RemoteLive) {
    let _ = rpc(socket, &Request::RemoteReport { worker, live });
}

/// One relay up is enough for phones to reach the machine, so that is the state shown;
/// with more than one relay, the details name the relays that are not up.
fn snapshot(inner: &Mutex<Now>) -> RemoteLive {
    let i = inner.lock().unwrap_or_else(|e| e.into_inner());
    let mut devices = BTreeMap::<&str, RemotePhone>::new();
    for phone in i.phones.values() {
        devices
            .entry(&phone.device)
            .and_modify(|online| {
                online.since = online.since.min(phone.since);
                for terminal in &phone.watching {
                    if !online.watching.contains(terminal) {
                        online.watching.push(terminal.clone());
                    }
                }
                if phone.last.as_ref().map(|a| a.at) > online.last.as_ref().map(|a| a.at) {
                    online.last.clone_from(&phone.last);
                }
            })
            .or_insert_with(|| phone.clone());
    }
    let mut online: Vec<_> = devices.into_values().collect();
    for phone in &mut online {
        phone.twice = i.twice(&phone.device);
    }
    online.sort_by_key(|p| p.since);
    let states = || i.relays.iter().map(|(_, s, _)| *s);
    let state = [RemoteState::Connected, RemoteState::Connecting]
        .into_iter()
        .find(|want| states().any(|s| s == *want))
        .unwrap_or(if i.relays.is_empty() {
            RemoteState::Connecting
        } else {
            RemoteState::Failed
        });
    let many = i.relays.len() > 1;
    let detail = (i.relays.iter())
        .filter(|(_, s, d)| *s != RemoteState::Connected && !d.is_empty())
        .map(|(relay, _, d)| match many {
            true => format!("{}：{d}", host(relay)),
            false => d.clone(),
        })
        .collect::<Vec<_>>()
        .join("；");
    let relays = (i.relays.iter())
        .map(|(relay, state, detail)| RelayLive {
            relay: relay.clone(),
            state: *state,
            detail: detail.clone(),
        })
        .collect();
    RemoteLive {
        state,
        detail,
        online,
        relays,
    }
}

fn host(relay: &str) -> &str {
    relay.split_once("://").map_or(relay, |(_, rest)| rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_relay_up_is_up_and_sessions_of_two_relays_do_not_collide() {
        let live = Live::new(None);
        let (a, b) = (live.scoped("wss://a"), live.scoped("wss://b"));
        assert_eq!(snapshot(&live.inner).state, RemoteState::Connecting);
        a.state(RemoteState::Connected, String::new());
        b.state(RemoteState::Connected, String::new());
        a.joined("1", "phone-a");
        b.joined("1", "phone-b");
        assert_eq!(snapshot(&live.inner).online.len(), 2);
        b.state(RemoteState::Connecting, "超时，2 秒后重连".into());
        let now = snapshot(&live.inner);
        assert_eq!(now.state, RemoteState::Connected);
        assert_eq!(now.online.len(), 1);
        assert_eq!(now.online[0].device, "phone-a");
        assert_eq!(now.detail, "b：超时，2 秒后重连");
        a.state(RemoteState::Failed, "密钥不对".into());
        let now = snapshot(&live.inner);
        assert_eq!(now.state, RemoteState::Connecting);
        assert_eq!(now.detail, "a：密钥不对；b：超时，2 秒后重连");
        b.state(RemoteState::Failed, "版本太旧".into());
        assert_eq!(snapshot(&live.inner).state, RemoteState::Failed);
    }

    #[test]
    fn one_device_is_reported_once_until_its_last_session_leaves() {
        let live = Live::new(None);
        let (a, c) = (live.scoped("wss://a"), live.scoped("wss://c"));
        a.state(RemoteState::Connected, String::new());
        c.state(RemoteState::Connected, String::new());
        a.joined("same", "dual");
        c.joined("same", "dual");
        c.joined("other", "independent");
        {
            let mut now = live.inner.lock().unwrap();
            let first = now
                .phones
                .get_mut(&("wss://a".into(), "same".into()))
                .unwrap();
            first.since = 100;
            first.watching = vec!["shared".into(), "via-a".into()];
            first.last = Some(RemoteAct {
                op: "keys".into(),
                terminal: None,
                at: 200,
            });
            let second = now
                .phones
                .get_mut(&("wss://c".into(), "same".into()))
                .unwrap();
            second.since = 150;
            second.watching = vec!["shared".into(), "via-c".into()];
            second.last = Some(RemoteAct {
                op: "answer".into(),
                terminal: None,
                at: 300,
            });
        }
        let joined = snapshot(&live.inner);
        assert_eq!(joined.online.len(), 2, "{:?}", joined.online);
        let dual = joined.online.iter().find(|p| p.device == "dual").unwrap();
        assert_eq!(dual.since, 100);
        let mut watching = dual.watching.clone();
        watching.sort_unstable();
        assert_eq!(watching, ["shared", "via-a", "via-c"]);
        assert_eq!(dual.last.as_ref().unwrap().op, "answer");

        a.state(RemoteState::Connecting, String::new());
        let remaining = snapshot(&live.inner);
        assert_eq!(remaining.state, RemoteState::Connected);
        assert_eq!(remaining.online.len(), 2);
        let dual = remaining
            .online
            .iter()
            .find(|p| p.device == "dual")
            .unwrap();
        assert_eq!(dual.since, 150);
        assert_eq!(dual.watching, ["shared", "via-c"]);
        c.left("same");
        let alone = snapshot(&live.inner);
        assert_eq!(alone.online.len(), 1);
        assert_eq!(alone.online[0].device, "independent");
    }

    #[test]
    fn one_pairing_talking_from_two_places_is_told_and_a_reconnect_is_not() {
        let live = Live::new(None).scoped("wss://a");
        let other = live.scoped("wss://b");
        live.state(RemoteState::Connected, String::new());
        other.state(RemoteState::Connected, String::new());
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let twice = || snapshot(&live.inner).online.iter().any(|p| p.twice);

        // A phone that changed networks: the old session falls silent, the relay has not
        // noticed yet, and the new one goes on.
        live.joined("old", "phone");
        for s in (0..=300).step_by(15) {
            live.heard_at("old", at(s));
        }
        other.joined("new", "phone");
        for s in (301..=600).step_by(15) {
            other.heard_at("new", at(s));
        }
        assert!(!twice(), "a dead session is not a second place");
        // What the network held back may still arrive, within the relay's 75 s.
        live.heard_at("old", at(301 + 75));
        assert!(!twice(), "held back bytes are not a second place");
        live.left("old");

        // Dials beside the live connection come and go.
        for (n, s) in (601..=900).step_by(30).enumerate() {
            let probe = format!("probe{n}");
            live.joined(&probe, "phone");
            live.heard_at(&probe, at(s));
            live.heard_at(&probe, at(s + 20));
            other.heard_at("new", at(s + 20));
            live.left(&probe);
        }
        assert!(!twice(), "short dials are not a second place");

        // Computers keep several sessions; nothing is heard for them.
        live.joined("w1", "computer");
        live.joined("w2", "computer");

        // A copy of the link, in use while the phone is.
        live.joined("copy", "phone");
        let mut told = None;
        for s in (1000..=1200).step_by(15) {
            live.heard_at("copy", at(s));
            other.heard_at("new", at(s));
            if twice() && told.is_none() {
                told = Some(s - 1000);
            }
        }
        assert_eq!(told, Some(90));
        let now = snapshot(&live.inner);
        assert!(!now.online.iter().any(|p| p.device == "computer" && p.twice));
        live.left("copy");
        assert!(!twice(), "one place again");
    }

    #[test]
    fn a_single_relay_reads_as_before() {
        let live = Live::new(None).scoped("wss://a");
        live.state(RemoteState::Connecting, "超时".into());
        assert_eq!(snapshot(&live.inner).detail, "超时");
    }
}
