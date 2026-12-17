//! One UI process per user. The lock lives independently of the daemon/runtime.
use fibo_platform::local;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use std::{
    fs::{File, TryLockError},
    io,
    path::{Path, PathBuf},
    time::Duration,
};

/// Another machine's host, reached through a forward (`attach::Host`), is never started,
/// stopped or replaced from here, and a build that differs from this app's is not stale:
/// replacing it would hand its terminals to a host on this machine, or stop whatever local
/// process has its pid.
fn attached_at(root: &Path) -> bool {
    crate::attach::Host::of(root).attached()
}
fn refuse_attached(attached: bool) -> io::Result<()> {
    match attached {
        true => Err(io::Error::other(t!("挂接的后台不由这个窗口启动或停止"))),
        false => Ok(()),
    }
}
/// A host running other code than this app is stale, unless this window is attached to
/// it: then it is another machine's, and replacing it is that machine's to do.
fn treated_stale(stale: bool, attached: bool) -> bool {
    stale && !attached
}

pub struct Instance {
    _lock: File,
    socket: PathBuf,
}
pub enum Admission {
    Primary(Instance, UnboundedReceiver<()>),
    Forwarded,
}
impl Instance {
    pub fn acquire(directory: &Path) -> io::Result<Admission> {
        fibo_platform::fs::create_private_dir(directory)?;
        let lock = fibo_platform::fs::lock_file(&directory.join("client.lock"))?;
        let socket = directory.join("client.sock");
        // The lock is released by the OS even on a crash; the socket is only a wakeup channel.
        match lock.try_lock() {
            Ok(()) => (),
            Err(TryLockError::Error(error)) => return Err(error),
            Err(TryLockError::WouldBlock) => {
                for _ in 0..40 {
                    if local::Stream::connect(&socket).is_ok() {
                        return Ok(Admission::Forwarded);
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                return Err(io::Error::other(t!("已有 Fibo 客户端，但无法唤醒其窗口")));
            }
        }
        match std::fs::remove_file(&socket) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        let listener = local::Listener::bind(&socket)?;
        let (tx, rx) = unbounded();
        std::thread::spawn(move || {
            loop {
                match listener.accept() {
                    Ok(_) => {
                        if tx.unbounded_send(()).is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        log::warn!("client wakeup listener: {error}");
                        break;
                    }
                }
            }
        });
        Ok(Admission::Primary(
            Self {
                _lock: lock,
                socket,
            },
            rx,
        ))
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
    }
}

pub const OLD_BACKEND: &str = tk!("后台版本过旧，需要重启后台（会中断正在运行的终端）");
pub const RESET_NOTICE: &str = tk!(
    "此版本不迁移旧库。切换到新库后，旧空间、待办、标签布局、终端记录、Agent 会话归属和结局不会保留。原始 CLI 日志文件不会删除。请先处理运行中的终端，再手动备份旧库并切换；本窗口不会重启后台或删除数据。"
);

/// Keep the instance with the build from a single Hello. A socket path and even a
/// process id can be reused while the user considers a restart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunningHost {
    instance: String,
    pub build: fibo_core::protocol::Build,
}

impl RunningHost {
    fn require_same(&self, current: &Self) -> io::Result<()> {
        if self.instance.is_empty()
            || self.build.pid == 0
            || self.instance != current.instance
            || self.build.pid != current.build.pid
        {
            return Err(host_changed());
        }
        Ok(())
    }
}

fn host_changed() -> io::Error {
    io::Error::other(t!("无法确认原后台身份，重启已中止。请重新打开窗口核对后台"))
}

/// The running host when it runs other code than this app's own; set on connect.
static STALE_HOST: std::sync::Mutex<Option<RunningHost>> = std::sync::Mutex::new(None);
pub fn stale_target() -> Option<RunningHost> {
    STALE_HOST.lock().ok()?.clone()
}
pub fn stale_host() -> bool {
    STALE_HOST.lock().is_ok_and(|host| host.is_some())
}
/// What to tell a starting terminal past its built-in scheme: an older host reads only
/// that, and neither a built-in nor such a host needs more.
pub fn host_colors() -> Option<fibo_core::terminal::TermColors> {
    let term = crate::ui::theme::Theme::term();
    (fibo_core::terminal::Scheme::of(&term).is_none() && !stale_host()).then_some(term)
}
/// What tells a running terminal's host about the colors.
pub fn scheme_request() -> fibo_core::protocol::Request {
    match host_colors() {
        Some(colors) => fibo_core::protocol::Request::Colors(colors),
        None => fibo_core::protocol::Request::Scheme(crate::ui::theme::Theme::scheme()),
    }
}
fn set_stale_host(host: Option<RunningHost>) {
    if let Ok(mut stale) = STALE_HOST.lock() {
        *stale = host;
    }
}
pub fn forget_stale_host() {
    set_stale_host(None);
}

/// A host of this app's own build that was started some other way than by a window
/// (`fibo_core::launch`), with what starting it again from here would fix.
static MISPLACED_HOST: std::sync::Mutex<
    Option<(RunningHost, Vec<fibo_core::launch::LaunchIssue>)>,
> = std::sync::Mutex::new(None);
pub fn misplaced_host() -> Option<(RunningHost, Vec<fibo_core::launch::LaunchIssue>)> {
    MISPLACED_HOST.lock().ok()?.clone()
}
/// What is off about how this window was started; nothing in a scripted run, whose
/// harness starts it however a test machine can.
pub fn window_launch() -> &'static [fibo_core::launch::LaunchIssue] {
    static WINDOW: std::sync::LazyLock<Vec<fibo_core::launch::LaunchIssue>> =
        std::sync::LazyLock::new(|| match scripted() {
            true => vec![],
            false => fibo_core::launch::of_window(),
        });
    &WINDOW
}
fn scripted() -> bool {
    std::env::args().any(|a| a == "--visual-evidence")
}
/// Only a host that hands its terminals over is offered: restarting it ends none.
fn set_misplaced_host(host: &RunningHost, stale: bool, attached: bool) {
    let build = &host.build;
    let fixed = fibo_core::launch::fixed_by_restart(&build.launch, window_launch());
    let misplaced = !stale && !attached && !scripted() && build.handoff && !fixed.is_empty();
    if let Ok(mut slot) = MISPLACED_HOST.lock() {
        *slot = misplaced.then(|| (host.clone(), fixed));
    }
}
#[cfg(feature = "visual-test")]
pub fn visual_stale_host() -> RunningHost {
    let host = RunningHost::default();
    set_stale_host(Some(host.clone()));
    host
}

/// The host program, which ships beside this one.
pub fn host_program() -> io::Result<PathBuf> {
    let name = format!("fibo{}", std::env::consts::EXE_SUFFIX);
    Ok(std::env::current_exe()?.with_file_name(name))
}

/// Stops the host serving `root` and waits until its socket stops answering; the
/// next start runs this app's host. Its terminals end with it.
pub fn stop_host(root: &Path, host: &RunningHost) -> io::Result<()> {
    refuse_attached(attached_at(root))?;
    let socket = root.join("workbench.sock");
    // Read the birth time before checking the live instance, so a PID reused
    // after the greeting cannot become the target of either signal.
    let started = fibo_platform::inspect::started_micros(host.build.pid);
    stop_selected(
        host,
        started,
        || hello_host(&socket),
        |pid, birth, force| {
            if force {
                fibo_platform::process::kill_if_started(pid, birth)
            } else {
                fibo_platform::process::terminate_if_started(pid, birth)
            }
        },
    )
}

fn stop_selected(
    host: &RunningHost,
    started: Option<u64>,
    mut current: impl FnMut() -> io::Result<Option<RunningHost>>,
    mut signal: impl FnMut(u32, u64, bool) -> io::Result<bool>,
) -> io::Result<()> {
    let mut serving = || -> io::Result<bool> {
        let Some(now) = current()? else {
            return Ok(false);
        };
        host.require_same(&now)?;
        Ok(true)
    };
    if !serving()? {
        return Ok(());
    }
    let started = started.ok_or_else(host_changed)?;
    for (force, seconds) in [(false, 5), (true, 2)] {
        if !signal(host.build.pid, started, force)? {
            return Err(host_changed());
        }
        let until = std::time::Instant::now() + Duration::from_secs(seconds);
        loop {
            std::thread::sleep(Duration::from_millis(100));
            if !serving()? {
                return Ok(());
            }
            if std::time::Instant::now() >= until {
                break;
            }
        }
    }
    Err(io::Error::other(t!("后台没有在 7 秒内退出")))
}

/// Starts this app's own host for `root` and waits until it serves. When replacing
/// a selected host, take its running terminals over before that host exits.
pub fn spawn_host(root: &Path, replacing: Option<&RunningHost>) -> io::Result<()> {
    let takeover = replacing.is_some();
    // An attached host is not started from here: what is started is the link to it.
    let attached = attached_at(root);
    if takeover {
        refuse_attached(attached)?;
    }
    if attached {
        return crate::attach::ensure(root);
    }
    if !root.exists() {
        fibo_platform::fs::create_private_dir(root)?;
    }
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("host.log"))?;
    let socket = root.join("workbench.sock");
    let daemon = host_program()?;
    let replacement = if let Some(previous) = replacing {
        let digest = fibo_core::protocol::Build::digest(&daemon)
            .ok_or_else(|| io::Error::other(t!("无法核对新后台程序，请检查安装包后重试")))?;
        Some((&previous.instance, digest))
    } else {
        None
    };
    let mut command = std::process::Command::new(daemon);
    command
        .args(["serve", "--runtime"])
        .arg(root)
        .args(replacing.map(|host| format!("--takeover={}", host.instance)))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(log);
    fibo_platform::process::detach(&mut command);
    let mut child = command.spawn()?;
    // 20 s either way: the first start of a freshly downloaded app waits on macOS checking
    // the host binary before it runs, and a busy machine adds to it; 5 s showed a stranger
    // 「后台启动超时」 on their first launch while the host came up a moment later.
    let until = std::time::Instant::now() + Duration::from_secs(20);
    let result = loop {
        // A misplaced host can be restarted with the exact same binary. Only the
        // new child can confirm that its inherited terminals are ready.
        let serving = if let Some((previous, digest)) = &replacement {
            replacement_ready(&socket, previous, child.id(), digest)
        } else {
            fibo_core::protocol::rpc(&socket, &fibo_core::protocol::Request::Workspace).is_ok()
        };
        if serving {
            break Ok(());
        }
        if let Some(status) = child.try_wait()? {
            return Err(io::Error::other(if let Some(previous) = replacing {
                if let Ok(Some(current)) = hello_host(&socket) {
                    previous.require_same(&current)?;
                }
                t!(
                    "新后台退出了（{status}），无法确认终端交接结果。请查看后台日志",
                    status
                )
            } else {
                t!("后台启动后退出了（{status}），详情见后台日志", status)
            }));
        }
        if std::time::Instant::now() >= until {
            break Err(io::Error::other(if takeover {
                t!("终端交接还未确认，新后台可能仍在恢复。请稍后重试或查看后台日志")
            } else {
                t!("后台启动超时，详情见后台日志")
            }));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    // Past ACK this child may own the only PTY descriptors. Let it finish recovery
    // even if the window stopped waiting, and reap it when it eventually exits.
    std::thread::spawn(move || {
        if let Err(e) = child.wait() {
            log::warn!("host wait: {e}");
        }
    });
    result
}

fn replacement_ready(socket: &Path, previous: &str, child: u32, digest: &str) -> bool {
    hello_host(socket).ok().flatten().is_some_and(|host| {
        host.build.pid == child
            && host.build.digest == digest
            && !host.instance.is_empty()
            && host.instance != previous
    })
}

/// The host offered for replacement, captured before a confirmation or an async job.
pub fn restart_target() -> Option<RunningHost> {
    stale_target().or_else(|| misplaced_host().map(|(host, _)| host))
}
/// Replaces the stale host, then opens this app again once this process has quit; the
/// new process connects to the current host. A host that can hand over keeps every
/// terminal running; an older one is stopped and the new process starts a fresh host.
pub fn restart_host(root: &Path, host: &RunningHost) -> io::Result<()> {
    if host.build.handoff {
        spawn_host(root, Some(host))?;
    } else {
        stop_host(root, host)?;
    }
    fibo_platform::process::start_after_exit(
        std::process::id(),
        &std::env::current_exe()?,
        std::env::args_os().skip(1),
    )
}

pub fn connected_host(socket: &Path) -> io::Result<bool> {
    let Some(host) = hello_host(socket)? else {
        return Ok(false);
    };
    // An already running host keeps serving the code it started with, however
    // often its binary is rebuilt; fixes then look like they never landed.
    let sibling = host_program()?;
    let attached = socket.parent().is_some_and(attached_at);
    let stale = treated_stale(host.build.stale(&sibling), attached);
    if !attached {
        set_misplaced_host(&host, stale, false);
        set_stale_host(stale.then_some(host));
    }
    Ok(true)
}

/// A probe must not change the restart target the window already selected.
fn hello_host(socket: &Path) -> io::Result<Option<RunningHost>> {
    use fibo_core::protocol::*;
    let mut stream = match local::Stream::connect(socket) {
        Ok(s) => s,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    send(&mut stream, CONTROL, &Request::Hello { major: MAJOR })?;
    match receive::<Reply>(&mut stream)? {
        Reply::Hello {
            major: MAJOR,
            build,
            instance,
        } => Ok(Some(RunningHost { instance, build })),
        Reply::Error(message) if message.starts_with("protocol major ") => {
            let major = message
                .split_whitespace()
                .nth(2)
                .and_then(|s| s.parse::<u32>().ok());
            if major.is_some_and(|v| v < MAJOR) {
                let notice = if major == Some(1) {
                    fibo_core::i18n::text(RESET_NOTICE)
                } else {
                    t!(
                        "空间、待办和会话结局沿用现有对象表，不作迁移；重启会中断正在运行的终端。这个后台太旧，这里重启不了它：先处理好正在运行的终端，再在活动监视器里结束 fibo 进程（或重启电脑），然后点「重试」。"
                    )
                };
                let old = fibo_core::i18n::text(OLD_BACKEND);
                Err(io::Error::other(format!("{old}\n\n{notice}")))
            } else {
                Err(io::Error::other(t!(
                    "后台协议不匹配：{message}。后台未被重启。",
                    message
                )))
            }
        }
        other => Err(io::Error::other(t!(
            "无法连接后台：{other}。后台未被重启。",
            other = format!("{other:?}")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_forwards_and_lock_is_reusable() {
        use futures::StreamExt;
        let dir = std::env::temp_dir().join(format!("kl-instance-{}", std::process::id()));
        let Admission::Primary(owner, mut events) = Instance::acquire(&dir).unwrap() else {
            panic!()
        };
        assert!(matches!(
            Instance::acquire(&dir).unwrap(),
            Admission::Forwarded
        ));
        assert_eq!(futures::executor::block_on(events.next()), Some(()));
        drop(owner);
        assert!(matches!(
            Instance::acquire(&dir).unwrap(),
            Admission::Primary(..)
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_takeover_waits_for_the_spawned_process_even_on_the_same_build() {
        use fibo_core::protocol::*;
        let path = std::env::temp_dir().join(format!("kl-replace-{}.sock", std::process::id()));
        let listener = local::Listener::bind(&path).unwrap();
        let peer = std::thread::spawn(move || {
            for (instance, pid, digest) in [
                ("old", 11, "installed"),
                ("other", 12, "installed"),
                ("old", 13, "installed"),
                ("", 13, "installed"),
                ("new", 13, "different"),
                ("new", 13, "installed"),
            ] {
                let mut stream = listener.accept().unwrap();
                assert!(matches!(
                    receive::<Request>(&mut stream).unwrap(),
                    Request::Hello { major: MAJOR }
                ));
                send(
                    &mut stream,
                    CONTROL,
                    &Reply::Hello {
                        major: MAJOR,
                        instance: instance.into(),
                        build: Build {
                            pid,
                            digest: digest.into(),
                            ..Default::default()
                        },
                    },
                )
                .unwrap();
            }
        });
        let observed: [bool; 6] =
            std::array::from_fn(|_| replacement_ready(&path, "old", 13, "installed"));
        peer.join().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(observed, [false, false, false, false, false, true]);
    }

    fn at(instance: &str, pid: u32) -> RunningHost {
        RunningHost {
            instance: instance.into(),
            build: fibo_core::protocol::Build {
                pid,
                ..Default::default()
            },
        }
    }

    #[test]
    fn a_restart_never_signals_a_replacement_or_an_unverified_pid() {
        let target = at("original", 101);
        for (observed, birth) in [
            (at("replacement", 102), Some(17)),
            (at("replacement", 101), Some(17)),
            (at("original", 102), Some(17)),
            (target.clone(), None),
        ] {
            let error = stop_selected(
                &target,
                birth,
                || Ok(Some(observed.clone())),
                |_, _, _| panic!("signaled before confirming the selected host"),
            )
            .unwrap_err();
            assert!(error.to_string().contains("原后台"));
        }
        for legacy in [at("", 101), at("old", 0)] {
            assert!(legacy.require_same(&legacy).is_err());
        }
        let error = stop_selected(
            &target,
            Some(17),
            || Err(io::Error::other("handshake failed")),
            |_, _, _| panic!("a failed read authorized a signal"),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "handshake failed");
    }

    #[test]
    fn waiting_for_exit_never_forces_a_new_host_at_the_same_socket() {
        let target = at("original", 101);
        for (after, stopped) in [(Some(at("new", 101)), false), (None, true)] {
            let mut greetings = [Some(target.clone()), after].into_iter();
            let mut signals = vec![];
            let result = stop_selected(
                &target,
                Some(17),
                || Ok(greetings.next().unwrap()),
                |pid, birth, force| {
                    signals.push((pid, birth, force));
                    Ok(true)
                },
            );
            assert_eq!(result.is_ok(), stopped);
            assert_eq!(signals, [(101, 17, false)]);
        }
        let lost = stop_selected(
            &target,
            Some(17),
            || Ok(Some(target.clone())),
            |_, _, _| Ok(false),
        );
        assert!(lost.unwrap_err().to_string().contains("原后台"));
    }

    #[test]
    fn old_hosts_are_reported_by_one_handshake_without_mutation() {
        use fibo_core::protocol::*;
        for major in [1, 2] {
            let path = std::env::temp_dir()
                .join(format!("kl-old-host-{}-{major}.sock", std::process::id()));
            let listener = local::Listener::bind(&path).unwrap();
            let peer = std::thread::spawn(move || {
                let mut s = listener.accept().unwrap();
                assert!(matches!(
                    receive::<Request>(&mut s).unwrap(),
                    Request::Hello { major: MAJOR }
                ));
                send(
                    &mut s,
                    CONTROL,
                    &Reply::Error(format!("protocol major {major} required")),
                )
                .unwrap();
            });
            let error = connected_host(&path).unwrap_err().to_string();
            assert!(error.contains(OLD_BACKEND));
            if major == 1 {
                assert!(error.contains("结局不会保留"));
            } else {
                assert!(error.contains("沿用现有对象表"));
            }
            peer.join().unwrap();
            std::fs::remove_file(path).unwrap();
        }
    }
}

#[cfg(test)]
mod attach_tests {
    use super::*;

    #[test]
    fn an_attached_host_is_never_stopped_started_or_stale() {
        assert!(refuse_attached(true).is_err());
        assert!(refuse_attached(false).is_ok());
        assert!(
            !treated_stale(true, true),
            "another machine's host would be replaced"
        );
        assert!(treated_stale(true, false));
        assert!(!treated_stale(false, false));
    }
}
