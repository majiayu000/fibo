//! The steps todos are cut into (`Workspace::task_steps`), one row a step in a table of its
//! own, as `scheduled` is: a host from before it neither reads nor writes it, and a newer
//! one finds them again. The schema version stays (docs/decisions/
//! 2026-12-02-workspace-schema-version.md).
use super::db_error;
use fibo_core::model::{TaskStep, Workspace};
use rusqlite::{params, Connection};
use std::collections::BTreeMap;
use std::io;

pub(super) const TABLE: &str = "CREATE TABLE IF NOT EXISTS task_steps (
    task_id TEXT NOT NULL, name TEXT NOT NULL, position INTEGER NOT NULL, step TEXT NOT NULL,
    PRIMARY KEY (task_id, name));";

/// Always Some: windows and `fibo step` read None as a host without steps. A row this build
/// cannot read is left out and left alone.
pub(super) fn load(db: &Connection, w: &mut Workspace, there: bool) -> io::Result<()> {
    let all = w.task_steps.insert(Default::default());
    if !there {
        return Ok(());
    }
    let mut statement = db
        .prepare("SELECT task_id,step FROM task_steps ORDER BY task_id,position")
        .map_err(db_error)?;
    let rows = statement
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(db_error)?;
    for row in rows {
        let (task, step) = row.map_err(db_error)?;
        if let Ok(step) = serde_json::from_str::<TaskStep>(&step) {
            all.entry(task).or_default().push(step);
        }
    }
    Ok(())
}

pub(super) fn save(db: &Connection, before: &Workspace, w: &Workspace) -> io::Result<()> {
    if before.task_steps == w.task_steps {
        return Ok(());
    }
    let (old, new) = (rows(before), rows(w));
    for (task, name) in old.keys().filter(|key| !new.contains_key(*key)) {
        db.execute(
            "DELETE FROM task_steps WHERE task_id=?1 AND name=?2",
            [task, name],
        )
        .map_err(db_error)?;
    }
    for (key @ (task, name), row @ (position, step)) in &new {
        if old.get(key) != Some(row) {
            db.execute(
                "INSERT OR REPLACE INTO task_steps VALUES(?1,?2,?3,?4)",
                params![
                    task,
                    name,
                    i64::try_from(*position).map_err(db_error)?,
                    serde_json::to_string(step).map_err(db_error)?
                ],
            )
            .map_err(db_error)?;
        }
    }
    Ok(())
}

type Rows<'a> = BTreeMap<(&'a str, &'a str), (usize, &'a TaskStep)>;
fn rows(w: &Workspace) -> Rows<'_> {
    (w.task_steps.iter().flatten())
        .flat_map(|(task, steps)| {
            (steps.iter().enumerate()).map(move |(i, s)| ((task.as_str(), s.name.as_str()), (i, s)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use fibo_core::model::{StepChange, StepMark, StepRef};

    #[test]
    fn steps_read_back_and_another_builds_row_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("kl-steps-store-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut db, before) = Store::open(&dir).unwrap();
        assert_eq!(before.task_steps, Some(Default::default()));
        let mut after = before.clone();
        after.spaces = fibo_core::sample::every_state().spaces;
        after.tasks = fibo_core::sample::every_state().tasks;
        let mut set = |step: &str, changes| {
            (after.edit(Edit::SetTaskStep {
                task: "task".into(),
                step: step.into(),
                from: None,
                changes,
                ways: vec![],
            }))
            .unwrap()
        };
        let on = StepRef {
            task: "task".into(),
            step: "第二".into(),
        };
        set("第二", vec![]);
        set("第一", vec![StepChange::After(vec![on])]);
        set(
            "第三",
            vec![StepChange::Mark(StepMark::Waits("批准".into()))],
        );
        db.save(&before, &after).unwrap();
        // A newer build's kind of mark, met by this one after going back.
        db.0.execute(
            "INSERT INTO task_steps VALUES('task','新的',3,'{\"name\":\"新的\",\"at\":1,\"mark\":{\"Brews\":\"茶\"}}')",
            [],
        )
        .unwrap();
        drop(db);
        let (mut db, loaded) = Store::open(&dir).unwrap();
        assert_eq!(loaded.task_steps, after.task_steps, "in the order added");
        let mut gone = loaded.clone();
        gone.edit(Edit::RemoveTaskStep {
            task: "task".into(),
            step: "第二".into(),
        })
        .unwrap();
        db.save(&loaded, &gone).unwrap();
        drop(db);
        let (db, loaded) = Store::open(&dir).unwrap();
        assert_eq!(loaded.task_steps, gone.task_steps);
        let left: i64 =
            db.0.query_row("SELECT count(*) FROM task_steps", [], |r| r.get(0))
                .unwrap();
        assert_eq!(left, 3, "the row this build cannot read is still there");
        // A host from before the table, about to hand over: read without creating it.
        db.0.execute_batch("DROP TABLE task_steps").unwrap();
        drop(db);
        let (_, old) = Store::open_existing_for_handoff(&dir, &Default::default()).unwrap();
        assert_eq!(old.task_steps, Some(Default::default()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
