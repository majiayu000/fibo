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

struct PluginQuotaCache {
    at: Option<Instant>,
    running: bool,
    stale: bool,
    readings: Arc<[(Agent, Quota)]>,
}

impl Default for PluginQuotaCache {
    fn default() -> Self {
        Self {
            at: None,
            running: false,
            stale: true,
            readings: Arc::from([]),
        }
    }
}

static PLUGIN_QUOTAS: LazyLock<Mutex<PluginQuotaCache>> = LazyLock::new(Default::default);
static PLUGIN_QUOTA_GEN: AtomicU64 = AtomicU64::new(0);

pub(super) fn plugin_quota_generation() -> u64 {
    PLUGIN_QUOTA_GEN.load(Ordering::Acquire)
}

/// Immediately returns the last plugin quota readings without touching disk.
pub(super) fn cached_plugin_quotas() -> Arc<[(Agent, Quota)]> {
    let mut cache = PLUGIN_QUOTAS.lock().unwrap_or_else(|e| e.into_inner());
    if cache.at.is_none_or(|t| t.elapsed() >= DISK_TTL) {
        cache.stale = true;
    }
    cache.readings.clone()
}

/// Refreshes plugin quota files off the UI thread when stale; notifies only on change.
pub(super) fn refresh_plugin_quotas(attached: bool, cx: &Context<Workbench>) {
    if attached {
        return;
    }
    let old = {
        let mut cache = PLUGIN_QUOTAS.lock().unwrap_or_else(|e| e.into_inner());
        if cache.running || (!cache.stale && cache.at.is_some_and(|t| t.elapsed() < DISK_TTL)) {
            return;
        }
        cache.running = true;
        cache.stale = false;
        cache.readings.clone()
    };
    cx.spawn(async move |this, cx| {
        let fresh: Arc<[(Agent, Quota)]> = cx
            .background_spawn(async { fibo_core::quota::from_plugins().into() })
            .await;
        let changed = *fresh != *old;
        {
            let mut cache = PLUGIN_QUOTAS.lock().unwrap_or_else(|e| e.into_inner());
            cache.at = Some(Instant::now());
            cache.running = false;
            cache.readings = fresh;
        }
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
