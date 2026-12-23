//! `Settings::keep_awake` in a table of its own, as `app_sound` is: a host from before it
//! neither reads nor writes it, and the choice is there again under a newer one.
use super::db_error;
use fibo_core::model::Workspace;
use rusqlite::{Connection, OptionalExtension};
use std::io;

pub(super) const TABLE: &str =
    "CREATE TABLE IF NOT EXISTS app_keep_awake (id INTEGER PRIMARY KEY CHECK(id=1), keep_awake INTEGER NOT NULL);";

/// Off until chosen, and where the table is not `there` yet.
pub(super) fn load(db: &Connection, there: bool) -> io::Result<bool> {
    if !there {
        return Ok(false);
    }
    let kept = db.query_row(
        "SELECT keep_awake FROM app_keep_awake WHERE id=1",
        [],
        |r| r.get(0),
    );
    Ok(kept.optional().map_err(db_error)?.unwrap_or(false))
}

pub(super) fn save(db: &Connection, before: &Workspace, w: &Workspace) -> io::Result<()> {
    if before.settings.keep_awake != w.settings.keep_awake {
        db.execute(
            "INSERT INTO app_keep_awake VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET keep_awake=excluded.keep_awake",
            [w.settings.keep_awake],
        )
        .map_err(db_error)?;
    }
    Ok(())
}
