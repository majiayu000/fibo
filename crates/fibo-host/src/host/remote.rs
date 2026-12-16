//! Keeps `fibo remote --relay` running while phones are turned on, as a child of the
//! host: the network side stays in its own process, so a fault there ends only it. Its
//! reports of who is on are passed to the app with the rest of the host's status.
//!
//! The setting lives in `remote-relay.json` next to the socket (0600: it may hold the
//! relays' keys). `also` lists more relays the child stays on beside `relay`
//! (docs/decisions/2026-11-26-two-relays.md); files from before 11-26 have none. `moving`
//! lists replaced relays kept on while phones move off them ([`moving`]). A child that
//! exits on its own was taken over (a newer child on this machine) or failed to start, and
//! is not restarted until the setting changes; a relay refusing it only waits inside it; one killed by a signal it
//! did not get from here is restarted after a pause. Pushed off its code from elsewhere,
//! the child itself waits and takes it back (#69).
use fibo_core::protocol::{RemoteLive, RemoteRelay, RemoteState, RemoteStatus, REMOTE_WORKER_ENV};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

mod also;
mod moving;
use also::merge_also;
pub use moving::Moving;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub enabled: bool,
    pub relay: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<RemoteRelay>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        with = "moving::one_or_many"
    )]
    pub moving: Vec<Moving>,
    /// A new identifier whenever the routes advertised during a move change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migration: Option<String>,
}

impl Config {
    pub fn advertised_relays(&self) -> Vec<String> {
        self.retained_relays().map(str::to_owned).collect()
    }

    fn retained_relays(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.relay.as_str())
            .chain(self.also.iter().map(|a| a.relay.as_str()))
            .filter(|relay| self.enabled && !relay.is_empty())
    }

    fn same_routes(&self, other: &Self) -> bool {
        self.enabled == other.enabled
            && self.relay == other.relay
            && self.key == other.key
            && self.also == other.also
    }

    /// The relays the child dials beside `relay`: `also`, then those phones move off.
    fn extra(&self) -> Vec<RemoteRelay> {
        let moving = self.moving.iter().map(|m| RemoteRelay {
            relay: m.relay.clone(),
            key: m.key.clone(),
        });
        self.also.iter().cloned().chain(moving).collect()
    }
}

/// The child reads the other relays and their keys here, out of its command line.
pub const ALSO_ENV: &str = "MOORING_RELAY_ALSO";

fn file(root: &Path) -> PathBuf {
    root.join("remote-relay.json")
}

pub fn load(root: &Path) -> Config {
    std::fs::read(file(root))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// For a setting that is written back: one that cannot be understood is an error, never
/// 「off, no key」, since saving over it would drop the relays' keys.
fn load_for_update(root: &Path) -> io::Result<Config> {
    fibo_core::state_file::read_for_update(&file(root))
}

fn save(root: &Path, config: &Config) -> io::Result<()> {
    fibo_platform::fs::write_private(&file(root), &serde_json::to_vec_pretty(config)?)
}

pub(crate) struct Supervisor {
    pub(super) push: Mutex<super::http_ask::phone::Offers>,
    root: PathBuf,
    inner: Mutex<Inner>,
    changed: Condvar,
    /// Called whenever what the app should show changed.
    on_change: Box<dyn Fn() + Send + Sync>,
}

struct Inner {
    config: Config,
    /// Bumped by every configure, so the loop knows its child is stale.
    generation: u64,
    child: Option<Worker>,
    live: RemoteLive,
    /// On startup, let the current relays register before retiring the old ones.
    finish_startup_move: bool,
}

struct Worker {
    pid: u32,
    token: String,
}

impl Inner {
    fn registered_relays(&self) -> Vec<&str> {
        if self.child.is_none() {
            return Vec::new();
        }
        self.live
            .relays
            .iter()
            .filter(|r| {
                r.state == RemoteState::Connected
                    && self.config.retained_relays().any(|a| a == r.relay)
            })
            .map(|r| r.relay.as_str())
            .collect()
    }

    fn report(&mut self, worker: Option<&str>, live: RemoteLive) -> Option<bool> {
        let active = self
            .child
            .as_ref()
            .is_some_and(|child| worker == Some(child.token.as_str()));
        if !self.config.enabled || !active {
            return None;
        }
        let changed = self.live != live;
        if changed {
            self.live = live;
        }
        Some(changed)
    }
}

impl Supervisor {
    pub(crate) fn start(root: &Path, on_change: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        let (config, live) = match load_for_update(root) {
            Ok(mut config) => {
                let mut next = config.clone();
                let settled = settle(root, &mut next, &[]).unwrap_or(false);
                let needs_migration = !next.moving.is_empty() && next.migration.is_none();
                if needs_migration {
                    next.migration = Some(uuid::Uuid::new_v4().to_string());
                }
                if (settled || needs_migration) && save(root, &next).is_ok() {
                    config = next;
                }
                let live = RemoteLive {
                    state: if config.enabled {
                        RemoteState::Connecting
                    } else {
                        RemoteState::Off
                    },
                    ..Default::default()
                };
                (config, live)
            }
            // Stays off and says why until the file is fixed or removed.
            Err(e) => (
                Config::default(),
                RemoteLive {
                    state: RemoteState::Failed,
                    detail: e.to_string(),
                    ..Default::default()
                },
            ),
        };
        let s = Arc::new(Self {
            push: Mutex::default(),
            root: root.to_owned(),
            inner: Mutex::new(Inner {
                finish_startup_move: config.enabled && !config.moving.is_empty(),
                config,
                generation: 0,
                child: None,
                live,
            }),
            changed: Condvar::new(),
            on_change: Box::new(on_change),
        });
        let run = s.clone();
        std::thread::spawn(move || run.run());
        s
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn configure(
        &self,
        enabled: bool,
        relay: String,
        key: Option<String>,
        also: Option<Vec<RemoteRelay>>,
    ) -> io::Result<()> {
        let mut inner = self.lock();
        let mut saved = load_for_update(&self.root)?;
        let relay = relay.trim().to_owned();
        let mut config = Config {
            enabled,
            also: merge_also(saved.also.clone(), also, &relay),
            relay,
            key: match key {
                None => saved.key.clone(),
                Some(key) => Some(key.trim().to_owned()).filter(|key| !key.is_empty()),
            },
            moving: vec![],
            migration: None,
        };
        // A live report is for the worker's exact settings, including registration keys.
        let registered = if saved == inner.config && saved.same_routes(&config) {
            inner.registered_relays()
        } else {
            Vec::new()
        };
        let _ = settle(&self.root, &mut saved, &registered);
        let now = crate::devices::now();
        config.moving = moving::after_save(&saved, &config, now, || {
            let devices = crate::devices::load_for_update(&self.socket())?;
            Ok(devices.iter().any(|d| !d.pairing_expired(now)))
        })?;
        if !config.moving.is_empty() {
            if saved.advertised_relays() == config.advertised_relays() {
                config.migration = saved.migration;
            }
            if config.migration.is_none() {
                config.migration = Some(uuid::Uuid::new_v4().to_string());
            }
        }

        if config.enabled {
            for relay in std::iter::once(&config.relay).chain(config.also.iter().map(|a| &a.relay))
            {
                fibo_remote::link::Link::websocket_base(relay).map_err(io::Error::other)?;
            }
        }
        save(&self.root, &config)?;
        self.restart(&mut inner, config);
        drop(inner);
        (self.on_change)();
        Ok(())
    }

    fn restart(&self, inner: &mut Inner, config: Config) {
        inner.config = config;
        inner.finish_startup_move = false;
        inner.generation += 1;
        inner.live = RemoteLive {
            state: if inner.config.enabled {
                RemoteState::Connecting
            } else {
                RemoteState::Off
            },
            ..Default::default()
        };
        if let Some(child) = inner.child.take() {
            let _ = fibo_platform::process::terminate(child.pid as i32);
        }
        self.changed.notify_all();
    }

    /// A report from the running child; ignored once the setting moved on.
    pub(crate) fn report(&self, worker: Option<&str>, live: RemoteLive) {
        let mut inner = self.lock();
        let Some(mut changed) = inner.report(worker, live) else {
            return;
        };
        let registered = inner.finish_startup_move.then(|| inner.registered_relays());
        if let Some(registered) = registered.filter(|routes| !routes.is_empty()) {
            let found = load_for_update(&self.root)
                .ok()
                .filter(|saved| saved == &inner.config);
            if let Some(mut saved) = found {
                match settle(&self.root, &mut saved, &registered) {
                    Ok(false) => inner.finish_startup_move = false,
                    Ok(true) if save(&self.root, &saved).is_ok() => {
                        self.restart(&mut inner, saved);
                        changed = true;
                    }
                    // Keep the startup check pending after a storage error.
                    _ => {}
                }
            }
        }
        drop(inner);
        if changed {
            (self.on_change)();
        }
    }

    pub(crate) fn status(&self) -> RemoteStatus {
        let socket = self.socket();
        let seen = crate::devices::last_seen(&socket);
        let (devices, devices_error) = match crate::devices::load_for_update(&socket) {
            Ok(devices) => (devices, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        let inner = self.lock();
        RemoteStatus {
            enabled: inner.config.enabled,
            relay: inner.config.relay.clone(),
            keyed: inner.config.key.is_some(),
            also: inner.config.also.iter().map(|a| a.relay.clone()).collect(),
            also_keyed: inner.config.also.first().is_some_and(|a| a.key.is_some()),
            // The newest move waits for every phone the earlier ones wait for, and more.
            moving: inner.config.moving.last().map(|m| m.relay.clone()),
            moving_left: inner.config.moving.last().map_or(0, |m| {
                moving::left(
                    m,
                    &devices,
                    inner.config.migration.as_deref(),
                    &inner.registered_relays(),
                )
            }),
            moving_earlier: (inner.config.moving.iter().rev().skip(1))
                .map(|m| m.relay.clone())
                .collect(),
            devices_error,
            devices: devices
                .into_iter()
                .map(|d| fibo_core::protocol::RemoteDevice {
                    last_seen: seen.get(&d.id).copied(),
                    id: d.id,
                    name: d.name,
                    role: serde_json::to_value(d.role)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_owned))
                        .unwrap_or_default(),
                    paired: d.paired,
                    kind: match d.kind {
                        crate::devices::Kind::Computer => "computer".into(),
                        crate::devices::Kind::Phone => String::new(),
                    },
                })
                .collect(),
            live: inner.live.clone(),
        }
    }

    pub(crate) fn relay_learned(
        &self,
        device: &str,
        migration: &str,
        relay: &str,
    ) -> io::Result<bool> {
        let inner = self.lock();
        if !inner.config.enabled || inner.config.migration.as_deref() != Some(migration) {
            return Err(io::Error::other("relay migration changed"));
        }
        if !inner.config.retained_relays().any(|r| r == relay) {
            return Err(io::Error::other(
                "relay migration requires a retained route",
            ));
        }
        crate::devices::relay_learned(&self.socket(), device, migration, relay)
    }

    pub(crate) fn socket(&self) -> PathBuf {
        self.root.join("workbench.sock")
    }

    /// The paired devices changed: show the app.
    pub(crate) fn refresh(&self) {
        (self.on_change)();
    }

    pub(crate) fn relay(&self) -> String {
        self.lock().config.relay.clone()
    }

    pub(crate) fn enabled(&self) -> bool {
        self.lock().config.enabled
    }

    pub(crate) fn also(&self) -> Vec<RemoteRelay> {
        self.lock().config.also.clone()
    }

    fn set(&self, generation: u64, live: RemoteLive) {
        let mut inner = self.lock();
        if inner.generation == generation {
            inner.live = live;
            drop(inner);
            (self.on_change)();
        }
    }

    fn run(&self) {
        let mut pause = Duration::from_secs(1);
        loop {
            let (config, generation) = {
                let mut inner = self.lock();
                while !inner.config.enabled {
                    inner = self.changed.wait(inner).unwrap_or_else(|e| e.into_inner());
                }
                (inner.config.clone(), inner.generation)
            };
            // Tests run the host inside their own binary and name fibo here.
            let exe = match std::env::var_os("MOORING_REMOTE_EXE")
                .map(PathBuf::from)
                .map_or_else(std::env::current_exe, Ok)
            {
                Ok(exe) => exe,
                Err(e) => return eprintln!("fibo: remote unavailable: {e}"),
            };
            let token = uuid::Uuid::new_v4().to_string();
            let mut command = Command::new(exe);
            command
                .args(["remote", "--relay", &config.relay, "--report", "--runtime"])
                .arg(&self.root)
                .env(REMOTE_WORKER_ENV, &token)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            fibo_platform::process::no_console(&mut command);
            match &config.key {
                Some(key) => command.env("MOORING_RELAY_KEY", key),
                None => command.env_remove("MOORING_RELAY_KEY"),
            };
            let extra = config.extra();
            match serde_json::to_string(&extra) {
                Ok(also) if !extra.is_empty() => command.env(ALSO_ENV, also),
                _ => command.env_remove(ALSO_ENV),
            };
            let mut child = match command.spawn() {
                Ok(child) => child,
                Err(e) => {
                    self.failed(generation, t!("启动失败：{e}", e));
                    continue;
                }
            };
            {
                let mut inner = self.lock();
                if inner.generation != generation {
                    // The setting changed during spawn, before configure could see this PID.
                    drop(inner);
                    let _ = child.kill();
                    let _ = child.wait();
                    pause = Duration::from_secs(1);
                    continue;
                }
                inner.child = Some(Worker {
                    pid: child.id(),
                    token,
                });
            }
            // Its last words say why it stopped; earlier lines are passed on to the log.
            let last = Arc::new(Mutex::new(String::new()));
            let reader = child.stderr.take().map(|err| {
                let last = last.clone();
                std::thread::spawn(move || {
                    for line in io::BufReader::new(err).lines().map_while(Result::ok) {
                        eprintln!("{line}");
                        if let Ok(mut l) = last.lock() {
                            *l = line;
                        }
                    }
                })
            });
            let status = child.wait();
            if let Some(r) = reader {
                let _ = r.join();
            }
            let stale = {
                let mut inner = self.lock();
                inner.child = None;
                inner.generation != generation
            };
            if stale {
                pause = Duration::from_secs(1);
                continue;
            }
            let said = last.lock().map(|l| l.clone()).unwrap_or_default();
            match status {
                Ok(s) if fibo_platform::process::was_signalled(&s) => {
                    self.set(
                        generation,
                        RemoteLive {
                            state: RemoteState::Connecting,
                            detail: t!(
                                "连接中继的进程意外结束，{as_secs} 秒后重启",
                                as_secs = pause.as_secs()
                            ),
                            ..Default::default()
                        },
                    );
                    let inner = self.lock();
                    let _ = self.changed.wait_timeout(inner, pause);
                    pause = (pause * 2).min(Duration::from_secs(30));
                }
                _ => {
                    let why = said.strip_prefix("fibo: ").unwrap_or(&said).to_owned();
                    self.failed(generation, why);
                }
            }
        }
    }

    /// Stops trying until the setting changes.
    fn failed(&self, generation: u64, detail: String) {
        self.set(
            generation,
            RemoteLive {
                state: RemoteState::Failed,
                detail,
                ..Default::default()
            },
        );
        let mut inner = self.lock();
        while inner.generation == generation {
            inner = self.changed.wait(inner).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        if let Some(child) = self.lock().child.take() {
            let _ = fibo_platform::process::terminate(child.pid as i32);
        }
    }
}

/// Drops moves only once each eligible device has proven a currently registered route.
fn settle(root: &Path, config: &mut Config, registered: &[&str]) -> io::Result<bool> {
    if config.moving.is_empty() {
        return Ok(false);
    }
    let socket = root.join("workbench.sock");
    let devices = crate::devices::load_for_update(&socket)?;
    let before = config.moving.len();
    let migration = config.migration.as_deref();
    config
        .moving
        .retain(|m| moving::left(m, &devices, migration, registered) > 0);
    if config.moving.is_empty() {
        config.migration = None;
    }
    Ok(config.moving.len() < before)
}

#[cfg(test)]
mod report_tests {
    use super::*;
    use fibo_core::protocol::RelayLive;

    #[test]
    fn earlier_workers_cannot_replace_the_active_status() {
        let live = |relays: &[&str]| RemoteLive {
            state: RemoteState::Connected,
            relays: relays
                .iter()
                .map(|r| RelayLive {
                    relay: (*r).to_owned(),
                    state: RemoteState::Connected,
                    detail: String::new(),
                })
                .collect(),
            ..Default::default()
        };
        let mut inner = Inner {
            config: Config {
                enabled: true,
                relay: "wss://c".to_owned(),
                ..Default::default()
            },
            generation: 2,
            finish_startup_move: false,
            child: Some(Worker {
                pid: 123,
                token: "active-c".to_owned(),
            }),
            live: RemoteLive {
                state: RemoteState::Connecting,
                ..Default::default()
            },
        };
        assert_eq!(
            inner.report(Some("old-a-plus-c"), live(&["wss://c", "wss://a"])),
            None,
            "previous configuration replaced Connecting with {:?}",
            inner.live
        );
        assert_eq!(inner.report(Some("replaced-c"), live(&["wss://c"])), None);
        assert_eq!(inner.report(None, live(&["wss://c"])), None);
        assert_eq!(inner.live.state, RemoteState::Connecting);
        assert_eq!(
            inner.report(Some("active-c"), live(&["wss://c"])),
            Some(true)
        );
        assert_eq!(
            inner.report(Some("active-c"), live(&["wss://c"])),
            Some(false)
        );
        assert_eq!(inner.live, live(&["wss://c"]));
    }
}
