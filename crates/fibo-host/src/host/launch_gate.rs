//! Only launches, PTY handoff and requests that depend on this specific child
//! wait. A workspace reader or a hook/attach for another terminal goes straight through.
use super::*;
use std::sync::{MutexGuard, OnceLock};

pub(super) struct Pending {
    terminal: String,
    ready: Arc<OnceLock<()>>,
}

pub(super) struct Finish(Arc<OnceLock<()>>);

impl Drop for Finish {
    fn drop(&mut self) {
        let _ = self.0.set(());
    }
}

pub(super) fn begin(host: &mut Host, terminal: &str) -> Finish {
    let ready = Arc::new(OnceLock::new());
    host.launch = Some(Pending {
        terminal: terminal.into(),
        ready: ready.clone(),
    });
    Finish(ready)
}

pub(super) fn ready<'a>(
    shared: &'a Shared,
    terminal: Option<&str>,
) -> io::Result<MutexGuard<'a, Host>> {
    loop {
        let host = lock(shared)?;
        let Some(pending) = host
            .launch
            .as_ref()
            .filter(|p| terminal.is_none_or(|id| id == p.terminal) && p.ready.get().is_none())
        else {
            return Ok(host);
        };
        let ready = pending.ready.clone();
        drop(host);
        ready.wait();
    }
}
