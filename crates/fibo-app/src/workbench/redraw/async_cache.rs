//! Background-refreshed disk caches for `redraw::quotas` and `redraw::context_fills`.
//!
//! Reading plugin quota JSON files and Claude status-line context files from disk used to
//! happen synchronously on the UI thread every second during `render()`. Each cache here
//! returns its last reading immediately and runs disk I/O via `background_spawn`,
//! notifying `Workbench` only when the readings actually change.
use super::*;
use fibo_core::{agent::Agent, context_fill::Fills, quota::Quota};
use std::sync::{
    Arc, LazyLock, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

const DISK_TTL: Duration = Duration::from_secs(2);

#[derive(Default)]
struct PluginQuotaCache {
    source: u64,
    at: Option<Instant>,
    running: bool,
    readings: Arc<[(Agent, Quota)]>,
}

static PLUGIN_QUOTAS: LazyLock<Mutex<PluginQuotaCache>> = LazyLock::new(Default::default);
static PLUGIN_QUOTA_GEN: AtomicU64 = AtomicU64::new(0);

pub(super) fn plugin_quota_generation() -> u64 {
    PLUGIN_QUOTA_GEN.load(Ordering::Acquire)
}

/// Immediately returns the last plugin quota readings without touching disk.
pub(super) fn cached_plugin_quotas() -> Arc<[(Agent, Quota)]> {
    crate::sync::lock(&PLUGIN_QUOTAS).readings.clone()
}

impl PluginQuotaCache {
    fn begin(&mut self, source: u64) -> bool {
        if self.source != source {
            // A previous read may still be blocked in a file that is no longer a source.
            *self = Self {
                source,
                ..Self::default()
            };
        }
        if self.running || self.at.is_some_and(|t| t.elapsed() < DISK_TTL) {
            return false;
        }
        self.running = true;
        true
    }

    fn publish(&mut self, source: u64, current: u64, fresh: Arc<[(Agent, Quota)]>) -> bool {
        if source != self.source || source != current {
            return false;
        }
        let changed = fresh != self.readings;
        self.at = Some(Instant::now());
        self.running = false;
        self.readings = fresh;
        changed
    }
}

/// Refreshes plugin quota files off the UI thread when stale; notifies only on change.
pub(super) fn refresh_plugin_quotas(attached: bool, cx: &Context<Workbench>) {
    if attached {
        return;
    }
    let mut cache = crate::sync::lock(&PLUGIN_QUOTAS);
    let source = fibo_core::quota::source_revision();
    let previous = cache.source;
    if !cache.begin(source) {
        return;
    }
    if previous != source {
        // Expire the merged per-second reading before we show the next frame.
        PLUGIN_QUOTA_GEN.fetch_add(1, Ordering::Release);
    }
    drop(cache);
    cx.spawn(async move |this, cx| {
        let fresh = cx
            .background_spawn(async { fibo_core::quota::from_plugins().into() })
            .await;
        let changed = crate::sync::lock(&PLUGIN_QUOTAS).publish(
            source,
            fibo_core::quota::source_revision(),
            fresh,
        );
        if changed {
            PLUGIN_QUOTA_GEN.fetch_add(1, Ordering::Release);
            let _ = this.update(cx, |_, cx| cx.notify());
        }
    })
    .detach();
}

struct SavedFillsCache {
    at: Option<Instant>,
    revision: u64,
    running: bool,
    requested: bool,
    fills: Arc<Fills>,
}

impl Default for SavedFillsCache {
    fn default() -> Self {
        Self {
            at: None,
            revision: u64::MAX,
            running: false,
            requested: false,
            fills: Arc::new(Fills::default()),
        }
    }
}

static SAVED_FILLS: LazyLock<Mutex<SavedFillsCache>> = LazyLock::new(Default::default);
static SAVED_FILLS_GEN: AtomicU64 = AtomicU64::new(0);

pub(super) fn saved_fills_generation() -> u64 {
    SAVED_FILLS_GEN.load(Ordering::Acquire)
}

/// Merges in-memory logged context fills with the cached disk-backed fills, flagging a
/// background refresh if any current session relies on plugin files and the cache expired.
pub(super) fn merge_context_fills(w: &Workspace, attached: bool) -> Fills {
    let mut fills = fibo_core::context_fill::of_in(w, None);
    // Only the workspace crossed the connection. A local plugin file may describe
    // a different conversation with exactly the same id.
    if attached {
        return fills;
    }
    let mut needs_disk = false;
    {
        let mut cache = SAVED_FILLS.lock().unwrap_or_else(|e| e.into_inner());
        for s in w.agent_sessions.iter().filter(|s| s.current) {
            if !fills.contains_key(&s.id) {
                needs_disk = true;
                if let Some(&fill) = cache.fills.get(&s.id) {
                    fills.insert(s.id.clone(), fill);
                }
            }
        }
        if needs_disk
            && (cache.revision != w.revision || cache.at.is_none_or(|t| t.elapsed() >= DISK_TTL))
        {
            cache.requested = true;
        }
    }
    fills
}

/// Reads plugin-saved Claude context files off the UI thread when requested/stale.
pub(super) fn refresh_context_fills(w: &Workspace, attached: bool, cx: &Context<Workbench>) {
    if attached {
        return;
    }
    let old = {
        let mut cache = SAVED_FILLS.lock().unwrap_or_else(|e| e.into_inner());
        let expired =
            cache.revision != w.revision || cache.at.is_none_or(|t| t.elapsed() >= DISK_TTL);
        if cache.running || (!cache.requested && !expired) {
            return;
        }
        cache.requested = false;
        // Collect only the current sessions that lack in-memory context readings.
        let missing: Vec<_> = w
            .agent_sessions
            .iter()
            .filter(|s| s.current && w.content.get(&s.id).and_then(|c| c.context).is_none())
            .cloned()
            .collect();
        if missing.is_empty() {
            cache.at = Some(Instant::now());
            cache.revision = w.revision;
            if !cache.fills.is_empty() {
                cache.fills = Arc::new(Fills::default());
                SAVED_FILLS_GEN.fetch_add(1, Ordering::Release);
            }
            return;
        }
        cache.running = true;
        cache.revision = w.revision;
        (cache.fills.clone(), missing)
    };
    let (old_fills, sessions) = old;
    cx.spawn(async move |this, cx| {
        let fresh = cx
            .background_spawn(async move {
                let mini = Workspace {
                    agent_sessions: sessions,
                    ..Workspace::default()
                };
                Arc::new(fibo_core::context_fill::of(&mini))
            })
            .await;
        let changed = *fresh != *old_fills;
        {
            let mut cache = SAVED_FILLS.lock().unwrap_or_else(|e| e.into_inner());
            cache.at = Some(Instant::now());
            cache.running = false;
            cache.fills = fresh;
        }
        if changed {
            SAVED_FILLS_GEN.fetch_add(1, Ordering::Release);
            let _ = this.update(cx, |_, cx| cx.notify());
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reloading_quota_sources_during_a_disk_read_discards_its_result() {
        let mut cache = PluginQuotaCache::default();
        let old = || Arc::from([(Agent::Claude, Quota::default())]);
        let new = || Arc::from([(Agent::Codex, Quota::default())]);
        assert!(cache.begin(1));
        assert!(!cache.begin(1));
        assert!(!cache.publish(1, 2, old()));
        assert!(cache.readings.is_empty());

        assert!(cache.begin(2));
        assert!(cache.begin(3));
        assert!(!cache.publish(2, 3, old()));
        assert!(!cache.begin(3), "the new read must stay in flight");
        assert!(cache.publish(3, 3, new()));
        assert_eq!(cache.readings[0].0, Agent::Codex);
        assert!(!cache.begin(3));
        assert!(cache.begin(4));
        assert!(cache.readings.is_empty());
    }
}
