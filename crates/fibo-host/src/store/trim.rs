//! Emptying the tool output that builds before 2026-12-22 copied into `session_records`.
//! Nothing reads it back: what a call returned is read from its log line, by the row's place.
//! Once every old log was read back for search it was two thirds of the text in a 1.36 GB
//! database. `content::save_records` no longer writes it; this goes over the rows already
//! there once, a few at a time, and remembers how far it got.
//!
//! The rows of a step are taken out and put back at the table's end. Emptied where they are,
//! they leave every page partly full and the file keeps most of its size (1359 MB -> 1115 MB,
//! against 716 MB for a VACUUM, which holds the write lock throughout). Taken out, whole pages
//! come free: the next steps fill them and `reclaim` returns the rest.
use super::db_error;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use std::{io, thread, time::Duration};

/// Rows looked at per transaction: each holds the write lock only for this many.
const STEP: i64 = 250;
/// Between steps that wrote, so the host's own writes get in.
const PAUSE: Duration = Duration::from_millis(10);

/// Goes on from the last row looked at to the last there is now. New rows get larger rowids,
/// so a pass reads only what was added since, including by an older build run in between, and
/// once more the rows the pass before put back. Returns how many rows it emptied.
pub(super) fn trim(db: &Connection) -> io::Result<usize> {
    prepare(db)?;
    let until: i64 = db
        .query_row(
            "SELECT coalesce(max(rowid),0) FROM session_records",
            [],
            |r| r.get(0),
        )
        .map_err(db_error)?;
    let mut emptied = 0;
    while let Some(n) = step(db, until)? {
        emptied += n;
        if n > 0 {
            thread::sleep(PAUSE);
        }
    }
    Ok(emptied)
}

pub(super) fn prepare(db: &Connection) -> io::Result<()> {
    db.execute_batch(
        "PRAGMA temp_store=MEMORY;
         CREATE TABLE IF NOT EXISTS records_trimmed(id INTEGER PRIMARY KEY CHECK(id=1), upto INTEGER NOT NULL);
         CREATE TEMP TABLE IF NOT EXISTS moving AS SELECT * FROM session_records LIMIT 0;",
    )
    .map_err(db_error)
}

/// One transaction: the next `STEP` rows and the new place together. `None`: caught up.
/// A stretch with nothing to empty is left where it is.
fn step(db: &Connection, until: i64) -> io::Result<Option<usize>> {
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(db_error)?;
    let run = |sql: &str, range: &[i64]| {
        tx.prepare_cached(sql)
            .and_then(|mut q| q.execute(rusqlite::params_from_iter(range)))
            .map_err(db_error)
    };
    let from: i64 = tx
        .query_row("SELECT upto FROM records_trimmed WHERE id=1", [], |r| {
            r.get(0)
        })
        .optional()
        .map_err(db_error)?
        .unwrap_or(0);
    let (upto, full): (Option<i64>, i64) = tx
        .prepare_cached(
            "SELECT max(rowid), coalesce(sum(kind='tool_result' AND text<>''),0) FROM
             (SELECT rowid,kind,text FROM session_records WHERE rowid>?1 AND rowid<=?2 ORDER BY rowid LIMIT ?3)",
        )
        .map_err(db_error)?
        .query_row(params![from, until, STEP], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(db_error)?;
    let Some(upto) = upto else {
        return Ok(None);
    };
    if full > 0 {
        let range = [from, upto];
        // Past every row there was, also when these are the last: SQLite would give their
        // freed rowids out again, to rows this then takes for ones already looked at.
        let last: i64 = tx
            .query_row("SELECT max(rowid) FROM session_records", [], |r| r.get(0))
            .map_err(db_error)?;
        run(
            "INSERT INTO moving SELECT * FROM session_records WHERE rowid>?1 AND rowid<=?2 ORDER BY rowid",
            &range,
        )?;
        run("UPDATE moving SET text='' WHERE kind='tool_result'", &[])?;
        run(
            "DELETE FROM session_records WHERE rowid>?1 AND rowid<=?2",
            &range,
        )?;
        run(
            "INSERT INTO session_records(rowid,path,inode,offset,ordinal,at,kind,text,call_id,exit_code)
             SELECT ?1+rowid,path,inode,offset,ordinal,at,kind,text,call_id,exit_code FROM moving ORDER BY rowid",
            &[last],
        )?;
        run("DELETE FROM moving", &[])?;
    }
    run(
        "INSERT OR REPLACE INTO records_trimmed VALUES(1,?1)",
        &[upto],
    )?;
    tx.commit().map_err(db_error)?;
    Ok(Some(full as usize))
}

#[cfg(test)]
#[path = "trim_tests.rs"]
mod tests;
