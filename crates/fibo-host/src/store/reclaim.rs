//! Giving `workbench.sqlite`'s free pages back to the disk. SQLite keeps the pages of deleted
//! rows for later inserts, so without this the file only ever stays at its largest (12-03:
//! 1.49 GB, of which 1.28 GB free). Once, a VACUUM switches it to incremental auto-vacuum;
//! from then on an hourly pass hands back what was freed since.
use super::db_error;
use rusqlite::Connection;
use std::{io, path::Path, thread, time::Duration};

/// `PRAGMA auto_vacuum` value for incremental.
const INCREMENTAL: i64 = 2;
/// Fewer free pages than this (10 MB at 4 KiB) are left for the next inserts to take.
const KEEP_FREE: i64 = 2560;
/// Pages moved per statement: each holds the write lock only for this many.
const STEP: i64 = 1024;
/// Between steps, so the host's own writes get in.
const PAUSE: Duration = Duration::from_millis(20);
/// After start, so the first pass does not compete with startup and the first scan.
const FIRST: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(3600);
/// A write-ahead log larger than this is cut back. Automatic checkpoints keep it near 4 MB;
/// one large transaction leaves the file at that size for good (12-22: 195 MB, 3 MB in use).
const KEEP_WAL: u64 = 16 << 20;
const WAL_TRIES: usize = 20;
const BUSY: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Reclaimed {
    /// Switched to incremental by a full VACUUM, which also dropped every free page.
    Converted,
    /// Pages handed back by incremental vacuum.
    Pages(i64),
    Nothing,
}

fn pragma(db: &Connection, name: &str) -> io::Result<i64> {
    db.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
        .map_err(db_error)
}

/// One pass. The VACUUM rewrites the whole file once (0.8 s for the 12-03 database with
/// 190 MB of rows), so writers on other connections wait for it within their busy timeout.
pub(crate) fn reclaim(db: &Connection) -> io::Result<Reclaimed> {
    if pragma(db, "auto_vacuum")? != INCREMENTAL {
        // The mode only takes effect through a VACUUM once a table exists.
        db.execute_batch("PRAGMA auto_vacuum=INCREMENTAL; VACUUM;")
            .map_err(db_error)?;
        if pragma(db, "auto_vacuum")? != INCREMENTAL {
            return Err(io::Error::other(
                "auto_vacuum did not switch to incremental",
            ));
        }
        checkpoint(db)?;
        return Ok(Reclaimed::Converted);
    }
    let mut handed = 0;
    loop {
        let free = pragma(db, "freelist_count")?;
        if free < KEEP_FREE {
            break;
        }
        step(db)?;
        let left = pragma(db, "freelist_count")?;
        if left >= free {
            break;
        }
        handed += free - left;
        thread::sleep(PAUSE);
    }
    if handed == 0 {
        return Ok(Reclaimed::Nothing);
    }
    checkpoint(db)?;
    Ok(Reclaimed::Pages(handed))
}

/// Hands back up to `STEP` pages. SQLite frees one page per step of this statement:
/// stepping it once (`execute_batch`) hands back a single page, so it runs to the end.
fn step(db: &Connection) -> io::Result<()> {
    let mut statement = db
        .prepare(&format!("PRAGMA incremental_vacuum({STEP})"))
        .map_err(db_error)?;
    let mut rows = statement.raw_query();
    while rows.next().map_err(db_error)?.is_some() {}
    Ok(())
}

/// The file shrinks when the WAL holding the move is copied back. PASSIVE never waits on the
/// host's readers or writers; what it cannot copy now the next automatic checkpoint does.
fn checkpoint(db: &Connection) -> io::Result<()> {
    db.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))
        .map_err(db_error)
}

/// Cuts the write-ahead log file back to nothing, if no reader or writer is in the way right
/// now. Without a busy timeout: TRUNCATE holds the write lock while it waits for readers, and
/// the host's writes would wait behind it. Whether it did.
fn cut_wal(db: &Connection) -> io::Result<bool> {
    checkpoint(db)?;
    db.busy_timeout(Duration::ZERO).map_err(db_error)?;
    let mut cut = false;
    for _ in 0..WAL_TRIES {
        // Its first column: 1 when something was in the way.
        let busy: i64 = db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
            .map_err(db_error)?;
        cut = busy == 0;
        if cut {
            break;
        }
        thread::sleep(PAUSE);
    }
    db.busy_timeout(BUSY).map_err(db_error)?;
    Ok(cut)
}

fn pass(root: &Path) -> io::Result<()> {
    let file = root.join("workbench.sqlite");
    let size = |file: &Path| std::fs::metadata(file).map_or(0, |m| m.len());
    let before = size(&file);
    let db = Connection::open(&file).map_err(db_error)?;
    db.busy_timeout(BUSY).map_err(db_error)?;
    // As the host's own connections: no fsync for every step.
    db.execute_batch("PRAGMA synchronous=NORMAL;")
        .map_err(db_error)?;
    let started = std::time::Instant::now();
    let emptied = super::trim::trim(&db)?;
    if emptied > 0 {
        log::info!(
            "workbench.sqlite: emptied {emptied} copies of tool output in {} ms",
            started.elapsed().as_millis()
        );
    }
    let started = std::time::Instant::now();
    let done = reclaim(&db)?;
    if done != Reclaimed::Nothing {
        log::info!(
            "reclaim workbench.sqlite: {done:?} {} MB -> {} MB in {} ms",
            before >> 20,
            size(&file) >> 20,
            started.elapsed().as_millis()
        );
    }
    let wal = root.join("workbench.sqlite-wal");
    let held = size(&wal);
    if held > KEEP_WAL && cut_wal(&db)? {
        log::info!(
            "workbench.sqlite-wal: {} MB -> {} MB",
            held >> 20,
            size(&wal) >> 20
        );
    }
    Ok(())
}

/// Runs for as long as the host does. A failed pass (the host held the lock past the busy
/// timeout, say) changes nothing and is tried again on the next one.
pub(crate) fn start(root: &Path) {
    let root = root.to_owned();
    thread::spawn(move || {
        thread::sleep(FIRST);
        loop {
            if let Err(e) = pass(&root) {
                log::warn!("reclaim workbench.sqlite: {e}");
            }
            thread::sleep(EVERY);
        }
    });
}

#[cfg(test)]
#[path = "reclaim_tests.rs"]
mod tests;
