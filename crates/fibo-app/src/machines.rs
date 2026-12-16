//! Other machines the window shows beside this one: what `machines.json` names and what the
//! window last knew of each. Their rows, name, link and round trip come from each one's own
//! host, reached natively (`workbench/hosts.rs`, docs/decisions/2026-11-15-one-ui-many-hosts.md
//! step 3).
use fibo_core::{agent::Agent, model::SeenSession, status::Status, status_group::Column};
use fibo_remote::protocol::{Card, Machine, Space};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// Each connected machine's last round trip, by its host: what typing there waits for. One
/// owner for it, read by every view that names the machine; gone while it is not connected.
static LATENCY: Mutex<Option<std::collections::HashMap<String, Duration>>> = Mutex::new(None);

/// The last round trip to `host`, while it is connected.
pub fn latency(host: &str) -> Option<Duration> {
    crate::sync::lock(&LATENCY).as_ref()?.get(host).copied()
}
/// Records `rtt` for `host` (None: not connected); true when it moved enough to show.
pub fn set_latency(host: &str, rtt: Option<Duration>) -> bool {
    let mut all = crate::sync::lock(&LATENCY);
    let all = all.get_or_insert_with(Default::default);
    let before = match rtt {
        Some(rtt) => all.insert(host.to_owned(), rtt),
        None => all.remove(host),
    };
    moved(before, rtt)
}
/// Worth a redraw: appeared, went, or changed by more than 5 ms and a fifth.
fn moved(before: Option<Duration>, now: Option<Duration>) -> bool {
    match (before, now) {
        (Some(a), Some(b)) => {
            let d = a.abs_diff(b);
            d > Duration::from_millis(5) && d * 5 > a
        }
        (a, b) => a.is_some() != b.is_some(),
    }
}

/// One machine as the user wrote it down, kept in `<config>/machines.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spec {
    /// What `ssh` connects to: a name from `~/.ssh/config`, or `user@host`.
    pub host: String,
    /// `fibo` on that machine; unset tries `fibo` on its PATH, then the app bundle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// 先不管这台: it stays connected but asks nothing of you here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
    /// How its host's socket is reached here.
    #[serde(default, skip_serializing_if = "Via::is_ssh")]
    pub via: Via,
    /// Both ways kept and the faster one taken, `via` first when they are even
    /// (docs/multi-machine/routes.md). A separate field, not a third `via`: an older build
    /// ignores it and keeps to `via`, where an unknown `via` would fail the whole file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
}

/// The way to a machine (docs/decisions/2026-11-27-computers-over-relay.md).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    /// `ssh -L` to its socket: over Tailscale, the LAN, whatever `ssh` reaches it by.
    #[default]
    Ssh,
    /// `fibo remote dial` through the relay it was paired on (`fibo remote join`): no ssh.
    Relay,
}

impl Via {
    fn is_ssh(&self) -> bool {
        *self == Via::Ssh
    }
    /// The other way.
    pub fn other(self) -> Via {
        match self {
            Via::Ssh => Via::Relay,
            Via::Relay => Via::Ssh,
        }
    }
    /// How the window names it beside a round trip: `ssh 17 ms`, `中继 139 ms`.
    pub fn word(self) -> &'static str {
        match self {
            Via::Ssh => "ssh",
            Via::Relay => t!("中继"),
        }
    }
}

impl Spec {
    pub fn new(host: String) -> Self {
        Self {
            host,
            path: None,
            quiet: false,
            via: Via::Ssh,
            auto: false,
        }
    }
    /// Shell that sets `$p` to `fibo` on that machine: the path written down, else on its
    /// PATH (by the new name, then the old), else the app bundle in ~/Applications, else
    /// /Applications; Fibo.app, else one installed as Mooring.app.
    pub fn find_program(&self) -> String {
        match &self.path {
            Some(path) => format!("p={}", quote(path)),
            None => [
                "p=$(command -v fibo || command -v mooring)",
                "for d in \"$HOME/Applications\" /Applications; do for a in Fibo Mooring; do [ -x \"$p\" ] || p=\"$d/$a.app/Contents/MacOS/mooring\"; done; done",
            ]
            .join("; "),
        }
    }
    /// Rejects option-like or malformed hostnames (`-oProxyCommand=...`, whitespace, controls)
    /// before passing them to `ssh`.
    pub fn valid_host(host: &str) -> bool {
        !host.is_empty()
            && !host.starts_with('-')
            && !host.chars().any(|c| c.is_whitespace() || c.is_control())
    }
    pub fn validate_host(&self) -> io::Result<()> {
        if Self::valid_host(&self.host) {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid ssh host: {:?}", self.host),
            ))
        }
    }
    /// `ssh` to this machine running `script` there, with the options every link uses.
    pub fn ssh(&self, script: &str) -> Vec<String> {
        let mut argv = self.ssh_options("-T");
        argv.extend(["--".into(), self.host.clone(), script.to_owned()]);
        argv
    }
    /// `ssh <mode>` and the options every link to this machine uses, before the host.
    pub fn ssh_options(&self, mode: &str) -> Vec<String> {
        [
            "ssh",
            mode,
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=2",
        ]
        .map(str::to_owned)
        .to_vec()
    }
}

use fibo_platform::shell::quote_posix as quote;

/// `host` was paired here through the relay (`fibo remote join`): its link is kept as
/// `fibo-host`'s `relay::computer::link_file` writes it.
pub fn relay_paired(host: &str) -> bool {
    fibo_core::agent::config_dir()
        .and_then(|d| link_in(&d, host))
        .is_some_and(|f| f.is_file())
}

fn link_in(config: &Path, host: &str) -> Option<PathBuf> {
    let plain =
        !host.is_empty() && (host.chars()).all(|c| c.is_alphanumeric() || "-_.@".contains(c));
    plain.then(|| config.join("relay-links").join(format!("{host}.link")))
}

/// Which relay pairing `host` has here, as a fingerprint of its link (not the key itself):
/// `fibo remote join` again under the same name writes a new one, and a forward started
/// from the old link has to start again to use it.
fn pairing_in(config: &Path, host: &str) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let text = std::fs::read(link_in(config, host)?).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    Some(h.finish())
}

/// What says machines.json or a relay pairing changed under an open window (`fibo remote
/// join` in a terminal): each file's name, time and size.
pub fn signature() -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    fibo_core::agent::config_dir().map_or_else(Vec::new, |d| signature_in(&d))
}

fn signature_in(config: &Path) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    let links = std::fs::read_dir(config.join("relay-links")).into_iter();
    let links = links.flatten().flatten().map(|e| e.path());
    let mut out: Vec<_> = std::iter::once(config.join("machines.json"))
        .chain(links)
        .filter_map(|path| {
            let meta = std::fs::metadata(&path).ok()?;
            Some((path, meta.modified().ok(), meta.len()))
        })
        .collect();
    out.sort();
    out
}

pub fn file() -> Option<PathBuf> {
    fibo_core::agent::config_dir().map(|d| d.join("machines.json"))
}

/// `host` as machines.json says now; one it does not list (removed, or never written) is
/// reached by ssh, as a window attached to it always was.
pub fn current(host: &str) -> Spec {
    (load().unwrap_or_default().into_iter())
        .find(|s| s.host == host)
        .unwrap_or_else(|| Spec::new(host.to_owned()))
}

pub fn load() -> io::Result<Vec<Spec>> {
    load_from(&file().ok_or_else(|| io::Error::other(t!("找不到配置目录")))?)
}

fn load_from(file: &std::path::Path) -> io::Result<Vec<Spec>> {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(io::Error::new(
                e.kind(),
                t!("读不了 {display}：{e}", display = file.display(), e),
            ));
        }
    };
    serde_json::from_slice(&bytes).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            t!("{display} 格式不对：{e}", display = file.display(), e),
        )
    })
}

/// A machine setting acts on the list on disk, joined under the same lock as the CLI.
pub fn edit_list(change: impl FnOnce(&mut Vec<Spec>) -> io::Result<()>) -> io::Result<Vec<Spec>> {
    edit_list_at(
        &file().ok_or_else(|| io::Error::other(t!("找不到配置目录")))?,
        change,
    )
}

fn edit_list_at(
    file: &std::path::Path,
    change: impl FnOnce(&mut Vec<Spec>) -> io::Result<()>,
) -> io::Result<Vec<Spec>> {
    let _lock = fibo_core::agent::lock_machine_list(file)?;
    let mut specs = load_from(file)?;
    change(&mut specs)?;
    fibo_platform::fs::write_atomic(file, &serde_json::to_vec_pretty(&specs)?)?;
    Ok(specs)
}

fn spec_of<'a>(specs: &'a mut [Spec], host: &str) -> io::Result<&'a mut Spec> {
    specs
        .iter_mut()
        .find(|s| s.host == host)
        .ok_or_else(|| io::Error::other(t!("设置里没有 {host} 这台电脑", host)))
}

/// Sets 先不管 on what the file holds now, leaving everything else in it alone.
pub fn set_quiet(host: &str, quiet: bool) -> io::Result<()> {
    edit_list(|specs| {
        spec_of(specs, host)?.quiet = quiet;
        Ok(())
    })
    .map(drop)
}

/// 路线 in settings: both ways (`None`), or only `via`; everything else the file says stays.
pub fn set_route(host: &str, only: Option<Via>) -> io::Result<Vec<Spec>> {
    edit_list(|specs| {
        let spec = spec_of(specs, host)?;
        match only {
            Some(via) => (spec.via, spec.auto) = (via, false),
            None => spec.auto = true,
        }
        Ok(())
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Connecting,
    Online,
    /// Why it is not connected; it keeps retrying.
    Offline(String),
}

/// A session on the desktop board whose machine has no running terminal for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardSession {
    pub id: String,
    pub space: Option<String>,
    /// Cache key on this session's host, never a local filesystem path.
    pub cwd: String,
    pub title: String,
    pub agent: Agent,
    pub status: Status,
    pub column: Column,
    pub at: u64,
    pub needs_you: bool,
    pub seen: SeenSession,
    pub version: Option<String>,
}

/// What the window draws for one machine.
#[derive(Debug, Clone)]
pub struct View {
    pub spec: Spec,
    pub link: Link,
    /// Its own name and id, once it said hello.
    pub machine: Option<Machine>,
    /// The instance and revision that supplied the workspace now projected here.
    pub snapshot: Option<(String, u64)>,
    pub spaces: Vec<Space>,
    pub terminals: Vec<Card>,
    pub board_history: Arc<[BoardSession]>,
    pub board_history_at: u64,
    /// Its terminals in 置顶, as its host keeps them; None from a host before it did.
    pub pins: Option<Vec<String>>,
}

/// One machine as the window knows it, fed by its own host here (`hosts`).
pub struct Remote {
    pub forward_path: Arc<crate::attach::EmbeddedPath>,
    pub view: Arc<Mutex<View>>,
    /// The relay pairing kept for it when it was read ([`pairing_in`]).
    pairing: Option<u64>,
}

impl Remote {
    /// A machine not reached yet.
    pub fn new(spec: Spec) -> Self {
        let pairing = fibo_core::agent::config_dir().and_then(|d| pairing_in(&d, &spec.host));
        Self::paired(spec, pairing)
    }

    /// Reached the same way as `fresh`, read again from disk: same machine, same 路线 and
    /// the same relay pairing. Otherwise its forward starts again, so a window left open
    /// across `fibo remote join` or a change in settings takes the new way.
    pub fn same_way(&self, fresh: &Remote) -> bool {
        let way = |r: &Remote| {
            let s = crate::sync::lock(&r.view).spec.clone();
            (s.host, s.via, s.auto, s.path, r.pairing)
        };
        way(self) == way(fresh)
    }

    fn paired(spec: Spec, pairing: Option<u64>) -> Self {
        let view = View {
            spec,
            link: Link::Connecting,
            machine: None,
            snapshot: None,
            spaces: Vec::new(),
            terminals: Vec::new(),
            board_history: Arc::default(),
            board_history_at: 0,
            pins: None,
        };
        Self {
            forward_path: Arc::default(),
            view: Arc::new(Mutex::new(view)),
            pairing,
        }
    }

    /// A machine that lists `terminals` and never connects: for screenshots only.
    #[cfg(feature = "visual-test")]
    pub fn fixed(spec: Spec, spaces: Vec<Space>, terminals: Vec<Card>) -> Self {
        let snapshot = Some((format!("fixture:{}", spec.host), 0));
        let view = View {
            spec,
            link: Link::Online,
            machine: None,
            snapshot,
            spaces,
            terminals,
            board_history: Arc::default(),
            board_history_at: 0,
            pins: None,
        };
        Self {
            forward_path: Arc::default(),
            view: Arc::new(Mutex::new(view)),
            pairing: None,
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_round_trip_redraws_only_when_it_moves_enough() {
        let ms = |n| Some(Duration::from_millis(n));
        assert!(moved(None, ms(20)), "appeared");
        assert!(moved(ms(20), None), "went");
        assert!(!moved(ms(20), ms(24)), "jitter under 5 ms");
        assert!(!moved(ms(200), ms(220)), "a tenth");
        assert!(moved(ms(20), ms(40)));
        assert!(moved(ms(200), ms(260)));
    }
    use super::*;

    #[test]
    fn the_program_there_is_found_through_ssh() {
        let named = Spec {
            host: "mac2".into(),
            path: Some("/opt/My Apps/mooring".into()),
            quiet: false,
            via: Via::Ssh,
            auto: false,
        };
        let argv = named.ssh(&named.find_program());
        assert_eq!(argv[0], "ssh");
        assert!(argv.contains(&"BatchMode=yes".to_owned()));
        assert_eq!(argv[argv.len() - 3], "--");
        assert_eq!(argv[argv.len() - 2], "mac2");
        assert_eq!(argv.last().unwrap(), "p='/opt/My Apps/mooring'");
        assert!(Spec::valid_host("mac2"));
        assert!(Spec::valid_host("alice@mac2.local"));
        assert!(!Spec::valid_host("-oProxyCommand=id"));
        assert!(!Spec::valid_host("mac2 -oProxyCommand=id"));
        assert!(!Spec::valid_host(""));
        assert!(
            Spec::new("-oProxyCommand=id".into())
                .validate_host()
                .is_err()
        );
        let unnamed = Spec {
            host: "mac2".into(),
            path: None,
            quiet: false,
            via: Via::Ssh,
            auto: false,
        };
        let probe = unnamed.find_program();
        assert!(probe.contains("command -v fibo || command -v mooring"));
        assert!(probe.contains("for a in Fibo Mooring"));
    }

    /// `fibo remote join` under an open window: a machine joined again (a new link), or an
    /// ssh machine that gained the relay, is reached again; one left alone keeps its forward.
    #[test]
    fn a_join_under_an_open_window_changes_the_way_it_reaches_the_machine() {
        let root = std::env::temp_dir().join(format!("fibo-join-reroute-{}", std::process::id()));
        let links = root.join("relay-links");
        std::fs::create_dir_all(&links).unwrap();
        let remote = |host: &str, via: Via, auto: bool| {
            let spec = Spec {
                via,
                auto,
                ..Spec::new(host.to_owned())
            };
            Remote::paired(spec, pairing_in(&root, host))
        };
        std::fs::write(links.join("mac2.link"), "fibo://pair?old").unwrap();
        let open = remote("mac2", Via::Relay, false);
        let ssh_only = remote("mac3", Via::Ssh, true);
        let seen = signature_in(&root);
        assert!(
            open.same_way(&remote("mac2", Via::Relay, false)),
            "nothing changed"
        );

        std::fs::write(links.join("mac2.link"), "fibo://pair?new").unwrap();
        std::fs::write(links.join("mac3.link"), "fibo://pair?first").unwrap();
        assert_ne!(signature_in(&root), seen, "the window sees the join");
        assert!(
            !open.same_way(&remote("mac2", Via::Relay, false)),
            "joined again"
        );
        assert!(
            !ssh_only.same_way(&remote("mac3", Via::Ssh, true)),
            "gained the relay"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    fn spec(host: &str, quiet: bool) -> Spec {
        Spec {
            quiet,
            ..Spec::new(host.to_owned())
        }
    }
    #[test]
    fn a_file_from_before_quiet_reads_as_attending_and_attending_is_not_written() {
        let old: Vec<Spec> = serde_json::from_str(r#"[{"host":"apple"}]"#).unwrap();
        assert!(!old[0].quiet);
        let text = serde_json::to_string(&old).unwrap();
        assert!(!text.contains("quiet"), "{text}");
        let text = serde_json::to_string(&[spec("apple", true)]).unwrap();
        let back: Vec<Spec> = serde_json::from_str(&text).unwrap();
        assert!(back[0].quiet, "先不管 did not survive a save: {text}");
    }
    #[test]
    fn quiet_goes_both_ways_and_touches_one_machine() {
        let mut specs = vec![spec("apple", false), spec("pear", false)];
        spec_of(&mut specs, "apple").unwrap().quiet = true;
        assert!(specs[0].quiet && !specs[1].quiet);
        spec_of(&mut specs, "apple").unwrap().quiet = false;
        assert!(specs.iter().all(|s| !s.quiet));
        assert!(spec_of(&mut specs, "unknown").is_err());
    }

    #[test]
    fn settings_change_only_the_target_even_after_another_process_writes() {
        let root = std::env::temp_dir().join(format!("fibo-machine-edits-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("machines.json");
        std::fs::write(&file, r#"[{"host":"apple"},{"host":"already-removed"}]"#).unwrap();
        let settings = load_from(&file).unwrap();
        let remove = &settings[0].host;
        std::fs::write(
            &file,
            r#"[{"host":"apple","auto":true},{"host":"from-cli","via":"relay","quiet":true}]"#,
        )
        .unwrap();
        edit_list_at(&file, |specs| {
            specs.retain(|spec| &spec.host != remove);
            specs.push(spec("from-settings", false));
            Ok(())
        })
        .unwrap();
        let saved = load_from(&file).unwrap();
        assert_eq!(
            saved.iter().map(|s| s.host.as_str()).collect::<Vec<_>>(),
            ["from-cli", "from-settings"]
        );
        assert_eq!(saved[0].via, Via::Relay);
        assert!(saved[0].quiet);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_machine_config_is_not_overwritten_by_settings() {
        let root = std::env::temp_dir().join(format!(
            "fibo-machines-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("machines.json");
        let invalid = br#"[{"host":"apple"}, broken]"#;
        std::fs::write(&file, invalid).unwrap();
        let new = |list: &mut Vec<Spec>| {
            list.push(spec("new-machine", false));
            Ok(())
        };
        assert_eq!(
            load_from(&file).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(edit_list_at(&file, new).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), invalid);
        // An unreadable path is not an initial empty configuration either.
        assert!(load_from(&root).is_err());
        assert!(edit_list_at(&root, new).is_err());
        assert!(root.is_dir());
        // A genuinely absent file remains a supported first-run case.
        let missing = root.join("new/machines.json");
        assert!(load_from(&missing).unwrap().is_empty());
        edit_list_at(&missing, new).unwrap();
        assert_eq!(load_from(&missing).unwrap(), [spec("new-machine", false)]);
        std::fs::remove_dir_all(root).unwrap();
    }
}
