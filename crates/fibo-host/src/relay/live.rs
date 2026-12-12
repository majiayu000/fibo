use crate::remote::{Activity, Observer};
use fibo_core::protocol::{
    rpc, RelayLive, RemoteAct, RemoteLive, RemotePhone, RemoteState, Request, REMOTE_WORKER_ENV,
};
use fibo_host::devices;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

/// Each relay's state and why it is not connected, and the phones on by relay and session.
#[derive(Default)]
struct Now {
    /// In the order [`Live::scoped`] first named them: the setting's order.
    relays: Vec<(String, RemoteState, String)>,
    phones: BTreeMap<(String, String), RemotePhone>,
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
        };
        let key = (self.scope.clone(), session.to_owned());
        self.change(|i| {
            i.phones.insert(key, phone);
        });
    }
    pub(super) fn left(&self, session: &str) {
        let key = (self.scope.clone(), session.to_owned());
        self.change(|i| {
            i.phones.remove(&key);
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
    fn a_single_relay_reads_as_before() {
        let live = Live::new(None).scoped("wss://a");
        live.state(RemoteState::Connecting, "超时".into());
        assert_eq!(snapshot(&live.inner).detail, "超时");
    }
}
