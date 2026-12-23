//! Logs that cannot be read now, set aside one by one: the rest of a batch commits and the
//! checkpoint moves on, while each of these waits for its file to change or its turn to be
//! tried again. Kept in memory only, since every start walks all the log folders anyway
//! (macOS reconciles its roots; the other systems report `MUST_SCAN` for each).
use super::{Held, Index};
use crate::recognition::Transcript;
use fibo_core::model::Agent;
use fibo_platform::file_watch::normalized;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const RETRY_MIN: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(600);

/// The file as it was when reading it failed, `None` when even that could not be asked.
type Stamp = Option<(u64, SystemTime)>;

pub(super) struct Unread {
    reason: String,
    stamp: Stamp,
    failures: u32,
    retry_at: Instant,
}

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

/// Whether `error` says something about more than one log: the database refused, or this
/// process has no descriptors left. Those still stop the whole subscription.
pub(super) fn everywhere(error: &io::Error) -> bool {
    let database = |e: &(dyn std::error::Error + Send + Sync + 'static)| e.is::<rusqlite::Error>();
    error.get_ref().is_some_and(database) || fibo_platform::fs::out_of_files(error)
}

impl Held {
    pub(super) fn retry_in(&self) -> Option<Duration> {
        let next = self.unread.values().map(|u| u.retry_at).min()?;
        Some(next.saturating_duration_since(Instant::now()))
    }

    /// What reading `path` gave, or `None` once its failure is written down here.
    pub(super) fn or_set_aside<T>(
        &mut self,
        path: &Path,
        read: io::Result<T>,
    ) -> io::Result<Option<T>> {
        let error = match read {
            Ok(value) => {
                self.unread.remove(path);
                return Ok(Some(value));
            }
            Err(error) if everywhere(&error) => return Err(error),
            Err(error) => error,
        };
        let reason = error.to_string();
        let before = self.unread.get(path);
        if before.is_none_or(|u| u.reason != reason) {
            log::warn!("对话记录读不了，先放一边 {}：{reason}", path.display());
        }
        let failures = before.map_or(0, |u| u.failures) + 1;
        let wait = RETRY_MAX.min(RETRY_MIN * 2u32.pow(failures.min(11) - 1));
        self.unread.insert(
            path.to_owned(),
            Unread {
                reason,
                stamp: stamp(path),
                failures,
                retry_at: Instant::now() + wait,
            },
        );
        Ok(None)
    }

    /// The saved row of `path` does not parse. It stays until reading the log again has
    /// something to put in its place, which is due at once.
    pub(super) fn rebuild(&mut self, path: &str, error: &io::Error) {
        let path = PathBuf::from(path);
        if self.unread.contains_key(&path) {
            return;
        }
        log::warn!(
            "库里这段对话的卡片坏了，等日志重算 {}：{error}",
            path.display()
        );
        self.unread.insert(
            path,
            Unread {
                reason: error.to_string(),
                stamp: None,
                failures: 0,
                retry_at: Instant::now(),
            },
        );
    }
}

impl Index {
    /// [`Self::update`] while looking through many logs: one that cannot be read is set
    /// aside (`unread`) and the rest go on.
    pub fn update_or_set_aside(
        &mut self,
        runtime: Agent,
        path: &Path,
    ) -> io::Result<Option<Transcript>> {
        if self.waits(path)? {
            return Ok(None);
        }
        let read = self.update(runtime, path, true);
        Ok(self.or_set_aside(path, read)?.flatten())
    }

    pub(super) fn or_set_aside<T>(
        &self,
        path: &Path,
        read: io::Result<T>,
    ) -> io::Result<Option<T>> {
        // Nearly every read succeeds and was never set aside: no write lock for those.
        if read.is_ok() && !self.read_held()?.unread.contains_key(path) {
            return read.map(Some);
        }
        self.write_held()?.or_set_aside(path, read)
    }

    /// Set aside, not changed since and not due yet.
    pub(super) fn waits(&self, path: &Path) -> io::Result<bool> {
        Ok(self
            .read_held()?
            .unread
            .get(path)
            .is_some_and(|u| Instant::now() < u.retry_at && u.stamp == stamp(path)))
    }

    /// `rebuild` for a reader, which goes on without the card.
    pub(super) fn damaged(&self, path: &str, error: &io::Error) -> io::Result<()> {
        self.write_held()?.rebuild(path, error);
        Ok(())
    }

    /// The logs to try again now. One no root covers any more is forgotten.
    pub fn unread_due(&self) -> io::Result<Vec<PathBuf>> {
        if self.read_held()?.unread.is_empty() {
            return Ok(Vec::new());
        }
        let mut held = self.write_held()?;
        held.unread.retain(|path, _| {
            normalized(path).is_ok()
                && self
                    .runtime(path)
                    .is_some_and(|a| crate::agents::adapter(a).is_transcript(path))
        });
        let now = Instant::now();
        let due = held.unread.iter().filter(|(_, u)| u.retry_at <= now);
        Ok(due.map(|(path, _)| path.clone()).collect())
    }

    /// Each log set aside and why, for the session it belongs to.
    pub fn unread(&self) -> io::Result<std::collections::BTreeMap<String, String>> {
        let held = self.read_held()?;
        let all = held.unread.iter();
        Ok(all
            .map(|(path, u)| (path.to_string_lossy().into_owned(), u.reason.clone()))
            .collect())
    }
}
