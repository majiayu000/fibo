//! What belongs to 总管 as a position (`Workspace::manager_desk`), one row in a table of its
//! own, as `scheduled` is: a host from before it neither reads nor writes it.
use super::db_error;
use fibo_core::model::{ManagerDesk, Workspace};
use rusqlite::{Connection, OptionalExtension};
use std::io;

pub(super) const TABLE: &str =
    "CREATE TABLE IF NOT EXISTS manager_desk (id INTEGER PRIMARY KEY CHECK(id=1), desk TEXT NOT NULL);";

/// Always Some: windows read None as a host from before it. One this build cannot read is an
/// empty one, and said so: what was under way there is not finished by guessing.
pub(super) fn load(db: &Connection, w: &mut Workspace, there: bool) -> io::Result<()> {
    let desk = w.manager_desk.insert(ManagerDesk::default());
    if !there {
        return Ok(());
    }
    let row: Option<String> = db
        .query_row("SELECT desk FROM manager_desk WHERE id=1", [], |r| r.get(0))
        .optional()
        .map_err(db_error)?;
    match row.as_deref().map(serde_json::from_str) {
        Some(Ok(read)) => *desk = read,
        Some(Err(e)) => log::warn!("the manager's desk could not be read: {e}"),
        None => {}
    }
    Ok(())
}

pub(super) fn save(db: &Connection, before: &Workspace, w: &Workspace) -> io::Result<()> {
    if before.manager_desk == w.manager_desk {
        return Ok(());
    }
    let desk = w.manager_desk.clone().unwrap_or_default();
    db.execute(
        "INSERT OR REPLACE INTO manager_desk VALUES(1,?1)",
        [serde_json::to_string(&desk).map_err(db_error)?],
    )
    .map_err(db_error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use fibo_core::layout::Layout;
    use fibo_core::model::{Handover, Manager, ManagerDesk, Space, Tab, MANAGER_SPACE};

    fn handover() -> Handover {
        Handover {
            id: "3f2a9c".into(),
            from: "old".into(),
            to: "new".into(),
            agent: Agent::Codex,
            at: 1,
            until: 121,
            left_out: vec!["t".into()],
            tries: 1,
        }
    }
    fn folder() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("kl-desk-store-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_desk_is_kept_and_one_that_cannot_be_read_is_empty() {
        let dir = folder();
        let (mut db, before) = Store::open(&dir).unwrap();
        assert_eq!(before.manager_desk, Some(ManagerDesk::default()));
        let mut after = before.clone();
        after.manager_desk = Some(ManagerDesk {
            handover: Some(handover()),
            answers: vec![],
            passed_over: vec!["s".into()],
        });
        db.save(&before, &after).unwrap();
        let read = |db: &Store| db.load(&Default::default(), None, true).unwrap();
        assert_eq!(read(&db).manager_desk, after.manager_desk);
        (db.0)
            .execute("UPDATE manager_desk SET desk='{\"handover\":7}'", [])
            .unwrap();
        assert_eq!(read(&db).manager_desk, Some(ManagerDesk::default()));
        // A library from before the table.
        db.0.execute_batch("DROP TABLE manager_desk").unwrap();
        assert_eq!(read(&db).manager_desk, Some(ManagerDesk::default()));
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The host went away in the middle: the terminals are gone with it, and the one that had
    /// not taken over is not the conversation to go on with. A live takeover keeps both.
    #[test]
    fn a_restart_in_the_middle_leaves_the_old_one_in_office() {
        let dir = folder();
        let (mut db, before) = Store::open(&dir).unwrap();
        let mut after = before.clone();
        after.spaces.push(Space {
            id: MANAGER_SPACE.into(),
            name: "总管".into(),
            cwd: "/r/manager".into(),
        });
        for (id, session) in [("old", "s-old"), ("new", "s-new")] {
            let mut terminal = fibo_core::sample::every_state().terminals[0].clone();
            (terminal.id, terminal.space) = (id.into(), MANAGER_SPACE.into());
            terminal.state = ProcessState::Running;
            after.terminals.push(terminal);
            after.tabs.push(Tab {
                id: format!("tab-{id}"),
                space: MANAGER_SPACE.into(),
                default_task: None,
                title: String::new(),
                layout: Some(Layout::Leaf(id.into())),
            });
            let mut s = (*fibo_core::sample::every_state().agent_sessions[0]).clone();
            (s.id, s.cli_session_id) = (session.into(), session.into());
            (s.cwd, s.task, s.current) = ("/r/manager".into(), None, true);
            s.terminal = Some(id.into());
            after.agent_sessions.push(s.into());
        }
        after.manager_desk = Some(ManagerDesk {
            handover: Some(handover()),
            ..Default::default()
        });
        db.save(&before, &after).unwrap();
        drop(db);
        let kept = ["old", "new"].map(String::from).into();
        let (db, taken) = Store::open_keeping(&dir, &kept).unwrap();
        assert_eq!(taken.handover(), Some(&handover()), "a live takeover");
        assert!(matches!(taken.manager(), Manager::Up { terminal, .. } if terminal.id == "old"));
        drop(db);
        let (db, w) = Store::open(&dir).unwrap();
        assert_eq!(w.handover(), None);
        assert_eq!(w.manager_desk.as_ref().unwrap().passed_over, ["s-new"]);
        let own: Vec<_> = (w.tabs.iter())
            .filter(|t| t.space == MANAGER_SPACE)
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(own, ["tab-old"]);
        assert!(matches!(w.manager(), Manager::Down { lost: true, .. }));
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
