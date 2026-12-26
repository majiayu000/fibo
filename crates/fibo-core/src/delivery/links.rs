//! The links a window keeps to another machine's host between reads. Each read used to open
//! its own. Through the relay that is a whole session there (TLS, handshake, about a
//! second), so a window following a busy machine connected and left it 10 to 40 times a
//! minute, and spent the wait of every refresh on it (12-24).
use super::{ATTEMPT_TIMEOUT, Settled, deliver_keeping};
use crate::protocol::{CONTROL, Reply, Request, receive_reply, send};
use fibo_platform::local::Stream;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// A refresh and a pane asking for its folder overlap now and then.
const KEPT: usize = 2;
/// How long a kept link may stay silent before a new one is tried: a link whose machine slept
/// or whose network changed may never say it is gone.
const SILENT: Duration = Duration::from_secs(4);

/// Idle links to the host at one socket, each past its greeting.
pub struct Links {
    socket: PathBuf,
    idle: Mutex<Vec<Link>>,
}
/// One of them, and the host instance that greeted it.
pub(super) struct Link {
    pub stream: Stream,
    pub instance: String,
}

/// Changes nothing, so a try that may have arrived can be made again on another link.
pub(super) fn read_timeout(request: &Request) -> Option<Duration> {
    match request {
        Request::Brief(_, inner) | Request::BriefAll(_, inner) => read_timeout(inner),
        Request::Workspace
        | Request::TerminalCwd { .. }
        | Request::GitBranches { .. }
        | Request::Quotas => Some(SILENT),
        // Searching logs and inspecting a worktree can be slow on a healthy link.
        // Keep the full one-shot RPC budget for these user actions.
        Request::ListDirs { .. }
        | Request::SearchMessages { .. }
        | Request::ReadSearchMessage { .. }
        | Request::GitChanges { .. }
        | Request::GitReview { .. }
        | Request::TurnChanges { .. }
        | Request::TurnFile { .. }
        | Request::WorktreeOptions { .. } => Some(ATTEMPT_TIMEOUT),
        _ => None,
    }
}

impl Links {
    pub fn new(socket: &Path) -> Self {
        Self {
            socket: socket.to_owned(),
            idle: Mutex::default(),
        }
    }
    /// `deliver_with_hello`, first on a kept link. `envelope` hears which host instance is on
    /// the link used, kept or new. Anything but a read opens its own, as before.
    pub fn deliver<'a>(
        &self,
        request: &Request,
        patience: Duration,
        mut envelope: impl FnMut(String) -> &'a Request,
    ) -> Settled {
        let Some(timeout) = read_timeout(request) else {
            return deliver_keeping(&self.socket, request, patience, envelope, None);
        };
        if let Some(mut link) = self.take() {
            // The host restarted, or the way there changed: whatever failed, a new link tells.
            match link.ask(envelope(link.instance.clone()), timeout) {
                Ok(Reply::Error(message)) => return Settled::Refused(message),
                Ok(reply) => {
                    self.keep(link);
                    return Settled::Confirmed(reply);
                }
                // A full-length timeout already cost the user one attempt. Do not
                // start another expensive scan just because this link was warm.
                Err(error)
                    if timeout == ATTEMPT_TIMEOUT
                        && matches!(
                            error.kind(),
                            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                        ) =>
                {
                    return Settled::Unknown { sent: true, error };
                }
                Err(e) => log::debug!("kept link to {}: {e}", self.socket.display()),
            }
        }
        deliver_keeping(&self.socket, request, patience, envelope, Some(self))
    }
    fn take(&self) -> Option<Link> {
        self.idle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop()
    }
    pub(super) fn keep(&self, link: Link) {
        let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        if idle.len() < KEPT {
            idle.push(link);
        }
    }
}

/// A private connection for one new pane, never returned to the shared read pool.
/// After placement the same stream switches to the terminal protocol.
pub struct LaunchLink(Links);

impl LaunchLink {
    pub fn new(socket: &Path) -> Self {
        Self(Links::new(socket))
    }

    pub fn deliver<'a>(
        &self,
        request: &Request,
        patience: Duration,
        mut envelope: impl FnMut(String) -> &'a Request,
    ) -> Settled {
        // The directory read goes alongside Hello. Only named, replayable writes
        // may follow it. A broken stream must never be reused for a later frame.
        let mut attempted = false;
        if super::resendable(request)
            && let Some(mut link) = self.0.take()
        {
            match link.ask(envelope(link.instance.clone()), super::ATTEMPT_TIMEOUT) {
                Ok(Reply::Error(message)) => return Settled::Refused(message),
                Ok(reply) => {
                    self.0.keep(link);
                    return Settled::Confirmed(reply);
                }
                Err(_) => attempted = true,
            }
        }
        let mut result =
            deliver_keeping(&self.0.socket, request, patience, envelope, Some(&self.0));
        if attempted && let Settled::Unknown { sent, .. } = &mut result {
            *sent = true;
        }
        result
    }

    pub fn into_stream(self) -> Option<(Stream, String)> {
        let link = self.0.take()?;
        // An attached, idle shell can stay silent indefinitely.
        link.stream.set_read_timeout(None).ok()?;
        Some((link.stream, link.instance))
    }
}

impl Link {
    fn ask(&mut self, request: &Request, timeout: Duration) -> std::io::Result<Reply> {
        self.stream.set_read_timeout(Some(timeout))?;
        self.stream.set_write_timeout(Some(timeout))?;
        send(&mut self.stream, CONTROL, request)?;
        receive_reply(&mut self.stream)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{MAJOR, MessagePosition, read_frame, receive};
    use fibo_platform::local::Listener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    /// A host that greets as `instance-<n>` for its nth link and answers `answers` requests on
    /// each before it hangs up; with `mute`, it then stays silent instead.
    struct Far {
        links: Links,
        opened: Arc<AtomicUsize>,
        asked: Arc<AtomicUsize>,
    }
    fn far(answers: usize, mute: bool) -> Far {
        let dir = std::env::temp_dir().join(format!("kl-lk-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let listener = Listener::bind(dir.join("s")).unwrap();
        let far = Far {
            links: Links::new(&dir.join("s")),
            opened: Arc::default(),
            asked: Arc::default(),
        };
        let (opened, asked) = (far.opened.clone(), far.asked.clone());
        std::thread::spawn(move || {
            while let Ok(mut stream) = listener.accept() {
                let nth = opened.fetch_add(1, SeqCst) + 1;
                let asked = asked.clone();
                std::thread::spawn(move || {
                    let _ = read_frame(&mut stream);
                    let hello = Reply::Hello {
                        major: MAJOR,
                        instance: format!("instance-{nth}"),
                        build: Default::default(),
                    };
                    let _ = send(&mut stream, CONTROL, &hello);
                    for _ in 0..answers {
                        if read_frame(&mut stream).is_err() {
                            return;
                        }
                        asked.fetch_add(1, SeqCst);
                        let _ = send(&mut stream, CONTROL, &Reply::Cwd("/there".into()));
                    }
                    while mute && read_frame(&mut stream).is_ok() {}
                });
            }
        });
        far
    }
    impl Far {
        /// Asks once; the instance on the link that answered.
        fn read(&self, request: &Request) -> String {
            let mut seen = String::new();
            let settled = self
                .links
                .deliver(request, Duration::from_secs(10), |instance| {
                    seen = instance;
                    request
                });
            assert!(
                matches!(&settled, Settled::Confirmed(Reply::Cwd(c)) if c == "/there"),
                "{settled:?}"
            );
            seen
        }
    }
    fn cwd() -> Request {
        Request::TerminalCwd { id: "t".into() }
    }

    #[test]
    fn reads_one_after_another_share_one_link() {
        let far = far(usize::MAX, false);
        for request in [cwd(), Request::Workspace, cwd(), Request::Workspace, cwd()] {
            assert_eq!(far.read(&request), "instance-1");
        }
        assert_eq!(far.opened.load(SeqCst), 1);
        assert_eq!(far.asked.load(SeqCst), 5);
    }

    #[test]
    fn browsing_another_machine_reuses_one_read_link_but_creating_a_folder_does_not() {
        let far = far(usize::MAX, false);
        let detail = [
            Request::ListDirs {
                path: "~".into(),
                query: "dev".into(),
            },
            Request::SearchMessages {
                query: "abc".into(),
                sessions: vec!["s".into()],
                before: None,
                redacted: false,
            },
            Request::ReadSearchMessage {
                position: MessagePosition {
                    at: 1,
                    session: "s".into(),
                    inode: 2,
                    offset: 3,
                    ordinal: 4,
                },
                generation: "g".into(),
            },
            Request::GitReview {
                terminal: "t".into(),
            },
            Request::GitChanges {
                terminal: "t".into(),
            },
            Request::TurnChanges {
                session: "s".into(),
            },
            Request::TurnFile {
                session: "s".into(),
                log: 1,
                path: "f".into(),
                lines: vec![1],
            },
            Request::WorktreeOptions {
                from: "/there".into(),
            },
        ];
        assert_eq!(far.read(&cwd()), "instance-1");
        for request in detail {
            assert_eq!(far.read(&request), "instance-1", "{request:?}");
        }
        assert_eq!(
            far.read(&Request::MakeDir {
                path: "~/dev".into()
            }),
            "instance-2"
        );
        assert_eq!(far.read(&cwd()), "instance-1");
        assert_eq!(far.opened.load(SeqCst), 2);
    }

    #[test]
    fn a_cold_directory_read_is_sent_before_the_hello_reply() {
        let dir = std::env::temp_dir().join(format!("fb-dir-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("s");
        let listener = Listener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            assert!(matches!(
                receive(&mut stream).unwrap(),
                Request::Hello { .. }
            ));
            assert!(
                matches!(receive(&mut stream).unwrap(), Request::ListDirs { path, query } if path == "~" && query == "dev")
            );
            let hello = Reply::Hello {
                major: MAJOR,
                instance: "far".into(),
                build: Default::default(),
            };
            send(&mut stream, CONTROL, &hello).unwrap();
            send(&mut stream, CONTROL, &Reply::Dirs(vec!["dev".into()])).unwrap();
        });
        let request = Request::ListDirs {
            path: "~".into(),
            query: "dev".into(),
        };
        let result = Links::new(&socket).deliver(&request, Duration::ZERO, |_| &request);
        server.join().unwrap();
        assert!(matches!(result, Settled::Confirmed(Reply::Dirs(dirs)) if dirs == ["dev"]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The host there restarted, or the window moved to the other way: the reader learns whose
    /// link the answer came on, or it would put a new host's change on an old one's workspace.
    #[test]
    fn a_link_that_closed_is_replaced_and_says_which_host_answered() {
        let far = far(2, false);
        assert_eq!(far.read(&cwd()), "instance-1");
        assert_eq!(far.read(&cwd()), "instance-1");
        assert_eq!(far.read(&cwd()), "instance-2");
        assert_eq!(far.read(&Request::Workspace), "instance-2");
        assert_eq!(far.opened.load(SeqCst), 2);
    }

    #[test]
    fn a_link_gone_silent_is_given_up_long_before_a_new_one_would_be() {
        let far = far(1, true);
        assert_eq!(far.read(&cwd()), "instance-1");
        let start = std::time::Instant::now();
        assert_eq!(far.read(&cwd()), "instance-2");
        assert!(start.elapsed() < SILENT + Duration::from_secs(3));
    }

    #[test]
    fn a_write_never_goes_on_a_kept_link() {
        let far = far(usize::MAX, false);
        far.read(&cwd());
        far.read(&Request::Stop { id: "t".into() });
        far.read(&cwd());
        assert_eq!(far.opened.load(SeqCst), 2, "the write opened its own");
    }
}
