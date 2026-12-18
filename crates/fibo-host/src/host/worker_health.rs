//! Each independent loop owns its streak. Only the second failure and the first
//! subsequent success need a status publication. Keep the host alive only while
//! publishing; some workers sleep until their next event or until the host exits.
use super::*;

pub(super) struct WorkerHealth {
    host: std::sync::Weak<Mutex<Host>>,
    source: HostWorker,
    failures: u8,
}

impl WorkerHealth {
    pub(super) fn new(shared: &Shared, source: HostWorker) -> Self {
        Self {
            host: Arc::downgrade(shared),
            source,
            failures: 0,
        }
    }

    /// Observe an attempt outside the host lock. The caller still handles the
    /// original error and decides when another attempt can be made.
    pub(super) fn observe<T>(&mut self, result: io::Result<T>) -> io::Result<T> {
        if result.is_ok() {
            self.recovered();
        } else {
            self.failed();
        }
        result
    }

    pub(super) fn recovered(&mut self) {
        self.update(0);
    }

    pub(super) fn failed(&mut self) {
        self.update(self.failures.saturating_add(1));
    }

    /// A listener that could not even start has no next attempt.
    pub(super) fn stopped(&mut self) {
        self.update(2);
    }

    fn update(&mut self, failures: u8) {
        let was_failing = self.failures >= 2;
        self.failures = failures;
        let failing = failures >= 2;
        if failing == was_failing {
            return;
        }
        let Some(shared) = self.host.upgrade() else {
            return;
        };
        let Ok(mut host) = lock(&shared) else {
            return;
        };
        let workers = &mut host.recognition.failed_workers;
        let changed = if failing {
            workers.insert(self.source)
        } else {
            workers.remove(&self.source)
        };
        if changed {
            if let Err(error) = host.publish_status() {
                log::warn!("could not publish worker health: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_platform::local;

    fn decoded((kind, bytes): Frame) -> (u8, RecognitionStatus) {
        let Reply::Recognition(mut frame) = serde_json::from_slice::<Reply>(&bytes).unwrap() else {
            panic!("expected a recognition frame")
        };
        // Process-wide counters race unrelated tests; this loop owns neither.
        frame.metrics.ps_spawns = 0;
        frame.metrics.lsof_spawns = 0;
        (kind, frame)
    }

    #[test]
    fn the_deadline_worker_reports_retries_and_clears_on_persistence() {
        let (mut host, root) = super::super::tests::fixture();
        let mut session = super::super::tests::session("retry", 100, None, false);
        session.outcome = Outcome::Deferred {
            reason: "fixture".into(),
            until: 101,
        };
        let mut next = host.workspace.clone();
        next.agent_sessions.push(session.into());
        host.commit(next).unwrap();
        let mut expected = RecognitionStatus {
            workspace_revision: host.workspace.revision,
            brief: true,
            brief_all: true,
            workspace_write_error: Some("retry fixture".into()),
            ..host.recognition.clone()
        };
        let db = rusqlite::Connection::open(root.join("workbench.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TRIGGER reject_deadline BEFORE UPDATE ON meta
                          BEGIN SELECT RAISE(ABORT, 'retry fixture'); END;",
        )
        .unwrap();
        let (tx, rx) = sync_channel(16);
        let (socket, _peer) = local::Stream::pair().unwrap();
        host.recognition_subscribers.insert(
            1,
            Subscriber {
                tx,
                socket,
                lagged: Default::default(),
            },
        );
        let shared = Arc::new(Mutex::new(host));
        let read = || decoded(rx.recv_timeout(Duration::from_secs(15)).unwrap());
        let persisted = || {
            db.query_row(
                "SELECT outcome, deferred_reason, deferred_until FROM agent_sessions WHERE id='retry'",
                [],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?, row.get::<_, Option<i64>>(2)?)),
            ).unwrap()
        };
        runtime::start_deadlines(&shared).unwrap();
        assert_eq!(read(), (CONTROL, expected.clone()));
        expected.failed_workers.insert(HostWorker::ExitWrites);
        assert_eq!(read(), (CONTROL, expected.clone()));
        assert_eq!(
            persisted(),
            ("Deferred".into(), Some("fixture".into()), Some(101))
        );
        db.execute_batch("DROP TRIGGER reject_deadline;").unwrap();
        expected.workspace_revision += 1;
        expected.workspace_write_error = None;
        assert_eq!(read(), (CONTROL, expected.clone()));
        expected.failed_workers.clear();
        assert_eq!(read(), (CONTROL, expected));
        assert_eq!(persisted(), ("Open".into(), None, None));
        assert_eq!(
            lock(&shared).unwrap().workspace.agent_sessions[0].outcome,
            Outcome::Open
        );
        drop(db);
        drop(shared);
        // The worker drops its temporary host reference before sleeping.
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn overlapping_failures_publish_only_transitions_without_a_commit() {
        let (mut host, root) = super::super::tests::fixture();
        host.recognition.host_state_interrupted = true;
        host.recognition.workspace_write_error = Some("fixture".into());
        host.recognition.phase = RecognitionPhase::Recovering;
        let expected = RecognitionStatus {
            workspace_revision: host.workspace.revision,
            brief: true,
            brief_all: true,
            ..host.recognition.clone()
        };
        let (tx, rx) = sync_channel(16);
        let (socket, _peer) = local::Stream::pair().unwrap();
        host.recognition_subscribers.insert(
            1,
            Subscriber {
                tx,
                socket,
                lagged: Default::default(),
            },
        );
        let host = Arc::new(Mutex::new(host));
        let mut watch = WorkerHealth::new(&host, HostWorker::RegistryWatch);
        let mut hooks = WorkerHealth::new(&host, HostWorker::HookListener);
        let failure = || io::Error::new(io::ErrorKind::WouldBlock, "transient fixture error");
        let error = watch.observe::<()>(Err(failure())).unwrap_err();
        assert_eq!(
            (error.kind(), error.to_string()),
            (io::ErrorKind::WouldBlock, "transient fixture error".into())
        );
        assert_eq!(watch.observe(Ok(7)).unwrap(), 7);
        watch.failed();
        hooks.failed();
        watch.failed();
        for _ in 0..300 {
            watch.failed();
        }
        hooks.failed();
        watch.recovered();
        watch.recovered();
        hooks.recovered();

        let status = |sources: &[HostWorker]| RecognitionStatus {
            failed_workers: sources.iter().copied().collect(),
            ..expected.clone()
        };
        let frames: Vec<_> = rx.try_iter().map(decoded).collect();
        use HostWorker::{HookListener, RegistryWatch};
        assert_eq!(
            frames,
            vec![
                (CONTROL, status(&[RegistryWatch])),
                (CONTROL, status(&[RegistryWatch, HookListener])),
                (CONTROL, status(&[HookListener])),
                (CONTROL, status(&[])),
            ]
        );
        assert_eq!(Arc::strong_count(&host), 1);
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }
}
