//! Shared in-memory state (`Held`) guarded by `Index::gate` (`RwLock<Held>`), plus a
//! bounded write sequence log so Phase 1 disk reads run without holding `gate` while
//! Phase 2 detects any concurrent mutation to the same path.
use super::Cursor;
use fibo_core::model::Agent;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// How long a moving log's card and cursor may stay ahead of the database.
pub(super) const FLUSH_AFTER: Duration = Duration::from_secs(1);
/// Clean entries kept for logs that stopped moving.
pub(super) const HELD_CLEAN: usize = 64;

/// One log's state while it is being read: the card and the cursor it was read to. The
/// database holds the same pair as of the last flush, so a restart that replays events
/// from the checkpoint continues from a consistent snapshot.
#[derive(Clone)]
pub(super) struct Entry {
    pub(super) runtime: Agent,
    pub(super) cursor: Cursor,
    pub(super) parser: crate::content::Parser,
    /// Since when this entry is ahead of the database.
    pub(super) dirty: Option<Instant>,
    /// The subagents on disk, read again only when their meta files change: each line
    /// filters them against the card, but listing and parsing every meta per line costs
    /// as much as the line itself once a conversation has run a dozen.
    pub(super) subagents: Option<Vec<fibo_core::content::Subagent>>,
    pub(super) used: Instant,
}

/// Bounded sequence of committed path mutations so Phase 1 snapshots can detect a
/// concurrent writer (`amend`, `update`, `delete_log`, `flush`, `refresh_parent`) on the
/// same path before Phase 2 applies its prepared state.
#[derive(Default)]
pub(super) struct WriteLog {
    pub(super) seq: u64,
    recent: VecDeque<(u64, String)>,
    cleared_at: u64,
}

impl WriteLog {
    const CAP: usize = 512;

    pub(super) fn record(&mut self, path: &str) -> u64 {
        self.seq += 1;
        if self.recent.len() == Self::CAP {
            self.recent.pop_front();
        }
        self.recent.push_back((self.seq, path.to_owned()));
        self.seq
    }

    pub(super) fn record_all(&mut self) -> u64 {
        self.seq += 1;
        self.cleared_at = self.seq;
        self.recent.clear();
        self.seq
    }

    /// True if `path` (or the entire map) may have been modified after `since_seq`.
    pub(super) fn changed_since(&self, path: &str, since_seq: u64) -> bool {
        if self.seq == since_seq {
            return false;
        }
        if self.cleared_at > since_seq {
            return true;
        }
        if let Some((oldest, _)) = self.recent.front() {
            if *oldest > since_seq + 1 {
                return true;
            }
        }
        self.recent
            .iter()
            .rev()
            .take_while(|(s, _)| *s > since_seq)
            .any(|(_, p)| p == path)
    }
}

/// The single owner of the cards being read, shared by every fork of an index and
/// guarded by its gate: each line updates the entry in memory instead of loading and
/// saving the whole card. The checkpoint never passes an event whose entry is unflushed.
#[derive(Default)]
pub struct Held {
    pub(super) entries: HashMap<String, Entry>,
    /// The newest event folded into an unflushed entry.
    pub(super) pending_event: Option<u64>,
    pub(super) removed: Vec<String>,
    /// Logs that could not be read, kept through `reset`: nothing here is unsaved.
    pub(super) unread: HashMap<std::path::PathBuf, super::unread::Unread>,
    pub(super) writes: WriteLog,
}

impl Held {
    pub(super) fn oldest_dirty(&self) -> Option<Instant> {
        self.entries.values().filter_map(|e| e.dirty).min()
    }

    pub(super) fn snapshot(&self, key: &str) -> (u64, Option<Entry>) {
        (self.writes.seq, self.entries.get(key).cloned())
    }

    pub(super) fn reset(&mut self) {
        self.entries.clear();
        self.pending_event = None;
        self.writes.record_all();
    }

    /// Forget clean entries beyond the limit, least recently used first.
    pub(super) fn trim(&mut self) {
        let excess = self.entries.len().saturating_sub(HELD_CLEAN);
        if excess >= 8 {
            let mut clean: Vec<_> = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, (_, entry))| entry.dirty.is_none())
                .map(|(order, (path, entry))| ((entry.used, order), path))
                .collect();
            if clean.len() > excess {
                // At the same time, the old scan picked the first map entry.
                clean.select_nth_unstable_by_key(excess, |(key, _)| *key);
                clean.truncate(excess);
            }
            let expired: Vec<_> = clean.into_iter().map(|(_, path)| path.clone()).collect();
            for path in expired {
                self.entries.remove(&path);
            }
            return;
        }
        // A small trim keeps the allocation-free scan for selecting candidates.
        for _ in 0..excess {
            let Some(key) = self
                .entries
                .iter()
                .filter(|(_, e)| e.dirty.is_none())
                .min_by_key(|(_, e)| e.used)
                .map(|(k, _)| k.clone())
            else {
                return;
            };
            self.entries.remove(&key);
        }
    }
}
