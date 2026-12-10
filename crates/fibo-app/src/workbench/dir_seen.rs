//! Whether a space's folder is there, as rendering asks it: the sidebar redraws every
//! second while something runs, and from the App a `stat` of a folder under a protected
//! place (Desktop, Documents) costs far more than it does from a shell. With 33 spaces
//! that was a tenth of the main thread on 11-17; now stale entries return their cached
//! answer immediately and refresh asynchronously off the UI thread.
use super::Workbench;
use gpui::{AppContext as _, Context};
use rustc_hash::FxHashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// How long an answer stands. A folder deleted meanwhile is marked gone this much later.
const FRESH: Duration = Duration::from_secs(2);

struct Entry {
    at: Instant,
    exists: bool,
    refreshing: bool,
}

static SEEN: LazyLock<Mutex<FxHashMap<String, Entry>>> = LazyLock::new(Default::default);
static PENDING: LazyLock<Mutex<Vec<String>>> = LazyLock::new(Default::default);

/// Cached directory check for callers without a GPUI context (tests, modal forms).
/// Cold misses check once synchronously; expired entries return the cached value and
/// queue a background refresh so rendering never stalls on repeated `stat`s.
pub(super) fn is_dir(path: &str) -> bool {
    let now = Instant::now();
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = seen.get_mut(path) {
        if now.duration_since(entry.at) < FRESH || entry.refreshing {
            return entry.exists;
        }
        entry.refreshing = true;
        let exists = entry.exists;
        drop(seen);
        if let Ok(mut pending) = PENDING.lock() {
            pending.push(path.to_owned());
        }
        return exists;
    }
    drop(seen);
    let exists = Path::new(path).is_dir();
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.insert(
        path.to_owned(),
        Entry {
            at: now,
            exists,
            refreshing: false,
        },
    );
    exists
}

/// Fully non-blocking directory check for hot sidebar render paths.
/// Returns the cached value immediately (optimistically `true` on cold start) and runs
/// `is_dir` on a background thread, notifying `Workbench` only if the result changed.
pub(super) fn is_dir_async(path: &str, cx: &Context<Workbench>) -> bool {
    let now = Instant::now();
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let old = if let Some(entry) = seen.get_mut(path) {
        if now.duration_since(entry.at) < FRESH || entry.refreshing {
            return entry.exists;
        }
        entry.refreshing = true;
        entry.exists
    } else {
        seen.insert(
            path.to_owned(),
            Entry {
                at: now,
                exists: true,
                refreshing: true,
            },
        );
        true
    };
    drop(seen);
    let owned = path.to_owned();
    cx.spawn(async move |this, cx| {
        let check = owned.clone();
        let exists = cx
            .background_spawn(async move { Path::new(&check).is_dir() })
            .await;
        if let Ok(mut seen) = SEEN.lock() {
            seen.insert(
                owned,
                Entry {
                    at: Instant::now(),
                    exists,
                    refreshing: false,
                },
            );
        }
        if exists != old {
            let _ = this.update(cx, |_, cx| cx.notify());
        }
    })
    .detach();
    old
}

/// Refreshes any stale paths queued by synchronous `is_dir()` callers off the UI thread.
pub(super) fn flush_pending(cx: &Context<Workbench>) {
    let paths: Vec<String> = {
        let Ok(mut pending) = PENDING.lock() else {
            return;
        };
        if pending.is_empty() {
            return;
        }
        std::mem::take(&mut *pending)
    };
    cx.spawn(async move |this, cx| {
        let checked: Vec<(String, bool)> = cx
            .background_spawn(async move {
                paths
                    .into_iter()
                    .map(|p| {
                        let exists = Path::new(&p).is_dir();
                        (p, exists)
                    })
                    .collect()
            })
            .await;
        let mut changed = false;
        if let Ok(mut seen) = SEEN.lock() {
            let now = Instant::now();
            for (path, exists) in checked {
                let prev = seen.insert(
                    path,
                    Entry {
                        at: now,
                        exists,
                        refreshing: false,
                    },
                );
                if prev.is_some_and(|e| e.exists != exists) {
                    changed = true;
                }
            }
        }
        if changed {
            let _ = this.update(cx, |_, cx| cx.notify());
        }
    })
    .detach();
}

/// Non-blocking sibling of `space_dir_missing` for sidebar rows and space chips.
pub(super) fn space_dir_missing_async(
    host: &crate::attach::Host,
    space: &fibo_core::model::Space,
    cx: &Context<Workbench>,
) -> bool {
    !space.cwd.is_empty() && !host.attached() && !is_dir_async(&space.cwd, cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_entries_return_cached_value_and_queue_background_refresh() {
        let key = format!("/nonexistent/fibo-dir-seen-test-{}", std::process::id());
        {
            let mut seen = SEEN.lock().unwrap();
            seen.insert(
                key.clone(),
                Entry {
                    at: Instant::now() - FRESH - Duration::from_secs(1),
                    exists: true,
                    refreshing: false,
                },
            );
        }
        assert!(
            is_dir(&key),
            "expired lookup returns cached value without blocking on stat"
        );
        assert!(PENDING.lock().unwrap().iter().any(|p| p == &key));
        // Clean up test state.
        SEEN.lock().unwrap().remove(&key);
        PENDING.lock().unwrap().retain(|p| p != &key);
    }
}
