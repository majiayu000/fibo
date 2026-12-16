use std::any::Any;
use std::io;
use std::sync::{Mutex, MutexGuard};

/// A thread that panicked while holding the state does not take the host down with it
/// (plan.md principle 4): the lock is cleared and the state served as the panic left it.
#[track_caller]
pub(super) fn lock<T: Any>(m: &Mutex<T>) -> io::Result<MutexGuard<'_, T>> {
    let (at, asked) = (std::panic::Location::caller(), std::time::Instant::now());
    let held = m.lock();
    super::slow::lock_wait(asked.elapsed(), at);
    Ok(held.unwrap_or_else(|poisoned| {
        log::error!("state lock poisoned by a panicked thread; clearing it and serving on");
        let mut guard = poisoned.into_inner();
        // The same helper serves terminal and queue locks. Only a panic under this
        // host's workspace lock is evidence about this host's workspace state.
        if let Some(host) = (&mut *guard as &mut dyn Any)
            .downcast_mut::<super::Host>()
            .filter(|host| !host.recognition.host_state_interrupted)
        {
            host.recognition.host_state_interrupted = true;
            if let Err(error) = host.publish_status() {
                log::warn!("could not publish host state warning: {error}");
            }
        }
        m.clear_poison();
        guard
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_under_the_lock_leaves_it_usable() {
        let m = Mutex::new(1);
        let _ = std::panic::catch_unwind(|| {
            let _held = m.lock().unwrap();
            panic!("handler bug");
        });
        assert!(m.is_poisoned());
        *lock(&m).unwrap() += 1;
        assert!(!m.is_poisoned());
        assert_eq!(*lock(&m).unwrap(), 2);
    }

    #[test]
    fn a_window_sees_interrupted_host_state_without_a_workspace_change() {
        use crate::host::*;
        use fibo_platform::local;

        let (host, root) = crate::host::tests::fixture();
        let shared = Arc::new(Mutex::new(host));
        let (server, mut window) = local::Stream::pair().unwrap();
        window
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let listener = Arc::clone(&shared);
        let worker = thread::spawn(move || client::serve_client(server, listener, 17));
        send_client_hello(&mut window).unwrap();
        assert!(matches!(receive(&mut window).unwrap(), Reply::Hello { .. }));
        send(&mut window, CONTROL, &Request::WatchRecognition).unwrap();
        let read = |window: &mut local::Stream| match receive(window).unwrap() {
            Reply::Recognition(status) => status,
            other => panic!("expected recognition status, got {other:?}"),
        };
        let before = read(&mut window);
        assert!(!before.host_state_interrupted);

        let broken = Arc::clone(&shared);
        let panicked = thread::spawn(move || {
            let _held = broken.lock().unwrap();
            panic!("fixture handler panicked");
        });
        assert!(panicked.join().is_err());
        {
            let host = lock(&shared).unwrap();
            assert!(host.recognition.host_state_interrupted);
        }
        assert!(!shared.is_poisoned());
        let warning = read(&mut window);
        assert!(warning.host_state_interrupted);
        assert_eq!(warning.workspace_revision, before.workspace_revision);
        assert_eq!(warning.phase, before.phase);
        assert!(warning.workspace_write_error.is_none());

        // One good write proves persistence works, not that a panicked handler
        // completed. The existing commit keeps its usual revision and notification.
        {
            let mut host = lock(&shared).unwrap();
            let next = host.workspace.clone();
            host.commit(next).unwrap();
        }
        let written = read(&mut window);
        assert_eq!(written.workspace_revision, before.workspace_revision + 1);
        assert!(written.host_state_interrupted);
        assert!(written.workspace_write_error.is_none());
        drop(window);
        let _ = worker.join().unwrap();
        drop(shared);
        fs::remove_dir_all(root).unwrap();
    }
}
