//! Reconcile a confirmed deletion against the cursor, content and live projection.
use super::{update::refresh_parent, *};

/// The tables that keep a log's rows by its path, besides its own row in `log_files`.
const KEPT_BY_PATH: [&str; 7] = [
    "session_content",
    "session_records",
    "subagent_links",
    "log_backfill",
    "log_generations",
    "log_mtime",
    "log_digest",
];

impl Index {
    /// An unavailable log root cannot tell us which of its transcripts were removed.
    pub(super) fn can_confirm_absence(&self, path: &Path) -> io::Result<bool> {
        let root = self
            .roots
            .iter()
            .find_map(|(_, root)| path.starts_with(root).then_some(root.as_path()))
            .or_else(|| path.parent());
        let Some(root) = root else { return Ok(false) };
        match fs::symlink_metadata(root) {
            Ok(meta) => Ok(meta.is_dir()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(super) fn delete_log(&mut self, held: &mut Held, path: &str) -> io::Result<()> {
        let tx = self.db.savepoint().map_err(err)?;
        let parent: Option<(String, String)> = tx
            .prepare_cached(
                "SELECT f.runtime,l.parent FROM subagent_links l
                 JOIN log_files f ON f.path=l.path WHERE l.path=?1",
            )
            .map_err(err)?
            .query_row([path], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(err)?;
        let mut removed = 0;
        for table in std::iter::once("log_files").chain(KEPT_BY_PATH) {
            removed += tx
                .prepare_cached(&format!("DELETE FROM {table} WHERE path=?1"))
                .map_err(err)?
                .execute([path])
                .map_err(err)?;
        }
        let touched = if let Some((runtime, parent)) = parent {
            refresh_parent(&tx, held, agent(&runtime)?, &parent, path, true)?
        } else {
            None
        };
        tx.commit().map_err(err)?;
        let was_held = held.entries.remove(path).is_some();
        if removed > 0 || was_held {
            held.removed.push(path.to_owned());
            held.writes.record(path);
        }
        self.touched.retain(|t| t.path != path);
        self.touched.extend(touched.map(|p| p.publish(held)));
        self.counts.writes += u64::from(removed > 0);
        Ok(())
    }

    /// What an older index kept of a log it saw removed: it dropped only the `log_files` row
    /// (#607), and no read has reached the rest since. Each such path goes the way a removal
    /// seen now does, once no file is there and its log root is. A file still there, a root
    /// that is not, or a path that cannot be checked keeps its rows for the next start.
    pub(super) fn forget_left_behind(&mut self) -> io::Result<()> {
        let mut paths = std::collections::BTreeSet::new();
        // A log's records are written with or after its card, and no build removed a card
        // alone, so the card finds them: walking every record costs seconds on a large index.
        for table in KEPT_BY_PATH.into_iter().filter(|t| *t != "session_records") {
            let mut query = self
                .db
                .prepare(&format!(
                    "SELECT DISTINCT path FROM {table} t
                     WHERE NOT EXISTS(SELECT 1 FROM log_files f WHERE f.path=t.path)"
                ))
                .map_err(err)?;
            let rows = query
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(err)?;
            for path in rows {
                paths.insert(path.map_err(err)?);
            }
        }
        let gate = self.gate.clone();
        for path in paths {
            let log = Path::new(&path);
            if !matches!(regular_file(log), Ok(None))
                || !matches!(self.can_confirm_absence(log), Ok(true))
            {
                continue;
            }
            let mut held = gate
                .write()
                .map_err(|_| io::Error::other("log cursor lock poisoned"))?;
            self.delete_log(&mut held, &path)?;
        }
        Ok(())
    }

    /// Check the owner and read its rows from the same SQLite snapshot.
    pub fn read_for<T>(
        &self,
        runtime: Agent,
        cli_id: &str,
        path: &str,
        read: impl FnOnce(&Self) -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        let tx = self.db.unchecked_transaction().map_err(err)?;
        let value = if indexed_inode(&tx, runtime, cli_id, path)?.is_some() {
            Some(read(self)?)
        } else {
            None
        };
        tx.commit().map_err(err)?;
        Ok(value)
    }

    /// Clear the corresponding workspace cards after the index transaction committed.
    /// A failed workspace update keeps the notification for the retry.
    pub fn publish_removals(
        &self,
        publish: impl FnOnce(&[String]) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut held = self.write_held()?;
        let removed = std::mem::take(&mut held.removed);
        drop(held);
        if removed.is_empty() {
            return Ok(());
        }
        if let Err(error) = publish(&removed) {
            let mut held = self.write_held()?;
            held.removed.extend(removed);
            return Err(error);
        }
        Ok(())
    }
}

/// The log's metadata while a regular file is at `path`, `None` once nothing or something
/// else is. The last component is never followed through a symlink.
/// Whether `error` says this user may not look at `path`, which is then passed over and
/// logged: a folder `sudo claude` made, say, must not stop every other session from being
/// read. It is not proof that what was indexed under it is gone.
pub(super) fn unreadable(path: &Path, error: &io::Error) -> bool {
    let denied = denied(error);
    if denied {
        log::warn!("没有权限读，已跳过 {}：{error}", path.display());
    }
    denied
}

fn denied(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied
}

/// Whether listing `dir` is refused right now.
pub(super) fn closed(dir: &Path) -> bool {
    fs::read_dir(dir).is_err_and(|e| denied(&e))
}

pub(super) fn regular_file(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.is_file().then_some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether the log is known not to be there. One that may not be looked at is not.
pub(super) fn confirmed_gone(path: &Path) -> io::Result<bool> {
    match regular_file(path) {
        Err(e) if denied(&e) => Ok(false),
        meta => Ok(meta?.is_none()),
    }
}

pub(super) fn indexed_inode(
    db: &Connection,
    runtime: Agent,
    cli_id: &str,
    path: &str,
) -> io::Result<Option<i64>> {
    db.prepare_cached("SELECT inode FROM log_files WHERE path=?1 AND runtime=?2 AND cli_id=?3")
        .map_err(err)?
        .query_row(params![path, runtime.executable(), cli_id], |row| {
            row.get(0)
        })
        .optional()
        .map_err(err)
}
