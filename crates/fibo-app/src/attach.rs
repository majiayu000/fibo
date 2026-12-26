//! Other machines' own hosts, worked with the same code as this machine's
//! (docs/decisions/2026-11-14-one-window-many-hosts.md). For each, an `ssh -L` keeps that
//! host's socket at `<runtime>/m/<host>/workbench.sock` here; a thread starts it again
//! whenever it ends, until the app quits. A host there is never started, stopped or replaced
//! from here. `Host` says, for any socket this app talks to, which machine it is.
//! A machine paired through the relay (`via: relay`) is kept the same way by
//! `fibo remote dial` instead of `ssh -L` (docs/decisions/2026-11-27-computers-over-relay.md).
//! One with both (`auto`) keeps the two side by side and this window chooses (`routes`).
use crate::machines::{Spec, Via};
use fibo_platform::local;
use routes::{Ways, beside, slot};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod agents;
mod kept;
mod launch;
mod paths;
mod quota;
mod restart;
mod routes;
mod supervisor;
#[cfg(test)]
pub use kept::as_far;
pub use kept::{ask, deliver};
pub use launch::{launch_link, prepare_launch};
pub use paths::{EmbeddedPath, root};
use restart::prepare;
pub(crate) use routes::greet;
pub use routes::{Route, round_trip};
use supervisor::supervise;

/// What a machine says of itself: home, shell, and its id and name.
struct Info {
    home: String,
    shell: String,
    machine: (String, String),
}
/// What [`remote_socket`] and [`relay_about`] answer: that host's socket there (empty
/// through the relay), `$HOME`, `$SHELL`, its id and name.
type Answer = (String, String, String, (String, String), Option<u64>);

struct Forward {
    spec: Spec,
    /// That host's socket on its machine, as it said (`fibo socket`); empty until ssh
    /// answered.
    remote: Mutex<String>,
    /// `$HOME`, `$SHELL` (what its terminals start, as its own window's do), and its id and
    /// name as its host gives them to phones (`machine-id`, `machine-name` beside its
    /// socket, else its host name). SSH is authoritative if both ways answered.
    info: Mutex<Option<Info>>,
    /// Its id as each way said it, by [`slot`]: both must be the same machine.
    ids: Mutex<[Option<String>; 2]>,
    preferred_relay: Mutex<Option<u64>>,
    ssh_problem: Mutex<Option<String>>,
    /// Where it is forwarded to here: `<root>/workbench.sock`.
    local: PathBuf,
    /// Another forward can reuse this socket after disconnection.
    quotas: Mutex<quota::Asked>,
    /// Kept with this forward, even when its socket path is later reused.
    agents: Mutex<Vec<fibo_core::agent::AgentChoice>>,
    agent_revision: std::sync::atomic::AtomicU64,
    /// Kept open between this window's reads of that host.
    links: fibo_core::delivery::Links,
    launch: Mutex<Option<launch::Spare>>,
    /// Each way's `ssh -L` or `fibo remote dial`, by [`slot`].
    children: [Mutex<Option<Child>>; 2],
    stopped: AtomicBool,
    /// Both ways kept (`auto` and paired on the relay); None for one way, which listens on
    /// `local` itself.
    ways: Option<Arc<Ways>>,
}

impl Forward {
    fn new(spec: Spec, local: PathBuf, both: bool) -> Self {
        Self {
            spec,
            remote: Mutex::new(String::new()),
            info: Mutex::new(None),
            ids: Mutex::new([None, None]),
            preferred_relay: Mutex::new(None),
            ssh_problem: Mutex::new(None),
            links: fibo_core::delivery::Links::new(&local),
            launch: Mutex::default(),
            local,
            quotas: Mutex::default(),
            agents: Mutex::default(),
            agent_revision: Default::default(),
            children: [Mutex::new(None), Mutex::new(None)],
            stopped: AtomicBool::new(false),
            ways: both.then(Default::default),
        }
    }

    fn info(&self) -> std::sync::MutexGuard<'_, Option<Info>> {
        crate::sync::lock(&self.info)
    }
    /// Asks the way `via` what that machine is.
    fn ask(&self, via: Via) -> io::Result<Answer> {
        match via {
            Via::Ssh => remote_socket(&self.spec),
            Via::Relay => relay_about(&self.spec),
        }
    }
    /// Keeps what `via` answered.
    fn learn(
        &self,
        via: Via,
        (remote, home, shell, machine, preferred_relay): Answer,
    ) -> io::Result<()> {
        if via == Via::Relay
            && machine.0.is_empty()
            && let Some(ways) = &self.ways
        {
            let why = t!("中继没有返回机器 ID");
            ways.reject_relay(why.to_owned(), false);
            return Err(io::Error::other(why));
        }
        self.learn_identity(via, &machine.0);
        if via == Via::Ssh {
            *crate::sync::lock(&self.remote) = remote;
        } else {
            *crate::sync::lock(&self.preferred_relay) = preferred_relay;
        }
        let mut info = self.info();
        if info.is_none() || via == Via::Ssh {
            *info = Some(Info {
                home,
                shell,
                machine,
            });
        }
        Ok(())
    }
    fn learn_identity(&self, via: Via, id: &str) {
        let mut ids = crate::sync::lock(&self.ids);
        let relay_was_only_identity = ids[slot(Via::Ssh)].as_deref().is_none_or(str::is_empty)
            && ids[slot(Via::Relay)].is_some();
        ids[slot(via)] = Some(id.to_owned());
        let disagrees = matches!(&*ids,
            [Some(ssh), Some(relay)] if !ssh.is_empty() && !relay.is_empty() && ssh != relay);
        drop(ids);
        if disagrees && let Some(ways) = &self.ways {
            ways.reject_relay(
                t!("配对的不是这台（重新 fibo remote join）").to_owned(),
                relay_was_only_identity,
            );
            if let Some(mut child) = crate::sync::lock(&self.children[slot(Via::Relay)]).take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
    /// Where the way `via` listens here.
    fn listen(&self, via: Via) -> PathBuf {
        match self.ways {
            Some(_) => beside(&self.local, via),
            None => self.local.clone(),
        }
    }
}
/// Every forward this app keeps, found by the folder its socket is in.
static FORWARDS: Mutex<Vec<Arc<Forward>>> = Mutex::new(Vec::new());
const BACKOFF_MAX: Duration = Duration::from_secs(30);
const SSH_ABOUT_WAIT: Duration = Duration::from_secs(20);
const STARTUP_WAIT: Duration = Duration::from_secs(20);

/// The machine a host runs on, as this app reaches it: this one, or another through its
/// forward. Cheap to clone; ask it rather than assuming the machine is this one.
#[derive(Clone, Default)]
pub struct Host(Option<Arc<Forward>>);

impl Host {
    /// The host behind `socket` (a `workbench.sock`, or a folder holding one).
    pub fn of(socket: &Path) -> Host {
        let local = match socket.file_name().is_some_and(|n| n == "workbench.sock") {
            true => socket.to_owned(),
            false => socket.join("workbench.sock"),
        };
        let forwards = crate::sync::lock(&FORWARDS);
        Host(forwards.iter().find(|f| f.local == local).cloned())
    }
    /// Another machine's: its folders, files, shell and Agents are there, not here.
    pub fn attached(&self) -> bool {
        self.0.is_some()
    }
    /// Open only this forward and queue its first Workspace alongside Hello.
    /// A cancelled attempt cannot connect to a replacement
    /// listening at the same path, even if it was between opening and reading workspaces.
    pub fn workspace_connection(&self, attempt: &Attempt) -> io::Result<local::Stream> {
        let forward = self
            .0
            .as_ref()
            .ok_or_else(|| io::Error::other("not attached"))?;
        let check_registered = || -> io::Result<()> {
            let registered = crate::sync::lock(&FORWARDS);
            attempt.check()?;
            if forward.stopped.load(Ordering::Acquire)
                || !registered.iter().any(|f| Arc::ptr_eq(f, forward))
            {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "attachment replaced",
                ));
            }
            Ok(())
        };
        check_registered()?;
        // Connect outside `FORWARDS` so a slow local socket never stalls other lookups,
        // then re-verify ownership before sending any protocol bytes.
        let mut stream = local::Stream::connect(&forward.local)?;
        check_registered()?;
        use fibo_core::protocol::{CONTROL, Request, send, send_client_hello};
        let wait = Some(Duration::from_secs(10));
        stream.set_read_timeout(wait)?;
        stream.set_write_timeout(wait)?;
        send_client_hello(&mut stream)?;
        send(&mut stream, CONTROL, &Request::Workspace)?;
        routes::read_greeting(&mut stream)?;
        Ok(stream)
    }
    /// What this app calls that machine: 本机, or the name it was written down by.
    pub fn name(&self) -> String {
        match &self.0 {
            Some(f) => f.spec.host.clone(),
            None => t!("本机").to_owned(),
        }
    }
    /// `$HOME` on that machine: the folders this app offers there start from it.
    pub fn home(&self) -> Option<String> {
        match &self.0 {
            Some(f) => f.info().as_ref().map(|info| info.home.clone()),
            None => fibo_platform::dirs::home_str(),
        }
    }
    /// What a new terminal there starts: its login shell.
    /// That machine's id and name as its host gives them; None for this machine.
    pub fn machine(&self) -> Option<(String, String)> {
        self.0
            .as_ref()?
            .info()
            .as_ref()
            .map(|info| info.machine.clone())
    }
    pub fn shell(&self) -> String {
        match &self.0 {
            Some(f) => f
                .info()
                .as_ref()
                .map(|info| info.shell.clone())
                .filter(|shell| !shell.is_empty())
                .unwrap_or_else(fibo_platform::shell::interactive),
            None => fibo_platform::shell::interactive(),
        }
    }
    /// `fibo` there as its terminals reach it: the path written down for it, else the name
    /// on their PATH. None for this machine, which finds its own.
    pub fn program(&self) -> Option<String> {
        let f = self.0.as_ref()?;
        Some(
            f.spec
                .path
                .clone()
                .unwrap_or_else(|| fibo_core::cli_entry::NAME.to_owned()),
        )
    }
    /// `fibo <args>` run there over ssh; None for this machine, which runs its own.
    pub fn run(&self, args: &[&str]) -> Option<io::Result<std::process::Output>> {
        let f = self.0.as_ref()?;
        if (f.spec.via == Via::Relay && f.ways.is_none())
            || f.ways
                .as_ref()
                .is_some_and(|ways| ways.is_stopped() || crate::sync::lock(&f.remote).is_empty())
        {
            return Some(Err(io::Error::other(t!(
                "{host} 经中继连着，这里不能在那台上运行命令；到那台电脑上操作，或改用 ssh 连它",
                host = &f.spec.host
            ))));
        }
        let script = match pinned_command(f, args) {
            Ok(script) => script,
            Err(error) => return Some(Err(error)),
        };
        if let Err(error) = f.spec.validate_host() {
            return Some(Err(error));
        }
        let argv = f.spec.ssh(&script);
        let mut command = Command::new(&argv[0]);
        command.args(&argv[1..]).stdin(Stdio::null());
        fibo_platform::process::no_console(&mut command);
        Some(command.output())
    }
}

fn pinned_command(forward: &Forward, args: &[&str]) -> io::Result<String> {
    use fibo_platform::shell::quote_posix;
    let problem = t!("SSH 无法确认是原来的机器，请重新打开这台机器");
    let info = forward.info();
    let expected = info
        .as_ref()
        .map(|info| info.machine.0.as_str())
        .filter(|id| !id.is_empty())
        .ok_or_else(|| io::Error::other(problem))?;
    let expected = quote_posix(expected);
    drop(info);
    let identity =
        PathBuf::from(crate::sync::lock(&forward.remote).as_str()).with_file_name("machine-id");
    let identity = quote_posix(&identity.to_string_lossy());
    let problem = quote_posix(problem);
    let quoted: Vec<String> = args.iter().map(|arg| quote_posix(arg)).collect();
    // This check and the command use the same SSH connection. The alias could
    // point elsewhere even while the previously admitted forward still works.
    Ok(format!(
        "[ \"$(cat {identity} 2>/dev/null)\" = {expected} ] || {{ printf '%s\\n' {problem} >&2; exit 1; }}; {}; exec \"$p\" {}",
        forward.spec.find_program(),
        quoted.join(" ")
    ))
}

/// One attempt to reach a machine with the current settings.
#[derive(Default)]
pub struct Attempt(AtomicBool);

impl Attempt {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn check(&self) -> io::Result<()> {
        if self.0.load(Ordering::Acquire) {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "attachment cancelled",
            ))
        } else {
            Ok(())
        }
    }
}

/// Asks `host` where its host listens, starts the forward to `root` and keeps it up.
pub fn start(host: &str, root: &Path, attempt: &Attempt) -> io::Result<Host> {
    attempt.check()?;
    let local = root.join("workbench.sock");
    let existing = Host::of(&local).0;
    if let Some(forward) = existing {
        ensure_forward(&forward, attempt)?;
        return Ok(Host(Some(forward)));
    }
    let (forward, relay) = prepare(host, local, attempt)?;
    let kept = register(&forward, root, attempt, relay)?;
    if let Err(e) = ensure_forward(&kept, attempt) {
        let removed = if Arc::ptr_eq(&kept, &forward) {
            let mut forwards = crate::sync::lock(&FORWARDS);
            let mut removed = None;
            forwards.retain(|f| {
                if !Arc::ptr_eq(f, &forward) {
                    return true;
                }
                f.stopped.store(true, Ordering::Release);
                removed = Some(f.clone());
                false
            });
            removed
        } else {
            None
        };
        if let Some(removed) = removed {
            stop_forward(&removed);
        }
        return Err(e);
    }
    Ok(Host(Some(kept)))
}

type About = std::sync::mpsc::Receiver<io::Result<Answer>>;

fn ask_in_background(forward: &Arc<Forward>, via: Via) -> About {
    let (tx, rx) = std::sync::mpsc::channel();
    let forward = forward.clone();
    std::thread::spawn(move || {
        let _ = tx.send(forward.ask(via));
    });
    rx
}

fn receive_about(rx: About, attempt: &Attempt, until: Option<Instant>) -> io::Result<Answer> {
    loop {
        attempt.check()?;
        let poll = Duration::from_millis(100);
        let wait = until.map_or(poll, |until| {
            until.saturating_duration_since(Instant::now()).min(poll)
        });
        match rx.recv_timeout(wait) {
            Ok(answer) => return answer,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                if until.is_none_or(|until| Instant::now() < until) => {}
            Err(e) => return Err(io::Error::other(e)),
        }
    }
}

/// Ask both together. Establish SSH's identity before the relay can serve a workspace.
fn prepare_both(forward: &Arc<Forward>, attempt: &Attempt) -> io::Result<Option<About>> {
    let ssh_until = Instant::now() + SSH_ABOUT_WAIT;
    prepare_from_answers(
        forward,
        attempt,
        ask_in_background(forward, Via::Ssh),
        ask_in_background(forward, Via::Relay),
        ssh_until,
    )
}

fn prepare_from_answers(
    forward: &Forward,
    attempt: &Attempt,
    ssh: About,
    relay: About,
    ssh_until: Instant,
) -> io::Result<Option<About>> {
    match receive_about(ssh, attempt, Some(ssh_until)) {
        Ok(answer) => {
            forward.learn(Via::Ssh, answer)?;
            Ok(Some(relay))
        }
        Err(ssh) => {
            attempt.check()?;
            // The relay command gives each configured endpoint its own timeout.
            // Wait for that whole discovery while still honoring settings changes.
            receive_about(relay, attempt, None)
                .and_then(|answer| forward.learn(Via::Relay, answer))
                .map(|()| {
                    forward
                        .ways
                        .as_ref()
                        .unwrap()
                        .failed(Via::Ssh, ssh.to_string());
                    None
                })
                .map_err(|relay| io::Error::other(format!("{ssh}; {relay}")))
        }
    }
}

/// Serialize socket ownership with `forget`. The caller cancels the attempt before forgetting
/// the machine, so an outdated discovery can never bind a socket for its replacement.
fn register(
    forward: &Arc<Forward>,
    root: &Path,
    attempt: &Attempt,
    relay: Option<About>,
) -> io::Result<Arc<Forward>> {
    let mut forwards = crate::sync::lock(&FORWARDS);
    attempt.check()?;
    if let Some(kept) = forwards.iter().find(|f| f.local == forward.local) {
        return Ok(kept.clone());
    }
    launch(forward, root, relay)?;
    forwards.push(forward.clone());
    Ok(forward.clone())
}

/// Clears what was left at `root` and starts keeping `forward`'s ways up.
fn launch(forward: &Arc<Forward>, root: &Path, relay: Option<About>) -> io::Result<()> {
    fibo_platform::fs::create_private_dir(root)?;
    routes::clear_socket_names(&forward.local, forward.ways.is_some())?;
    routes::clear_socket_names(&supervisor::ssh_pending(&forward.local), false)?;
    if let Some(ways) = &forward.ways {
        let stopped = {
            let forward = forward.clone();
            Arc::new(move || forward.stopped.load(Ordering::Acquire))
        };
        routes::split(ways.clone(), forward.local.clone(), true, stopped.clone())?;
        let kept = forward.clone();
        std::thread::spawn(move || supervise(&kept, Via::Ssh, None));
        let kept = forward.clone();
        std::thread::spawn(move || supervise(&kept, Via::Relay, relay));
        let (ways, local, host) = (
            ways.clone(),
            forward.local.clone(),
            forward.spec.host.clone(),
        );
        std::thread::spawn(move || routes::time_ways(&ways, &local, true, &host, &*stopped));
    } else {
        let kept = forward.clone();
        std::thread::spawn(move || supervise(&kept, kept.spec.via, None));
    }
    Ok(())
}

/// The ways to `host` as this window takes them now; None while it is not reached.
pub fn route(host: &str) -> Option<Route> {
    let forwards = crate::sync::lock(&FORWARDS);
    let f = forwards.iter().find(|f| f.spec.host == host)?;
    match &f.ways {
        Some(ways) => ways.route(true),
        None => Some(Route {
            via: f.spec.via,
            other: (f.spec.auto && f.spec.via == Via::Ssh)
                .then(|| (Via::Relay, Err(t!("没配对").to_owned()))),
        }),
    }
}

/// Waits until the forwarded socket answers; what `spawn_host` does for an attached host.
pub fn ensure(root: &Path) -> io::Result<()> {
    let host = Host::of(root);
    let forward = host
        .0
        .as_ref()
        .ok_or_else(|| io::Error::other("not attached"))?;
    ensure_forward(forward, &Attempt::default())
}

fn ensure_forward(forward: &Forward, attempt: &Attempt) -> io::Result<()> {
    let until = Instant::now() + STARTUP_WAIT;
    if let Some(ways) = &forward.ways {
        if ways.wait_ready(until) {
            return attempt.check();
        }
        if ways.is_stopped() && ways.relay_rejected() {
            return Err(io::Error::other(t!(
                "配对的不是这台（重新 fibo remote join）"
            )));
        }
    } else {
        while Instant::now() < until {
            attempt.check()?;
            if forward.stopped.load(Ordering::Acquire) {
                break;
            }
            if local::Stream::connect(&forward.local).is_ok() {
                return Ok(());
            }
            if let Some(error) = crate::sync::lock(&forward.ssh_problem).as_ref() {
                return Err(io::Error::other(error.clone()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    attempt.check()?;
    Err(io::Error::other(match forward.spec.via {
        Via::Ssh => t!(
            "连不上 {host} 上的 Fibo：ssh 转发没有在 20 秒内接通",
            host = &forward.spec.host
        ),
        Via::Relay => t!(
            "连不上 {host} 上的 Fibo：中继转发没有在 20 秒内接通",
            host = &forward.spec.host
        ),
    }))
}

/// 在新窗口打开: this app again, attached to `host`; one already open for it comes forward
/// instead (its own instance lock).
pub fn open_window(host: &str) -> io::Result<()> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["--attach", host])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    fibo_platform::process::detach(&mut command);
    command.spawn().map(drop)
}

/// Ends only the local forward; the other machine's host keeps running.
fn stop_forward(forward: &Forward) {
    forward.stopped.store(true, Ordering::Release);
    crate::sync::lock(&forward.launch).take();
    if let Some(ways) = &forward.ways {
        ways.stop();
    }
    for child in &forward.children {
        if let Some(mut child) = crate::sync::lock(child).take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    if forward.ways.is_some() {
        routes::wake(&forward.local);
    }
    let _ = routes::clear_socket_names(&supervisor::ssh_pending(&forward.local), false);
    paths::clear_embedded(&forward.local, forward.ways.is_some());
}
pub fn forget(host: &str) {
    let removed: Vec<Arc<Forward>> = {
        let mut forwards = crate::sync::lock(&FORWARDS);
        let mut removed = Vec::new();
        forwards.retain(|f| {
            if f.spec.host != host {
                return true;
            }
            f.stopped.store(true, Ordering::Release);
            removed.push(f.clone());
            false
        });
        removed
    };
    if removed.is_empty() {
        return;
    }
    for forward in &removed {
        if let Some(ways) = &forward.ways {
            ways.stop();
        }
    }
    // `forget` is called from the UI thread when reloading machines; kill and reap
    // child processes outside `FORWARDS` on a background thread so the UI never blocks.
    std::thread::spawn(move || {
        for forward in removed {
            stop_forward(&forward);
        }
    });
}
/// Ends every forward as the app quits.
pub fn stop() {
    let removed: Vec<Arc<Forward>> = {
        let mut forwards = crate::sync::lock(&FORWARDS);
        for forward in forwards.iter() {
            forward.stopped.store(true, Ordering::Release);
        }
        forwards.drain(..).collect()
    };
    for forward in removed {
        stop_forward(&forward);
    }
}

fn remote_socket(spec: &Spec) -> io::Result<Answer> {
    spec.validate_host()?;
    let script = format!(
        "{}; s=$({{ \"$p\" socket 2>/dev/null || for d in fibo-workbench mooring-workbench keepline-workbench; \
         do [ -d \"$HOME/.local/share/$d\" ] && {{ echo \"$HOME/.local/share/$d/workbench.sock\"; break; }}; done; }}); \
         echo \"$s\"; echo \"$HOME\"; echo \"${{SHELL:-/bin/sh}}\"; d=$(dirname \"$s\"); \
         echo \"$(cat \"$d/machine-id\" 2>/dev/null)\"; n=$(cat \"$d/machine-name\" 2>/dev/null); \
         echo \"${{n:-$(hostname)}}\"",
        spec.find_program()
    );
    let argv = spec.ssh(&script);
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]).stdin(Stdio::null());
    fibo_platform::process::takes_term(&mut command);
    fibo_platform::process::no_console(&mut command);
    let out = command.output()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut lines = text.lines().map(str::trim);
    let (path, home) = (
        lines.next().unwrap_or_default(),
        lines.next().unwrap_or_default(),
    );
    // The script answers `${SHELL:-/bin/sh}`, so an empty line is a broken answer.
    let shell = lines.next().unwrap_or_default();
    let machine = (
        lines.next().unwrap_or_default().to_owned(),
        lines.next().unwrap_or_default().to_owned(),
    );
    if ![path, home, shell].iter().all(|l| l.starts_with('/')) {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(io::Error::other(t!(
            "在 {host} 上找不到 Fibo 的后台：{why}",
            host = &spec.host,
            why
        )));
    }
    Ok((
        path.to_owned(),
        home.to_owned(),
        shell.to_owned(),
        machine,
        None,
    ))
}

/// What `fibo remote dial --about` says of a machine paired through the relay: as
/// [`remote_socket`] answers, with no socket path there, since the relay reaches it.
fn relay_about(spec: &Spec) -> io::Result<Answer> {
    let mut command = Command::new(crate::lifecycle::host_program()?);
    command
        .args(["remote", "dial", "--machine", &spec.host, "--about"])
        .stdin(Stdio::null());
    fibo_platform::process::no_console(&mut command);
    let out = command.output()?;
    #[derive(serde::Deserialize)]
    struct About {
        home: String,
        shell: String,
        machine: String,
        name: String,
        preferred_relay: Option<u64>,
    }
    match serde_json::from_slice::<About>(&out.stdout) {
        Ok(a) if out.status.success() => Ok((
            String::new(),
            a.home,
            a.shell,
            (a.machine, a.name),
            a.preferred_relay,
        )),
        _ => {
            let why = String::from_utf8_lossy(&out.stderr);
            let why = why.trim().trim_start_matches("fibo: ");
            Err(io::Error::other(t!(
                "经中继连不上 {host}：{why}",
                host = &spec.host,
                why
            )))
        }
    }
}

/// The first forward's running `ssh -L`, for the evidence that drops it and sees it back.
#[cfg(feature = "visual-test")]
pub fn visual_link_pid() -> Option<u32> {
    let forwards = crate::sync::lock(&FORWARDS);
    let first = forwards.first()?;
    crate::sync::lock(&first.children[slot(first.spec.via)])
        .as_ref()
        .map(Child::id)
}
/// Ends that `ssh -L` as a dropped network would; its supervisor starts another.
#[cfg(feature = "visual-test")]
pub fn visual_drop_link() {
    let forwards = crate::sync::lock(&FORWARDS);
    if let Some(forward) = forwards.first()
        && let Some(child) = crate::sync::lock(&forward.children[slot(forward.spec.via)]).as_mut()
    {
        let _ = child.kill();
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod lock_and_shell_tests {
    use super::*;

    #[test]
    fn attached_shell_falls_back_safely_before_info_is_learned() {
        let forward = Arc::new(Forward::new(
            Spec::new("unlearned-host".into()),
            PathBuf::from("/unused/workbench.sock"),
            false,
        ));
        let host = Host(Some(forward.clone()));
        assert_eq!(host.shell(), fibo_platform::shell::interactive());
        forward
            .learn(
                Via::Ssh,
                (
                    "/r/workbench.sock".into(),
                    "/home/u".into(),
                    "/bin/zsh".into(),
                    ("m1".into(), "m1".into()),
                    None,
                ),
            )
            .unwrap();
        assert_eq!(host.shell(), "/bin/zsh");
    }

    #[test]
    fn forget_detaches_and_marks_stopped_immediately_without_holding_forwards() {
        let name = format!("forget-test-{}", std::process::id());
        let forward = Arc::new(Forward::new(
            Spec::new(name.clone()),
            PathBuf::from(format!("/unused/{name}/workbench.sock")),
            false,
        ));
        FORWARDS.lock().unwrap().push(forward.clone());
        forget(&name);
        assert!(forward.stopped.load(Ordering::Acquire));
        assert!(
            !FORWARDS
                .lock()
                .unwrap()
                .iter()
                .any(|f| Arc::ptr_eq(f, &forward))
        );
    }
}
