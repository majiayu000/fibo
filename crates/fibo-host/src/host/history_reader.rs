//! Every session's log read back to its start, slowly, beside everything else the host
//! does: a first read keeps only a log's last 128 KiB, and ⌘P should find what was said
//! before that too. Newest sessions first; a pass each ten minutes picks up the logs
//! first read since.
use super::{lock, Shared};
use std::{sync::Arc, thread, time::Duration};

/// Between two read-back calls (each at most 64 MiB or 0.8 s): live log reads, a phone
/// scrolling back and the window come first.
const REST: Duration = Duration::from_millis(200);
const EVERY: Duration = Duration::from_secs(600);
/// Startup already has a lot to read.
const FIRST: Duration = Duration::from_secs(60);

pub(super) fn start(shared: &Shared) {
    let weak = Arc::downgrade(shared);
    thread::spawn(move || {
        thread::sleep(FIRST);
        loop {
            let Some(shared) = weak.upgrade() else {
                return;
            };
            let fork = lock(&shared).and_then(|h| h.index.forker());
            drop(shared);
            let alive = || weak.strong_count() > 0;
            match fork.and_then(|f| f.open()) {
                Ok(index) => match index.read_back_sessions(REST, alive) {
                    Ok(0) => {}
                    Ok(calls) => log::info!("history: read back {calls} stretches of old logs"),
                    Err(e) => log::warn!("history: reading old logs back: {e}"),
                },
                Err(e) => log::warn!("history: opening the index: {e}"),
            }
            if !alive() {
                return;
            }
            thread::sleep(EVERY);
        }
    });
}
