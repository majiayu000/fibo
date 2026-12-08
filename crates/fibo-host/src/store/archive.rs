//! Rows the host left out of memory (`fibo_core::retention`), read back one at a time when
//! their conversation moves again. Loading reads the same rows the same way.
use super::{db_error, enum_value, Store};
use fibo_core::model::{Agent, AgentSession, Outcome, Terminal, Workspace};
use rusqlite::{params, OptionalExtension, Row};
use std::collections::HashSet;
use std::io;

pub(super) const SESSIONS: &str = "SELECT a.id,a.runtime,a.cli_session_id,a.terminal_id,a.is_current,a.task_id,a.outcome,a.deferred_reason,a.deferred_until,a.updated,a.cwd,a.transcript,b.evidence,n.name FROM agent_sessions a LEFT JOIN agent_bindings b ON b.session_id=a.id LEFT JOIN session_names n ON n.session_id=a.id";
pub(super) const TERMINALS: &str =
    "SELECT id,space_id,argv,cwd,pid,process_state,exit_code,error FROM terminals";

// Layout, pins and active terminals all hold conversations regardless of age.
const OCCUPIED: &str = "WITH occupied(id) AS (
    SELECT id FROM terminals WHERE process_state IN ('Starting','Running','Draining')
    UNION SELECT terminal_id FROM tab_layout_nodes WHERE terminal_id IS NOT NULL
    UNION SELECT terminal_id FROM pinned_terminals
    UNION SELECT value FROM json_each(?2)
)";

/// A row of `SESSIONS`, with names kept in their own table.
pub(super) fn session(r: &Row) -> io::Result<AgentSession> {
    let kind: String = r.get(6).map_err(db_error)?;
    let outcome = match kind.as_str() {
        "Open" => Outcome::Open,
        "Completed" => Outcome::Completed,
        "Abandoned" => Outcome::Abandoned,
        "Deferred" => Outcome::Deferred {
            reason: r.get(7).map_err(db_error)?,
            until: u64::try_from(r.get::<_, i64>(8).map_err(db_error)?).map_err(db_error)?,
        },
        _ => return Err(io::Error::other("unknown stored outcome")),
    };
    Ok(AgentSession {
        id: r.get(0).map_err(db_error)?,
        runtime: enum_value(r.get(1).map_err(db_error)?)?,
        cli_session_id: r.get(2).map_err(db_error)?,
        terminal: r.get(3).map_err(db_error)?,
        current: r.get(4).map_err(db_error)?,
        task: r.get(5).map_err(db_error)?,
        outcome,
        updated: u64::try_from(r.get::<_, i64>(9).map_err(db_error)?).map_err(db_error)?,
        cwd: r.get(10).map_err(db_error)?,
        transcript: r.get(11).map_err(db_error)?,
        binding: r
            .get::<_, Option<String>>(12)
            .map_err(db_error)?
            .map(enum_value)
            .transpose()?,
        name: r
            .get::<_, Option<String>>(13)
            .map_err(db_error)?
            .unwrap_or_default(),
    })
}

/// A row of `TERMINALS`.
pub(super) fn terminal(r: &Row) -> io::Result<Terminal> {
    let argv: String = r.get(2).map_err(db_error)?;
    Ok(Terminal {
        id: r.get(0).map_err(db_error)?,
        space: r.get(1).map_err(db_error)?,
        argv: serde_json::from_str(&argv).map_err(db_error)?,
        cwd: r.get(3).map_err(db_error)?,
        pid: r.get(4).map_err(db_error)?,
        state: enum_value(r.get(5).map_err(db_error)?)?,
        exit_code: r.get(6).map_err(db_error)?,
        error: r.get(7).map_err(db_error)?,
    })
}

impl Store {
    /// Load a superset of the working conversations before allocating their cards.
    /// The final retention sweep still decides what stays. A conversation can ask
    /// for input only in an open tab. Active terminals must be read before startup
    /// can mark them interrupted. A recovery marker's session must be read so the
    /// sweep can retire the marker when that session is archived.
    pub(super) fn load_working_rows(
        &self,
        w: &mut Workspace,
        kept: &HashSet<String>,
        cutoff: Option<i64>,
    ) -> io::Result<()> {
        let kept = serde_json::to_string(kept).map_err(db_error)?;
        let mut stmt = self
            .0
            .prepare(&format!(
                "{OCCUPIED}
                {SESSIONS}
                WHERE ?1 IS NULL OR a.is_current OR a.updated >= ?1 OR a.outcome = 'Deferred'
                    OR a.terminal_id IN occupied
                    OR a.id IN (SELECT session_id FROM lost_agents WHERE session_id IS NOT NULL)
                    OR (a.task_id IS NOT NULL AND NOT EXISTS (
                        SELECT 1 FROM task_outcomes
                        WHERE task_id = a.task_id AND outcome IN ('\"Completed\"','\"Abandoned\"')
                    ))
                    OR EXISTS (
                        SELECT 1 FROM session_content c
                        WHERE c.path = a.transcript AND c.updated >= ?1
                    )
                ORDER BY a.rowid"
            ))
            .map_err(db_error)?;
        // The projection's stored update timestamp is written with the projection itself.
        // A recently reused path can admit an extra row; loading its card still checks ownership.
        let mut rows = stmt.query(params![cutoff, kept]).map_err(db_error)?;
        while let Some(row) = rows.next().map_err(db_error)? {
            w.agent_sessions.push(session(row)?.into());
        }

        let referenced: HashSet<_> = w
            .agent_sessions
            .iter()
            .filter_map(|s| s.terminal.as_ref())
            .collect();
        let referenced = serde_json::to_string(&referenced).map_err(db_error)?;
        let mut stmt = self
            .0
            .prepare(&format!(
                "{OCCUPIED}
                {TERMINALS}
                WHERE ?1 IS NULL OR id IN occupied
                    OR id IN (SELECT terminal_id FROM lost_agents)
                    OR id IN (SELECT value FROM json_each(?3))
                ORDER BY rowid"
            ))
            .map_err(db_error)?;
        let mut rows = stmt
            .query(params![cutoff, kept, referenced])
            .map_err(db_error)?;
        while let Some(row) = rows.next().map_err(db_error)? {
            w.terminals.push(terminal(row)?);
        }
        Ok(())
    }

    /// The stored row of this CLI conversation, with its name.
    pub fn stored_session(&self, runtime: Agent, cli: &str) -> io::Result<Option<AgentSession>> {
        let sql = format!("{SESSIONS} WHERE a.runtime=?1 AND a.cli_session_id=?2");
        let runtime = super::enum_name(&runtime)?;
        self.0
            .query_row(&sql, params![runtime, cli], |r| Ok(session(r)))
            .optional()
            .map_err(db_error)?
            .transpose()
    }
    pub fn stored_terminal(&self, id: &str) -> io::Result<Option<Terminal>> {
        self.0
            .query_row(&format!("{TERMINALS} WHERE id=?1"), [id], |r| {
                Ok(terminal(r))
            })
            .optional()
            .map_err(db_error)?
            .transpose()
    }

    pub(crate) fn expired_shell_recovery(&self, cutoff: u64) -> io::Result<HashSet<String>> {
        let cutoff = i64::try_from(cutoff).map_err(db_error)?;
        let mut statement = self
            .0
            .prepare("SELECT terminal_id FROM lost_shell_since WHERE interrupted_at <= ?1")
            .map_err(db_error)?;
        let rows = statement
            .query_map([cutoff], |row| row.get(0))
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::model::ProcessState;

    #[test]
    fn startup_only_materializes_candidate_rows_from_an_existing_workspace() {
        let root = std::env::temp_dir().join(format!("kl-cold-archive-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::begin_startup(&root).unwrap();
        crate::log_index::Index::create_schema(store.startup_connection()).unwrap();
        let db = store.startup_connection();
        db.execute_batch(
            "INSERT INTO spaces VALUES('s','Space','/tmp');
             INSERT INTO terminals VALUES('cold','s','[\"/bin/sh\"]','/tmp',NULL,'Exited',0,NULL);
             INSERT INTO terminals VALUES('lost','s','[\"/bin/sh\"]','/tmp',NULL,'Interrupted',NULL,NULL);
             INSERT INTO terminals VALUES('for-card','s','[\"/bin/sh\"]','/tmp',NULL,'Exited',0,NULL);
             INSERT INTO terminals VALUES('visible','s','[\"/bin/sh\"]','/tmp',17,'Running',NULL,NULL);
             INSERT INTO terminals VALUES('pinned','s','[\"/bin/sh\"]','/tmp',NULL,'Exited',0,NULL);
             INSERT INTO tabs VALUES('tab','s',NULL,'',0);
             INSERT INTO tab_layout_nodes VALUES('tab','','visible',NULL,NULL);
             INSERT INTO tab_order VALUES('tab',0);
             INSERT INTO pinned_terminals VALUES('pinned',0);
             INSERT INTO tasks VALUES('open','s','Open','', 'Claude');
             INSERT INTO tasks VALUES('done','s','Done','', 'Claude');
             INSERT INTO task_outcomes VALUES('done','\"Completed\"');
             INSERT INTO lost_agents VALUES('pinned',NULL);",
        )
        .unwrap();
        let cutoff = 1_000_000;
        for (id, terminal, current, task, outcome, updated) in [
            ("archive", Some("cold"), false, Some("done"), "Completed", 1),
            (
                "recoverable",
                Some("lost"),
                false,
                Some("done"),
                "Completed",
                1,
            ),
            ("below", None, false, None, "Open", cutoff - 1),
            ("boundary", None, false, None, "Open", cutoff),
            ("projected", Some("for-card"), false, None, "Open", 1),
            ("working", Some("visible"), true, None, "Open", 1),
            ("awaiting", None, false, Some("open"), "Open", 1),
            ("deferred", None, false, None, "Deferred", 1),
        ] {
            db.execute(
                "INSERT INTO agent_sessions VALUES(?1,'Claude',?1,?2,?3,?4,?5,
                     '',20,?6,'/tmp',?1 || '.jsonl')",
                params![id, terminal, current, task, outcome, updated],
            )
            .unwrap();
        }
        db.execute("INSERT INTO lost_agents VALUES('lost','recoverable')", [])
            .unwrap();
        db.execute("INSERT INTO session_content VALUES('projected.jsonl','Projected','Completed',?1,'{}','{}')", [cutoff])
            .unwrap();
        db.execute(
            "INSERT INTO session_names VALUES('archive','Archived name')",
            [],
        )
        .unwrap();
        db.pragma_update(None, "user_version", 0).unwrap();
        store.finish_startup().unwrap();
        drop(store);

        let store = Store::begin_startup(&root).unwrap();
        let w = store
            .prepare_keeping_at(&HashSet::new(), Some(cutoff))
            .unwrap();
        let sessions: Vec<_> = w.agent_sessions.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            sessions,
            [
                "recoverable",
                "boundary",
                "projected",
                "working",
                "awaiting",
                "deferred"
            ]
        );
        let terminals: Vec<_> = w.terminals.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(terminals, ["lost", "for-card", "visible", "pinned"]);
        assert_eq!(w.terminals[2].state, ProcessState::Interrupted);
        assert_eq!(w.lost_agents["lost"].as_deref(), Some("recoverable"));
        assert_eq!(w.lost_agents["visible"].as_deref(), Some("working"));
        assert_eq!(w.lost_agents["pinned"], None);
        let archived = store
            .stored_session(Agent::Claude, "archive")
            .unwrap()
            .unwrap();
        assert_eq!(archived.name, "Archived name");
        assert_eq!(archived.task.as_deref(), Some("done"));
        assert_eq!(archived.outcome, Outcome::Completed);
        assert!(store.stored_terminal("cold").unwrap().is_some());
        store.finish_startup().unwrap();
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}
