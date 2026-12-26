//! The window's side of [`Request::Brief`] and [`Request::BriefAll`]: a refresh, an edit
//! or a launch asks the host for only what changed since the workspace this window last
//! got, and gets the whole workspace back here, so nothing past the store sees the
//! difference.
use fibo_core::delivery::{PATIENCE, Settled};
use fibo_core::model::Workspace;
use fibo_core::protocol::{RecognitionStatus, Reply, Request};
use fibo_core::workspace_delta::{Delta, Kept, apply};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// A refresh and an action in flight at once are each taken against the same workspace;
/// whichever comes back second still needs it.
const KEPT: usize = 3;

/// The workspaces this window got lately, by stamp, as the host sent them (the window
/// edits its own copy).
#[derive(Default)]
pub struct Held(Mutex<VecDeque<Stamped>>);
type Stamped = (u64, Arc<Kept>);

/// Which of the two the host understands, from its status.
#[derive(Clone, Copy, Debug, Default)]
pub struct Understood {
    brief: bool,
    all: bool,
}
impl Understood {
    pub fn of(status: &RecognitionStatus) -> Self {
        Self {
            brief: status.brief,
            all: status.brief_all,
        }
    }
    fn ask(self, since: Option<u64>, request: Request) -> Request {
        match self.all {
            true => Request::BriefAll(since, Box::new(request)),
            false => Request::Brief(since, Box::new(request)),
        }
    }
}

impl Held {
    /// The third result is a failed workspace read after a confirmed write.
    /// It does not change the outcome of the write itself.
    pub fn deliver(
        &self,
        socket: &Path,
        request: Request,
        host: Understood,
        expected: Option<&str>,
    ) -> (Option<String>, Settled, Option<String>) {
        self.deliver_on(socket, request, host, expected, None)
    }

    pub(super) fn deliver_on(
        &self,
        socket: &Path,
        request: Request,
        host: Understood,
        expected: Option<&str>,
        launch: Option<&fibo_core::delivery::LaunchLink>,
    ) -> (Option<String>, Settled, Option<String>) {
        let briefed = matches!(
            request,
            Request::Workspace
                | Request::Edit { .. }
                | Request::Launch { .. }
                | Request::LaunchTab { .. }
                | Request::OpenTerminal { .. }
                | Request::LaunchTaskSplit { .. }
        );
        let send = |request: &Request, since| {
            let mut observed = None;
            let refresh = matches!(request, Request::Workspace);
            let wrapped = host.ask(since, request.clone());
            let first = if refresh && host.brief && expected.is_some() {
                &wrapped
            } else {
                request
            };
            let envelope = |instance: String| {
                // An ordinary rollover may happen between retries. The request still
                // belongs to this machine, but only its previous instance knows our base.
                let brief = host.brief && briefed && Some(instance.as_str()) == expected;
                observed = Some(instance);
                if brief { &wrapped } else { request }
            };
            // Once an OpenTerminal succeeds its link carries the terminal stream,
            // including when a missing delta base forces a full workspace read.
            let reply = match launch.filter(|_| !refresh) {
                Some(link) => link.deliver(first, PATIENCE, envelope),
                None => crate::attach::deliver(socket, first, PATIENCE, envelope),
            };
            // A read may have crossed a restart. Never install its delta in
            // the old feed, even if the stamp also exists in this process.
            if refresh
                && expected.is_some()
                && observed.as_deref() != expected
                && matches!(reply, Settled::Confirmed(_))
            {
                return (
                    observed,
                    Settled::Unknown {
                        sent: true,
                        error: std::io::Error::new(
                            std::io::ErrorKind::Interrupted,
                            "host instance changed",
                        ),
                    },
                );
            }
            (observed, reply)
        };
        let (instance, reply) = send(&request, self.latest());
        let Settled::Confirmed(Reply::WorkspaceDelta(delta)) = reply else {
            return (instance, reply, None);
        };
        if let Ok(workspace) = self.take(*delta) {
            return (
                instance,
                Settled::Confirmed(Reply::Workspace(workspace)),
                None,
            );
        }
        // The base was evicted. Even a named write has already succeeded,
        // so the second round trip is a read only.
        let refreshed = match send(&Request::Workspace, None).1 {
            Settled::Confirmed(Reply::WorkspaceDelta(delta)) => match self.take(*delta) {
                Ok(w) => Settled::Confirmed(Reply::Workspace(w)),
                Err(e) => Settled::Refused(e),
            },
            other => other,
        };
        if matches!(request, Request::Workspace)
            || matches!(refreshed, Settled::Confirmed(Reply::Workspace(_)))
        {
            return (instance, refreshed, None);
        }
        let reason = match refreshed.into_result() {
            Err(e) => e.to_string(),
            Ok(_) => "workspace response missing".into(),
        };
        (instance, Settled::Confirmed(Reply::Ok), Some(reason))
    }

    /// The newest workspace held at `revision` or later, as the host sent it.
    pub fn newest(&self, revision: u64) -> Option<Workspace> {
        let kept = self
            .0
            .lock()
            .ok()?
            .iter()
            .map(|(_, kept)| kept)
            .filter(|kept| kept.workspace.revision >= revision)
            .max_by_key(|kept| kept.workspace.revision)
            .map(Arc::clone)?;
        Some(kept.workspace.clone())
    }
    fn latest(&self) -> Option<u64> {
        self.0.lock().ok()?.back().map(|(stamp, _)| *stamp)
    }
    fn take(&self, delta: Delta) -> Result<Workspace, String> {
        let base = delta.base.and_then(|stamp| {
            let held = self.0.lock().ok()?;
            held.iter()
                .find(|(s, _)| *s == stamp)
                .map(|(_, kept)| Arc::clone(kept))
        });
        let stamp = delta.stamp;
        let kept = apply(delta, base.as_deref())?;
        let w = kept.workspace.clone();
        if let Ok(mut held) = self.0.lock() {
            held.retain(|(s, _)| *s != stamp);
            if held.len() == KEPT {
                held.pop_front();
            }
            held.push_back((stamp, Arc::new(kept)));
        }
        Ok(w)
    }
}

#[cfg(test)]
#[path = "brief_tests.rs"]
mod tests;
