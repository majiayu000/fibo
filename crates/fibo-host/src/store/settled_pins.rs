//! Once per database: the pins of conversations already called done or given up come off.
//! Marking one does that now (`fibo_core::model` pins); builds before 2026-12-24 kept them.
//! Not at every start: a pin put back on a done conversation is there because you want it.
use super::db_error;
use rusqlite::Connection;
use std::io;

/// Whether this start is the one that drops them. Part of the startup transaction, so a
/// start that is rolled back leaves it to the next.
pub(super) fn due(db: &Connection) -> io::Result<bool> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS settled_pins_dropped (id INTEGER PRIMARY KEY CHECK(id=1));",
    )
    .map_err(db_error)?;
    db.execute("INSERT OR IGNORE INTO settled_pins_dropped VALUES(1)", [])
        .map(|added| added == 1)
        .map_err(db_error)
}

#[cfg(test)]
mod tests {
    use super::super::Store;
    use fibo_core::model::*;

    const IDS: [&str; 4] = ["done", "given-up", "todo-closed", "open"];

    fn pins(w: &Workspace) -> Vec<&str> {
        let pins = w.pinned_terminals.as_ref().unwrap();
        pins.iter().map(String::as_str).collect()
    }

    /// A workspace as an older host left it: everything pinned, whatever became of it.
    fn old_workspace(blank: &Workspace) -> Workspace {
        let mut w = blank.clone();
        w.spaces.push(Space {
            id: "s".into(),
            name: "s".into(),
            cwd: "/tmp".into(),
        });
        w.tasks.push(Task {
            id: "todo".into(),
            space: "s".into(),
            title: "todo".into(),
            description: String::new(),
            acceptance: vec![],
            agent: Agent::Claude,
        });
        w.task_outcomes.insert("todo".into(), Outcome::Completed);
        for id in IDS {
            w.terminals.push(Terminal {
                id: id.into(),
                space: "s".into(),
                argv: vec!["/bin/sh".into()],
                cwd: "/tmp".into(),
                pid: Some(1),
                state: ProcessState::Running,
                exit_code: None,
                error: None,
            });
            let session = AgentSession {
                id: format!("session-{id}"),
                runtime: Agent::Claude,
                cli_session_id: id.into(),
                terminal: Some(id.into()),
                current: true,
                task: (id == "todo-closed").then(|| "todo".into()),
                outcome: match id {
                    "done" => Outcome::Completed,
                    "given-up" => Outcome::Abandoned,
                    _ => Outcome::Open,
                },
                updated: 1,
                cwd: "/tmp".into(),
                transcript: "/fixture".into(),
                binding: None,
                name: String::new(),
            };
            w.agent_sessions.push(session.into());
        }
        w.pinned_terminals = Some(IDS.map(String::from).to_vec());
        w
    }

    #[test]
    fn pins_left_on_done_conversations_come_off_once() {
        let root = std::env::temp_dir().join(format!("fibo-pins-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        // Handed over alive by the host before, as an update does.
        let kept = IDS.map(String::from).into();
        let (mut store, blank) = Store::open(&root).unwrap();
        store.save(&blank, &old_workspace(&blank)).unwrap();
        store
            .0
            .execute_batch("DROP TABLE settled_pins_dropped")
            .unwrap();
        drop(store);

        // A start that never took over changes nothing and does not use up the pass.
        let candidate = Store::begin_startup(&root).unwrap();
        assert_eq!(pins(&candidate.prepare_keeping(&kept).unwrap()), ["open"]);
        drop(candidate);
        let (preflight, before) = Store::open_existing_for_handoff(&root, &kept).unwrap();
        assert_eq!(pins(&before), IDS);
        drop(preflight);

        let (mut store, first) = Store::open_keeping(&root, &kept).unwrap();
        assert_eq!(pins(&first), ["open"]);
        // Pinned again on purpose, a done conversation keeps its pin over the next restart.
        let mut again = first.clone();
        let id = "done".to_owned();
        again.edit(Edit::PinTerminal { id, pinned: true }).unwrap();
        store.save(&first, &again).unwrap();
        drop(store);
        let (store, second) = Store::open_keeping(&root, &kept).unwrap();
        assert_eq!(pins(&second), ["open", "done"]);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}
