//! One private Hello ahead of the next tab or split on the visible remote machine.
//! Only the receiver lives on the forward. Dropping it retires even an in-flight Hello.
use super::{Forward, Host, local, routes};
use crate::sync::lock;
use fibo_core::delivery::LaunchLink;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

pub(super) struct Spare {
    instance: String,
    pending: Receiver<local::Stream>,
}

impl Spare {
    fn start(forward: &Forward, instance: &str) -> Self {
        let (send, pending) = mpsc::channel();
        let socket = forward.local.clone();
        let expected = instance.to_owned();
        let _ = std::thread::Builder::new()
            .name("launch-hello".into())
            .spawn(move || {
                if let Ok(mut stream) = local::Stream::connect(socket)
                    && routes::greet(&mut stream, Duration::from_secs(4))
                        .is_ok_and(|id| id == expected)
                {
                    let _ = send.send(stream);
                }
            });
        Self {
            instance: instance.to_owned(),
            pending,
        }
    }
}

/// Called on visibility and status changes. A failed attempt stays failed until
/// a launch or a new connection, even when the status feed is busy.
pub fn prepare_launch(socket: &Path, instance: Option<&str>) {
    let Some(forward) = Host::of(socket).0 else {
        return;
    };
    let mut slot = lock(&forward.launch);
    match instance {
        Some(id) if !id.is_empty() && !forward.stopped.load(Ordering::Acquire) => {
            if slot.as_ref().is_none_or(|spare| spare.instance != id) {
                *slot = Some(Spare::start(&forward, id));
            }
        }
        _ => *slot = None,
    }
}

/// Never wait behind a greeting or borrow a shared read link. A spare has no
/// outstanding request, so readability already means EOF or a protocol error.
pub fn launch_link(socket: &Path) -> LaunchLink {
    let cold = || LaunchLink::new(socket);
    let Some(forward) = Host::of(socket).0 else {
        return cold();
    };
    let mut slot = lock(&forward.launch);
    let Some(spare) = slot.as_ref() else {
        return cold();
    };
    if forward.stopped.load(Ordering::Acquire) {
        return cold();
    }
    let answer = spare.pending.try_recv();
    if matches!(answer, Err(TryRecvError::Empty)) {
        return cold();
    }
    let instance = spare.instance.clone();
    *slot = Some(Spare::start(&forward, &instance));
    drop(slot);
    match answer {
        Ok(stream) if matches!(stream.wait_readable(Duration::ZERO), Ok(false)) => {
            LaunchLink::greeted(socket, stream, instance)
        }
        _ => cold(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::protocol::{CONTROL, MAJOR, Reply, Request, receive, send};

    fn with_forward(name: &str, test: impl FnOnce(&Forward)) {
        let dir = std::env::temp_dir().join(format!("fibo-warm-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("workbench.sock");
        super::super::as_far(&socket, || test(&Host::of(&socket).0.unwrap()));
        let _ = std::fs::remove_file(socket);
        let _ = std::fs::remove_dir(dir);
    }

    fn pending(forward: &Forward) -> mpsc::Sender<local::Stream> {
        let (send, pending) = mpsc::channel();
        *lock(&forward.launch) = Some(Spare {
            instance: "there".into(),
            pending,
        });
        send
    }

    #[test]
    fn launch_never_waits_for_hello_and_consuming_a_spare_starts_another() {
        with_forward("take", |forward| {
            let socket = &forward.local;
            let listener = local::Listener::bind(socket).unwrap();
            let ready = pending(forward);
            prepare_launch(socket, Some("there"));
            assert!(launch_link(socket).into_stream().is_none());
            let (stream, _peer) = local::Stream::pair().unwrap();
            ready.send(stream).unwrap();
            assert_eq!(launch_link(socket).into_stream().unwrap().1, "there");
            let host = std::thread::spawn(move || {
                let mut stream = listener.accept().unwrap();
                let hello: Request = receive(&mut stream).unwrap();
                assert!(matches!(hello, Request::Hello { major: MAJOR }));
                send(
                    &mut stream,
                    CONTROL,
                    &Reply::Hello {
                        major: MAJOR,
                        instance: "there".into(),
                        build: Default::default(),
                    },
                )
                .unwrap();
                stream
            });
            let slot = lock(&forward.launch);
            let stream = slot
                .as_ref()
                .unwrap()
                .pending
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            let _peer = host.join().unwrap();
            assert!(stream.is_open());
        });
    }

    #[test]
    fn a_hidden_or_replaced_host_cannot_return_its_old_spare() {
        with_forward("hide", |forward| {
            let socket = &forward.local;
            let old = pending(forward);
            prepare_launch(socket, Some("other"));
            let (stream, peer) = local::Stream::pair().unwrap();
            assert!(old.send(stream).is_err());
            assert!(!peer.is_open());

            let (stream, peer) = local::Stream::pair().unwrap();
            pending(forward).send(stream).unwrap();
            prepare_launch(socket, None);
            assert!(!peer.is_open());
            assert!(lock(&forward.launch).is_none());
            assert!(launch_link(socket).into_stream().is_none());
        });
    }

    #[test]
    fn a_closed_route_is_not_handed_to_a_launch() {
        with_forward("gone", |forward| {
            let (stream, peer) = local::Stream::pair().unwrap();
            drop(peer);
            pending(forward).send(stream).unwrap();
            assert!(launch_link(&forward.local).into_stream().is_none());
        });
    }
}
