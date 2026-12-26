//! One request's life on a client (the window, the `fibo` command): sent, then
//! confirmed, refused, or of unknown outcome. A named edit (`RequestId`) applies once
//! however often it is sent, and the reads change nothing, so a dropped link or a host
//! restarting is waited out by sending the same request again; only after the patience
//! runs out does the sender hear that the outcome is unknown, never nothing.
use crate::protocol::{CONTROL, MAJOR, receive, receive_reply, send, send_client_hello};
use crate::protocol::{Reply, Request};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

mod links;
pub use links::{LaunchLink, Links};

/// How long the window and the CLI keep resending before saying the outcome is unknown:
/// longer than a host takes to restart and hand its terminals over.
pub const PATIENCE: Duration = Duration::from_secs(10);
/// How long one try waits for the reply. Work a host does before it answers has to end well
/// within this, or the sender gives up on something that then happens anyway.
pub const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(10);

// One per request and gone once read: the size of a workspace reply costs nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum Settled {
    Confirmed(Reply),
    /// The host decided against it, for a reason that a resend gets again.
    Refused(String),
    /// No reply. `sent`: the request may have reached the host.
    Unknown {
        sent: bool,
        error: io::Error,
    },
}

impl Settled {
    /// What to tell the user when it did not go through.
    pub fn words(&self) -> Option<String> {
        match self {
            Self::Confirmed(_) => None,
            Self::Refused(e) => Some(e.clone()),
            Self::Unknown { sent: false, error } => {
                Some(t!("没发出去：后台没有响应（{error}）", error))
            }
            Self::Unknown { sent: true, error } => {
                Some(t!("不确定是否成功：等回复时断开了（{error}）", error))
            }
        }
    }
    pub fn into_result(self) -> io::Result<Reply> {
        match self {
            Self::Confirmed(reply) => Ok(reply),
            Self::Refused(e) => Err(io::Error::other(e)),
            Self::Unknown { error, .. } => Err(error),
        }
    }
}

impl crate::protocol::RequestId {
    /// A new id from this process: one client for the process's life, ids in order.
    pub fn fresh() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static CLIENT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            client: CLIENT
                .get_or_init(|| uuid::Uuid::new_v4().to_string())
                .clone(),
            id: NEXT.fetch_add(1, Ordering::Relaxed).to_string(),
        }
    }
}

fn host_changed() -> &'static str {
    t!("后台连接已更换，请重新打开后再试")
}
const HANDSHAKE: &str = "handshake: ";

/// Whether `Refused(why)` came before the request went out. When that was a resend, it says
/// nothing of the first try.
pub fn refused_before_sending(why: &str) -> bool {
    why == host_changed() || why.starts_with(HANDSHAKE)
}

/// Safe to send again after it may have arrived: a named edit, a launch (its id makes
/// it once), or one that only reads.
pub fn resendable(request: &Request) -> bool {
    match request {
        Request::Edit { request, .. }
        | Request::DecideOutcome { request, .. }
        | Request::DecideRunOutcome { request, .. }
        | Request::AddFolderSpace { request, .. } => request.is_some(),
        Request::Brief(_, request) | Request::BriefAll(_, request) => resendable(request),
        Request::Launch { .. }
        | Request::LaunchTab { .. }
        | Request::OpenTerminal { .. }
        | Request::StartManager { .. }
        | Request::Once { .. }
        | Request::Workspace
        | Request::RecognitionStatus
        | Request::AgentCommands
        | Request::AgentChoices
        | Request::AgentCommand { .. }
        | Request::Quotas
        | Request::Plugins
        | Request::ReloadPlugins => true,
        _ => false,
    }
}

/// The step `attempt` names when it could not reach the host's socket.
const CONNECT: &str = "connect";

/// Whether `error` is `attempt` finding nothing listening: no socket file, or one no host
/// answers on. Another missing file (a path the user typed) is not this.
pub fn host_absent(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    ) && error.to_string().starts_with(&format!("RPC {CONNECT}: "))
}

/// One try. The error keeps its kind and says at which step it failed.
pub fn attempt(socket: &Path, request: &Request) -> Settled {
    attempt_with_timeout(socket, request, ATTEMPT_TIMEOUT)
}

/// A single attempt whose caller manages the wait between named receipt checks.
pub fn attempt_with_timeout(socket: &Path, request: &Request, timeout: Duration) -> Settled {
    attempt_with_hello(socket, timeout, None, |_| Some(request), None)
}

/// A decision based on a particular host's data must not follow a reused socket.
/// Read Hello on the very connection that will carry the request.
pub fn attempt_on(socket: &Path, instance: &str, request: &Request) -> Settled {
    let same = |current| (!instance.is_empty() && current == instance).then_some(request);
    attempt_with_hello(socket, ATTEMPT_TIMEOUT, None, same, None)
}

fn attempt_with_hello<'a>(
    socket: &Path,
    timeout: Duration,
    opening: Option<&Request>,
    request: impl FnOnce(String) -> Option<&'a Request>,
    keep: Option<&Links>,
) -> Settled {
    let stage = |name, e: io::Error| io::Error::new(e.kind(), format!("RPC {name}: {e}"));
    let unsent = |name, e| Settled::Unknown {
        sent: false,
        error: stage(name, e),
    };
    let mut stream = match fibo_platform::local::Stream::connect(socket) {
        Ok(s) => s,
        Err(e) => return unsent(CONNECT, e),
    };
    let timeouts = stream
        .set_read_timeout(Some(timeout))
        .and_then(|()| stream.set_write_timeout(Some(timeout)));
    if let Err(e) = timeouts {
        return unsent(CONNECT, e);
    }
    if let Err(e) = send_client_hello(&mut stream) {
        return unsent("send hello", e);
    }
    let send_failed = |e| Settled::Unknown {
        sent: true,
        error: stage("send request", e),
    };
    if let Some(read) = opening
        && let Err(error) = send(&mut stream, CONTROL, read)
    {
        return send_failed(error);
    }
    let mut greeted = String::new();
    let request = match receive::<Reply>(&mut stream) {
        Ok(Reply::Hello {
            major: MAJOR,
            instance,
            ..
        }) => {
            greeted.clone_from(&instance);
            match request(instance) {
                Some(request) => request,
                None => return Settled::Refused(host_changed().into()),
            }
        }
        Ok(reply) => return Settled::Refused(format!("{HANDSHAKE}{reply:?}")),
        Err(e) => {
            return Settled::Unknown {
                sent: opening.is_some(),
                error: stage("receive hello", e),
            };
        }
    };
    if opening.is_none()
        && let Err(error) = send(&mut stream, CONTROL, request)
    {
        return send_failed(error);
    }
    match receive_reply(&mut stream) {
        Ok(Reply::Error(message)) => Settled::Refused(message),
        Ok(reply) => {
            if let Some(links) = keep {
                links.keep(links::Link {
                    stream,
                    instance: greeted,
                });
            }
            Settled::Confirmed(reply)
        }
        Err(e) => Settled::Unknown {
            sent: true,
            error: stage("receive reply", e),
        },
    }
}

/// Tries until it is settled, resending while that is safe and `patience` lasts.
pub fn deliver(socket: &Path, request: &Request, patience: Duration) -> Settled {
    deliver_with_hello(socket, request, patience, |_| request)
}

/// Choose a write's envelope after seeing the host instance. A workspace read can go
/// with Hello: the caller still observes the instance before applying any delta.
pub fn deliver_with_hello<'a>(
    socket: &Path,
    request: &Request,
    patience: Duration,
    envelope: impl FnMut(String) -> &'a Request,
) -> Settled {
    deliver_keeping(socket, request, patience, envelope, None, None)
}

/// The same, leaving the link that confirmed it to `keep`.
fn deliver_keeping<'a>(
    socket: &Path,
    request: &Request,
    patience: Duration,
    mut envelope: impl FnMut(String) -> &'a Request,
    keep: Option<&Links>,
    owner: Option<&str>,
) -> Settled {
    let opening = match request {
        // An Agent launch and its preparations must wait for this link's Hello.
        _ if owner.is_some() => None,
        // These reads need no information from Hello to form the request.
        _ if keep.is_some() && links::read_timeout(request).is_some() => Some(request),
        Request::Workspace | Request::TerminalCwd { .. } => Some(request),
        Request::Brief(_, inner) | Request::BriefAll(_, inner)
            if matches!(**inner, Request::Workspace) =>
        {
            Some(request)
        }
        _ => None,
    };
    // The Host can expire a receipt while the client is suspended. Count the
    // same wall time and keep the last delivery error if the clock went back.
    let start = SystemTime::now();
    let in_time = |delay| {
        start
            .elapsed()
            .is_ok_and(|age| age.saturating_add(delay) <= patience)
    };
    let mut wait = Duration::from_millis(100);
    let mut ever_sent = false;
    loop {
        let sent = |id: String| {
            owner
                .is_none_or(|expected| !expected.is_empty() && id == expected)
                .then(|| envelope(id))
        };
        let mut settled = attempt_with_hello(socket, ATTEMPT_TIMEOUT, opening, sent, keep);
        if let Settled::Unknown { sent, .. } = &mut settled {
            ever_sent |= *sent;
            *sent = ever_sent;
        }
        let again = match &settled {
            Settled::Unknown { sent, .. } => !sent || resendable(request),
            _ => false,
        };
        if !again || !in_time(wait) {
            return settled;
        }
        std::thread::sleep(wait);
        if !in_time(Duration::ZERO) {
            return settled;
        }
        wait = (wait * 2).min(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Edit;
    use crate::protocol::{RequestId, read_frame};
    use fibo_platform::local;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    #[test]
    fn only_a_missing_host_counts_as_absent() {
        let nowhere = std::env::temp_dir().join(format!("kl-dl-{}", uuid::Uuid::new_v4().simple()));
        let Settled::Unknown { sent, error } = attempt(&nowhere.join("s"), &Request::Workspace)
        else {
            panic!("no host, yet settled");
        };
        assert!(!sent);
        assert!(host_absent(&error), "{error}");
        // A file the user named that is not there is some other NotFound.
        assert!(!host_absent(&io::Error::from(io::ErrorKind::NotFound)));
        assert!(!host_absent(&io::Error::new(
            io::ErrorKind::TimedOut,
            "RPC connect: timed out"
        )));
    }

    /// A host that answers the handshake, reads the request, then does `then`.
    fn host(then: fn(&mut fibo_platform::local::Stream)) -> (std::path::PathBuf, Arc<AtomicUsize>) {
        let dir = std::env::temp_dir().join(format!("kl-dl-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("s");
        let listener = local::Listener::bind(&socket).unwrap();
        let tries = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&tries);
        std::thread::spawn(move || {
            while let Ok(mut stream) = listener.accept() {
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = read_frame(&mut stream);
                let hello = Reply::Hello {
                    major: MAJOR,
                    instance: String::new(),
                    build: Default::default(),
                };
                let _ = send(&mut stream, CONTROL, &hello);
                let _ = read_frame(&mut stream);
                then(&mut stream);
            }
        });
        (socket, tries)
    }
    fn named() -> Request {
        Request::Edit {
            request: Some(RequestId::fresh()),
            edit: Edit::CloseTab {
                id: "t".into(),
                expect: None,
            },
        }
    }
    const SHORT: Duration = Duration::from_millis(700);

    #[test]
    fn no_host_is_waited_out_then_reported_as_not_sent() {
        let socket = std::env::temp_dir().join("kl-dl-missing/s");
        let start = Instant::now();
        let settled = deliver(&socket, &named(), SHORT);
        assert!(start.elapsed() >= Duration::from_millis(300));
        assert!(matches!(settled, Settled::Unknown { sent: false, .. }));
        assert!(settled.words().unwrap().starts_with("没发出去"));
    }

    #[test]
    fn a_hang_up_after_sending_is_resent_only_when_that_is_safe() {
        let (socket, tries) = host(|_| ());
        let settled = deliver(&socket, &named(), SHORT);
        assert!(matches!(settled, Settled::Unknown { sent: true, .. }));
        assert!(settled.words().unwrap().starts_with("不确定是否成功"));
        assert!(tries.load(Ordering::SeqCst) > 1);
        // Unnamed, it may already have happened: sent once, then reported.
        let (socket, tries) = host(|_| ());
        let stop = Request::Stop { id: "t".into() };
        assert!(matches!(
            deliver(&socket, &stop, SHORT),
            Settled::Unknown { sent: true, .. }
        ));
        assert_eq!(tries.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn only_a_named_outcome_decision_can_retry_after_a_lost_receipt() {
        use crate::model::{Outcome, SeenSession};
        let decide = |request| Request::DecideOutcome {
            edit: Edit::SetOutcome {
                id: "session".into(),
                outcome: Outcome::Completed,
                seen: Some(SeenSession {
                    outcome: Outcome::Open,
                    turn: "turn".into(),
                }),
            },
            version: "shown".into(),
            request,
        };
        for (request, retry) in [(None, false), (Some(RequestId::fresh()), true)] {
            let (socket, tries) = host(|_| ());
            let settled = deliver(&socket, &decide(request), SHORT);
            assert!(matches!(settled, Settled::Unknown { sent: true, .. }));
            assert_eq!(tries.load(Ordering::SeqCst) > 1, retry);
        }
    }

    #[test]
    fn a_reused_socket_never_receives_the_old_windows_decision() {
        let root = std::env::temp_dir().join(format!("fb-pin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let socket = root.join("s");
        let listener = local::Listener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            for same in [false, true] {
                let mut stream = listener.accept().unwrap();
                receive::<Request>(&mut stream).unwrap();
                send(
                    &mut stream,
                    CONTROL,
                    &Reply::Hello {
                        major: MAJOR,
                        instance: "current".into(),
                        build: Default::default(),
                    },
                )
                .unwrap();
                let message = receive::<Request>(&mut stream);
                if same {
                    assert!(matches!(message.unwrap(), Request::ReloadPlugins));
                    send(&mut stream, CONTROL, &Reply::Ok).unwrap();
                } else {
                    assert!(message.is_err());
                }
            }
        });
        let call = |id| attempt_on(&socket, id, &Request::ReloadPlugins);
        assert!(matches!(call("previous"), Settled::Refused(e) if refused_before_sending(&e)));
        assert!(matches!(call("current"), Settled::Confirmed(Reply::Ok)));
        server.join().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_lost_agent_receipt_stays_unknown_and_never_follows_a_replacement() {
        for prepared in [false, true] {
            let root = std::env::temp_dir().join(format!("fb-pin-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&root).unwrap();
            let socket = root.join("s");
            let listener = local::Listener::bind(&socket).unwrap();
            let server = std::thread::spawn(move || {
                for instance in ["chosen", "replacement"] {
                    let mut stream = listener.accept().unwrap();
                    receive::<Request>(&mut stream).unwrap();
                    let hello = Reply::Hello {
                        major: MAJOR,
                        instance: instance.into(),
                        build: Default::default(),
                    };
                    send(&mut stream, CONTROL, &hello).unwrap();
                    if instance == "replacement" {
                        assert!(receive::<Request>(&mut stream).is_err());
                        return;
                    }
                    if prepared {
                        assert!(matches!(
                            receive(&mut stream),
                            Ok(Request::TerminalCwd { .. })
                        ));
                        send(&mut stream, CONTROL, &Reply::Cwd("/there".into())).unwrap();
                    }
                    // The original host applied the edit, but lost the receipt.
                    assert!(matches!(receive(&mut stream), Ok(Request::Edit { .. })));
                }
            });
            let link = LaunchLink::pinned(&socket, "chosen".into());
            if prepared {
                let cwd = Request::TerminalCwd { id: "pane".into() };
                assert!(matches!(
                    link.deliver(&cwd, Duration::ZERO, |_| &cwd),
                    Settled::Confirmed(_)
                ));
            }
            let place = named();
            let result = link.deliver(&place, PATIENCE, |_| &place);
            server.join().unwrap();
            std::fs::remove_dir_all(root).unwrap();
            assert!(
                matches!(&result, Settled::Unknown { sent: true, error } if error.kind() == io::ErrorKind::Interrupted),
                "{result:?}"
            );
        }
    }

    #[test]
    fn a_received_request_stays_unknown_after_the_host_disappears() {
        let root = std::env::temp_dir().join(format!("kl-dl-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let socket = root.join("s");
        let listener = local::Listener::bind(&socket).unwrap();
        let gone = socket.clone();
        let server = std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap();
            receive::<Request>(&mut stream).unwrap();
            send(
                &mut stream,
                CONTROL,
                &Reply::Hello {
                    major: MAJOR,
                    instance: String::new(),
                    build: Default::default(),
                },
            )
            .unwrap();
            assert!(matches!(
                receive::<Request>(&mut stream).unwrap(),
                Request::Edit { .. }
            ));
            drop(listener);
            std::fs::remove_file(gone).unwrap();
            // The request arrived, but its receipt and the next connection are lost.
        });
        let settled = deliver(&socket, &named(), SHORT);
        server.join().unwrap();
        assert!(
            matches!(settled, Settled::Unknown { sent: true, .. }),
            "{settled:?}"
        );
        assert!(settled.words().unwrap().starts_with("不确定是否成功"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_refusal_and_a_confirmation_end_it_at_once() {
        let (socket, tries) = host(|s| {
            let _ = send(s, CONTROL, &Reply::Error("标签不存在".into()));
        });
        let settled = deliver(&socket, &named(), SHORT);
        assert_eq!(settled.words().as_deref(), Some("标签不存在"));
        assert!(!refused_before_sending("标签不存在"));
        assert_eq!(tries.load(Ordering::SeqCst), 1);
        let (socket, tries) = host(|s| {
            let _ = send(s, CONTROL, &Reply::Ok);
        });
        assert!(matches!(
            deliver(&socket, &named(), SHORT),
            Settled::Confirmed(Reply::Ok)
        ));
        assert_eq!(tries.load(Ordering::SeqCst), 1);
    }
}
