//! Dated copies of the user's own data, and opening one in place of a database that no
//! longer opens (docs/decisions/2026-12-23-user-data-backup.md). What is read from the CLIs'
//! logs is left out: it is most of the file and comes back by itself.
use super::{db_error, startup::supported_version, Store};
use fibo_core::backup::{list, Backup, Kind, DIR};
use rusqlite::{params, Connection, OpenFlags};
use std::{
    fs, io,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

/// Copied as empty tables. Everything else is copied whole, a table added later included.
const LEFT_OUT: [&str; 17] = [
    // Read again from the logs (`log_index`, `content`).
    "log_index",
    "log_scan_dirs",
    "log_scan_roots",
    "log_files",
    "log_mtime",
    "log_digest",
    "log_generations",
    "log_backfill",
    "session_content",
    "session_records",
    "subagent_links",
    "records_trimmed",
    // Things still to be done, which an old copy must not do again: processes to stop,
    // messages and todos the host would send or start by itself.
    "close_requests",
    "scheduled",
    "manager_desk",
    // Of terminals that ended with their host.
    "agent_starts",
    "pending_tasks",
];
/// Windows and phones take a lower revision for an older state. No day of use gets near it.
const REVISION_JUMP: i64 = 1_000_000;
const PARTIAL: &str = ".partial";
const BUILD: &str = "build";
const BUSY: Duration = Duration::from_secs(5);
const FIRST: Duration = Duration::from_secs(90);
const EVERY: Duration = Duration::from_secs(3600);
const DAY: i64 = 24 * 3600;

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// A file of its own in the backups folder, gone again unless it is kept.
struct Partial(PathBuf);
impl Partial {
    fn new(dir: &Path) -> io::Result<Self> {
        let file = Self(dir.join(format!("{}{PARTIAL}", uuid::Uuid::new_v4())));
        // Made before SQLite opens it, so that it is never readable by anyone else.
        fibo_platform::fs::private_file()
            .write(true)
            .create_new(true)
            .open(&file.0)?;
        Ok(file)
    }
}
impl Drop for Partial {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        for side in ["-journal", "-wal", "-shm"] {
            let _ = fs::remove_file(beside(&self.0, side));
        }
    }
}
fn beside(file: &Path, side: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(side);
    name.into()
}

/// The user's tables of `source` as one consistent moment, in the layout they have there:
/// a build that changes the layout later finds an old database, as it does on any update.
fn copy_user_tables(source: &Path, db: &mut Connection) -> io::Result<()> {
    db.busy_timeout(BUSY).map_err(db_error)?;
    // The vacuum mode as for a new database: it can only be chosen before the first page.
    db.execute_batch("PRAGMA foreign_keys=OFF; PRAGMA auto_vacuum=INCREMENTAL;")
        .map_err(db_error)?;
    let reader =
        Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(db_error)?;
    let version = supported_version(&reader)?;
    drop(reader);
    db.execute("ATTACH DATABASE ?1 AS source", [source.to_string_lossy()])
        .map_err(db_error)?;
    let tx = db.transaction().map_err(db_error)?;
    let made: Vec<(String, String, String)> = {
        let mut q = tx
            .prepare(
                "SELECT type,name,sql FROM source.sqlite_master
                 WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
                   AND type IN ('table','index') ORDER BY type='index',rowid",
            )
            .map_err(db_error)?;
        let rows = q
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(db_error)?;
        rows.collect::<Result<_, _>>().map_err(db_error)?
    };
    for (kind, name, sql) in made {
        tx.execute_batch(&sql).map_err(db_error)?;
        if kind == "table" && !LEFT_OUT.contains(&name.as_str()) {
            let name = quoted(&name);
            tx.execute_batch(&format!(
                "INSERT INTO main.{name} SELECT * FROM source.{name}"
            ))
            .map_err(db_error)?;
        }
    }
    tx.pragma_update(None, "user_version", version)
        .map_err(db_error)?;
    tx.commit().map_err(db_error)?;
    db.execute_batch("DETACH DATABASE source").map_err(db_error)
}

/// Whether a host would open `file`: every row reads, not only the pages.
fn check(root: &Path, file: &Path) -> io::Result<()> {
    let db =
        Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(db_error)?;
    let found: String = db
        .query_row("PRAGMA quick_check(1)", [], |r| r.get(0))
        .map_err(db_error)?;
    if found != "ok" {
        return Err(io::Error::other(found));
    }
    Store::read_existing(root, db, &Default::default())?;
    Ok(())
}

fn export(root: &Path, kind: Kind) -> io::Result<Option<Backup>> {
    export_with(root, kind, |_| Ok(()))
}

/// One copy, kept only once it is whole and opens. Whatever fails leaves the earlier ones:
/// a copy of a database that no longer loads must not push a good one out.
fn export_with(
    root: &Path,
    kind: Kind,
    prepare: impl FnOnce(&Connection) -> io::Result<()>,
) -> io::Result<Option<Backup>> {
    let source = root.join("workbench.sqlite");
    if !source.try_exists()? {
        return Ok(None);
    }
    let dir = root.join(DIR);
    fibo_platform::fs::secure_dir(&dir)?;
    clear_partials(&dir);
    let file = Partial::new(&dir)?;
    let mut db = Connection::open(&file.0).map_err(db_error)?;
    prepare(&db)?;
    copy_user_tables(&source, &mut db)?;
    db.close().map_err(|(_, e)| db_error(e))?;
    check(root, &file.0)?;
    let backup = Backup {
        at: jiff::Timestamp::now(),
        kind,
    };
    fs::rename(&file.0, dir.join(backup.name()))?;
    let all = list(root)?;
    for old in (all.iter().filter(|b| b.kind == kind)).skip(kind.kept()) {
        fs::remove_file(dir.join(old.name()))?;
    }
    Ok(Some(backup))
}

/// What a host that was killed left half written. One in the making is minutes old at most.
fn clear_partials(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let old = (entry.metadata().and_then(|m| m.modified()).ok())
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age > EVERY);
        if old && entry.file_name().to_string_lossy().contains(PARTIAL) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Before a host of another build than the last one first writes. Never keeps it from
/// starting: without a copy the start is what it was before there were any.
pub(crate) fn before_build(root: &Path, build: &str) {
    let mark = root.join(DIR).join(BUILD);
    if fs::read_to_string(&mark).is_ok_and(|last| last == build) {
        return;
    }
    let started = std::time::Instant::now();
    match export(root, Kind::Build) {
        Ok(None) => (),
        Ok(Some(backup)) => {
            log::info!(
                "user data copied before this build's first start: {} in {} ms",
                backup.name(),
                started.elapsed().as_millis()
            );
            if let Err(e) = fibo_platform::fs::write_private(&mark, build.as_bytes()) {
                log::warn!("backups/{BUILD}: {e}");
            }
        }
        Err(e) => log::warn!("copy user data before a new build: {e}"),
    }
}

/// A copy a day, on a connection and thread of its own: the host lock is never taken.
pub(crate) fn start(root: &Path) {
    let root = root.to_owned();
    thread::spawn(move || {
        thread::sleep(FIRST);
        loop {
            if let Err(e) = daily(&root, jiff::Timestamp::now()) {
                log::warn!("daily copy of user data: {e}");
            }
            thread::sleep(EVERY);
        }
    });
}

fn daily(root: &Path, now: jiff::Timestamp) -> io::Result<Option<Backup>> {
    // One dated ahead of now (the clock was wrong) does not hold the next one off.
    let recent = |b: &Backup| (0..DAY).contains(&(now.as_second() - b.at.as_second()));
    if (list(root)?.iter()).any(|b| b.kind == Kind::Daily && recent(b)) {
        return Ok(None);
    }
    export(root, Kind::Daily)
}

#[derive(Debug)]
pub struct Restored {
    /// Where the database that did not open is now; none when there was none.
    pub kept: Option<PathBuf>,
    /// The receipts of the last day could not be read from it.
    pub receipts_lost: bool,
}

/// Puts the copy `name` in the place of `root`'s database, which stays beside it under
/// another name. Refused while a host runs: it has the database open and terminals the
/// copy knows nothing of. Everything is prepared and checked beside it first.
pub fn restore(root: &Path, name: &str) -> io::Result<Restored> {
    let backup =
        Backup::parse(name).ok_or_else(|| io::Error::other(t!("没有叫 {name} 的备份", name)))?;
    fibo_platform::fs::secure_dir(root)?;
    let mut locks = vec![];
    for lock in [".host-start.lock", "host.lock"] {
        let file = fibo_platform::fs::lock_file(&root.join(lock))?;
        file.try_lock().map_err(|_| {
            io::Error::other(t!("后台还在运行，它的终端还活着，不能换库；先退出后台再试"))
        })?;
        locks.push(file);
    }
    let dir = root.join(DIR);
    let broken = root.join("workbench.sqlite");
    let work = Partial::new(&dir)?;
    fs::copy(dir.join(backup.name()), &work.0)?;
    let mut db = Connection::open(&work.0).map_err(db_error)?;
    supported_version(&db)?;
    let receipts = match broken.try_exists()? {
        true => Some(last_receipts(&broken)),
        false => None,
    };
    let receipts_lost = match &receipts {
        Some(Err(e)) => {
            log::warn!("receipts of the database being replaced: {e}");
            true
        }
        _ => false,
    };
    settle(&mut db, receipts.and_then(Result::ok).unwrap_or_default())?;
    db.close().map_err(|(_, e)| db_error(e))?;
    check(root, &work.0)?;
    let kept = swap(&broken, &work.0)?;
    Ok(Restored {
        kept,
        receipts_lost,
    })
}

#[derive(Default)]
struct Receipts {
    revision: i64,
    rows: Vec<(String, String, i64, Option<Vec<u8>>)>,
}

/// Read-only, so the database that broke stays byte for byte what it was.
fn last_receipts(broken: &Path) -> io::Result<Receipts> {
    let db =
        Connection::open_with_flags(broken, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(db_error)?;
    db.busy_timeout(BUSY).map_err(db_error)?;
    let revision = db
        .query_row("SELECT revision FROM meta WHERE id=1", [], |r| r.get(0))
        .map_err(db_error)?;
    let mut q = db
        .prepare(
            "SELECT client,id,at,digest FROM requests LEFT JOIN request_intents USING(client,id)",
        )
        .map_err(db_error)?;
    let rows = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(db_error)?;
    let rows = rows.collect::<Result<_, _>>().map_err(db_error)?;
    Ok(Receipts { revision, rows })
}

/// A request made after the copy may have typed into a terminal or opened one, and its
/// change is not in the copy: sent again it is neither run twice nor reported done, but
/// answered "not known, look first". One the copy already has keeps its own answer.
fn settle(db: &mut Connection, last: Receipts) -> io::Result<()> {
    let tx = db.transaction().map_err(db_error)?;
    for (client, id, at, digest) in last.rows {
        let added = tx
            .execute(
                "INSERT OR IGNORE INTO requests VALUES(?1,?2,?3,?4)",
                params![client, id, at, super::requests::STARTED],
            )
            .map_err(db_error)?;
        if let (1, Some(digest)) = (added, digest) {
            tx.execute(
                "INSERT INTO request_intents VALUES(?1,?2,?3)",
                params![client, id, digest],
            )
            .map_err(db_error)?;
        }
    }
    tx.execute(
        "UPDATE meta SET revision=MAX(revision,?1)+?2 WHERE id=1",
        [last.revision, REVISION_JUMP],
    )
    .map_err(db_error)?;
    tx.commit().map_err(db_error)
}

/// A second name for the old database first, then its side files, then one rename over it:
/// there is a database at every step, and never the new one beside the old one's log, which
/// SQLite would play into it. Stopped in between, the old one is whole under its new name.
fn swap(broken: &Path, new: &Path) -> io::Result<Option<PathBuf>> {
    let there = broken.try_exists()?;
    let stamp = jiff::Timestamp::now().strftime("%Y-%m-%dT%H%M%SZ");
    let kept = broken.with_file_name(format!("workbench.broken-{stamp}.sqlite"));
    if kept.try_exists()? {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    if there && fs::hard_link(broken, &kept).is_err() {
        // A file system without second names.
        fs::copy(broken, &kept).inspect_err(|_| {
            let _ = fs::remove_file(&kept);
        })?;
    }
    let mut moved: Vec<(PathBuf, PathBuf)> = vec![];
    let mut done = Ok(());
    for side in ["-wal", "-shm"] {
        let (from, to) = (beside(broken, side), beside(&kept, side));
        match fs::rename(&from, &to) {
            Ok(()) => moved.push((from, to)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => {
                done = Err(e);
                break;
            }
        }
    }
    if let Err(e) = done.and_then(|()| fs::rename(new, broken)) {
        for (from, to) in moved {
            let _ = fs::rename(to, from);
        }
        if there {
            let _ = fs::remove_file(&kept);
        }
        return Err(e);
    }
    Ok((there || !moved.is_empty()).then_some(kept))
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
