//! Asking another machine on a link this window keeps open to it, this machine on a new one:
//! a socket here costs nothing to open, and through the relay a new link is a new session.
use super::Host;
use fibo_core::delivery::{Settled, deliver_with_hello};
use fibo_core::protocol::{Reply, Request, rpc};
use std::io;
use std::path::Path;
use std::time::Duration;

/// `deliver_with_hello`, whichever machine is behind `socket`.
pub fn deliver<'a>(
    socket: &Path,
    request: &Request,
    patience: Duration,
    envelope: impl FnMut(String) -> &'a Request,
) -> Settled {
    match Host::of(socket).0 {
        Some(far) => far.links.deliver(request, patience, envelope),
        None => deliver_with_hello(socket, request, patience, envelope),
    }
}

/// `rpc` for something asked over and over.
pub fn ask(socket: &Path, request: &Request) -> io::Result<Reply> {
    match Host::of(socket).0 {
        Some(far) => (far.links)
            .deliver(request, Duration::ZERO, |_| request)
            .into_result(),
        None => rpc(socket, request),
    }
}

/// Runs `with` while `socket` counts as another machine's.
#[cfg(test)]
pub fn as_far<T>(socket: &Path, with: impl FnOnce() -> T) -> T {
    use super::{FORWARDS, Forward};
    let spec = crate::machines::Spec::new("far".into());
    let forward = std::sync::Arc::new(Forward::new(spec, socket.to_owned(), false));
    crate::sync::lock(&FORWARDS).push(forward.clone());
    let out = with();
    crate::sync::lock(&FORWARDS).retain(|f| !std::sync::Arc::ptr_eq(f, &forward));
    out
}

#[cfg(test)]
mod tests {
    use crate::host::{brief::Understood, feed::Feed};
    use fibo_core::protocol::{CONTROL, MAJOR, Reply, Request, receive, send};
    use fibo_platform::local::Listener;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    /// A host that counts the links opened to it.
    fn host(name: &str) -> (PathBuf, Arc<AtomicUsize>) {
        let dir = std::env::temp_dir().join(format!("fibo-kept-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("workbench.sock");
        let _ = std::fs::remove_file(&socket);
        let listener = Listener::bind(&socket).unwrap();
        let opened = Arc::new(AtomicUsize::new(0));
        let count = opened.clone();
        std::thread::spawn(move || {
            while let Ok(mut stream) = listener.accept() {
                let link = count.fetch_add(1, SeqCst);
                std::thread::spawn(move || {
                    let _: Request = receive(&mut stream).unwrap();
                    let hello = Reply::Hello {
                        major: MAJOR,
                        instance: "there".into(),
                        build: Default::default(),
                    };
                    send(&mut stream, CONTROL, &hello).unwrap();
                    while let Ok(request) = receive::<Request>(&mut stream) {
                        let reply = match request {
                            Request::WatchRecognition => continue,
                            Request::TerminalCwd { .. } => Reply::Cwd("/there".into()),
                            Request::TurnChanges { .. } | Request::TurnFile { .. } => {
                                Reply::Text(link.to_string())
                            }
                            _ => Reply::Workspace(Default::default()),
                        };
                        send(&mut stream, CONTROL, &reply).unwrap();
                    }
                });
            }
        });
        (socket, opened)
    }
    /// What following a busy host does: refreshes, and a pane asking where its program is.
    fn follow(socket: &std::path::Path) {
        let feed = Feed::of(socket, Some("there"));
        for _ in 0..5 {
            let got = feed.workspace(Understood::default(), None).unwrap();
            assert!(matches!(got, Reply::Workspace(_)));
            let ask = Request::TerminalCwd { id: "t".into() };
            let cwd = super::ask(socket, &ask).unwrap();
            assert!(matches!(cwd, Reply::Cwd(c) if c == "/there"));
        }
    }

    #[test]
    fn the_turn_summary_and_its_file_use_the_same_remote_store_link() {
        let (far, _) = host("turn");
        super::as_far(&far, || {
            let (tx, _rx) = futures::channel::mpsc::unbounded();
            let store = crate::host::store::Store::new(far.clone(), tx);
            let link = |request| {
                let Reply::Text(id) = futures::executor::block_on(store.send(request)).unwrap()
                else {
                    panic!("expected the test host's connection id");
                };
                id
            };
            let summary = link(Request::TurnChanges {
                session: "s".into(),
            });
            let file = link(Request::TurnFile {
                session: "s".into(),
                log: 1,
                path: "file".into(),
                lines: vec![1],
            });
            assert_eq!(summary, file);
        });
    }

    /// 12-24: each refresh of the other Mac was a new relay session, 10 to 40 a minute.
    #[test]
    fn following_another_machine_keeps_one_link_and_this_one_is_asked_as_before() {
        let (far, opened) = host("far");
        super::as_far(&far, || follow(&far));
        assert_eq!(opened.load(SeqCst), 1);

        let (here, opened) = host("here");
        follow(&here);
        assert_eq!(opened.load(SeqCst), 10);
    }
}
