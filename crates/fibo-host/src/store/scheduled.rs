//! What waits to be done later (`Workspace::scheduled`), in a table of its own: a host from
//! before it neither reads nor writes it, so going back to one stops the sending and a newer
//! one picks the entries up again. The schema version stays (docs/decisions/
//! 2026-12-02-workspace-schema-version.md): no old table means something else now.
use super::db_error;
use fibo_core::model::{Scheduled, Workspace};
use rusqlite::{params, Connection};
use std::io;

pub(super) const TABLE: &str =
    "CREATE TABLE IF NOT EXISTS scheduled (id TEXT PRIMARY KEY, entry TEXT NOT NULL);";

/// Always Some: windows read None as a host that does none of it. An entry this build cannot
/// read is left out and its row left alone; nothing acts on what it does not understand.
pub(super) fn load(db: &Connection, w: &mut Workspace, there: bool) -> io::Result<()> {
    let all = w.scheduled.insert(Default::default());
    if !there {
        return Ok(());
    }
    let mut statement = db
        .prepare("SELECT id,entry FROM scheduled")
        .map_err(db_error)?;
    let rows = statement
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(db_error)?;
    for row in rows {
        let (id, entry) = row.map_err(db_error)?;
        if let Ok(entry) = serde_json::from_str::<Scheduled>(&entry) {
            all.insert(id, entry);
        }
    }
    Ok(())
}

pub(super) fn save(db: &Connection, before: &Workspace, w: &Workspace) -> io::Result<()> {
    if before.scheduled == w.scheduled {
        return Ok(());
    }
    let kept = |w: &Workspace, id: &str| w.scheduled.as_ref().and_then(|s| s.get(id)).cloned();
    for id in before.scheduled.iter().flat_map(|s| s.keys()) {
        if kept(w, id).is_none() {
            db.execute("DELETE FROM scheduled WHERE id=?1", [id])
                .map_err(db_error)?;
        }
    }
    for (id, entry) in w.scheduled.iter().flatten() {
        if kept(before, id).as_ref() != Some(entry) {
            db.execute(
                "INSERT OR REPLACE INTO scheduled VALUES(?1,?2)",
                params![id, serde_json::to_string(entry).map_err(db_error)?],
            )
            .map_err(db_error)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use fibo_core::model::{Scheduled, Step, Work};

    #[test]
    fn entries_read_back_and_another_builds_row_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("kl-sched-store-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut db, before) = Store::open(&dir).unwrap();
        assert_eq!(before.scheduled, Some(Default::default()));
        let entry = Scheduled {
            work: Work::Continue {
                session: "a".into(),
                terminal: "t".into(),
                turn: "k".into(),
            },
            armed: 1,
            due: 2,
            step: Step::Waiting {
                hold: None,
                again: 0,
                tried: Some(3),
            },
        };
        let mut after = before.clone();
        (after.scheduled.as_mut().unwrap()).insert("a".into(), entry.clone());
        db.save(&before, &after).unwrap();
        // A newer build's kind of work, met by this one after going back.
        db.0.execute(
            "INSERT INTO scheduled VALUES('b','{\"work\":{\"Brew\":{}}}')",
            [],
        )
        .unwrap();
        drop(db);
        let (mut db, loaded) = Store::open(&dir).unwrap();
        assert_eq!(loaded.scheduled, after.scheduled);
        let mut gone = loaded.clone();
        gone.scheduled.as_mut().unwrap().remove("a");
        db.save(&loaded, &gone).unwrap();
        let left: Vec<String> =
            db.0.prepare("SELECT id FROM scheduled")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
        assert_eq!(left, ["b"]);
        // A host from before the table, about to hand over: read without creating it.
        db.0.execute_batch("DROP TABLE scheduled").unwrap();
        drop(db);
        let (_, old) = Store::open_existing_for_handoff(&dir, &Default::default()).unwrap();
        assert_eq!(old.scheduled, Some(Default::default()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
