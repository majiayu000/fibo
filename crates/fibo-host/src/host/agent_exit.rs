//! Persist the end of a managed Agent separately from the shell that hosted it.
use super::*;

impl Host {
    pub(super) fn agent_exited(&mut self, pid: u32) -> io::Result<()> {
        let launch = launch_probe::cli_exited(self, pid);
        if let Some(terminal) = self
            .unbound_pids
            .remove(&pid)
            .map(|(terminal, _)| terminal)
            .or_else(|| self.unrecorded_pids.remove(&pid))
        {
            self.unhint(&terminal);
            self.publish_status()?;
        }
        // A wrapper's child can exit first. Only exit of the last associated PID changes
        // the session, and a later rebind wins over a previously deferred write.
        let Some(id) = self.agent_pids.remove(&pid) else {
            return launch;
        };
        let persisted = self.persist_agent_exit(&id);
        if persisted.is_err() && self.pending_agent_exits.insert(id) {
            if let Some(tx) = &self.deadlines {
                let _ = tx.try_send(());
            }
        }
        launch.and(persisted)
    }

    pub(super) fn retry_agent_exits(&mut self) -> io::Result<()> {
        let mut failure = None;
        for id in std::mem::take(&mut self.pending_agent_exits) {
            if let Err(error) = self.persist_agent_exit(&id) {
                self.pending_agent_exits.insert(id);
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }

    fn persist_agent_exit(&mut self, id: &str) -> io::Result<()> {
        if self.agent_pids.values().any(|other| other == id) {
            return Ok(());
        }
        let mut next = self.workspace.clone();
        let Some(session) = next
            .agent_sessions
            .iter_mut()
            .find(|s| s.id == id && s.current)
        else {
            return Ok(());
        };
        session.current = false;
        let transcript = session.transcript.clone();
        self.commit(next)?;
        self.released_logs.insert(transcript.clone());
        if let Some(events) = &self.log_events {
            events.file(transcript.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_agent_exit_is_retried_without_ending_the_shell() {
        let (mut host, root) = super::super::tests::fixture();
        let mut next = host.workspace.clone();
        next.spaces.push(Space {
            id: "space".into(),
            name: "Fixture".into(),
            cwd: "/".into(),
        });
        next.terminals.push(Terminal {
            id: "shell".into(),
            space: "space".into(),
            argv: vec![],
            cwd: "/".into(),
            pid: Some(10),
            state: ProcessState::Running,
            exit_code: None,
            error: None,
        });
        next.agent_sessions.push(super::super::tests::session(
            "assistant",
            10,
            Some("shell"),
            true,
        ));
        host.commit(next).unwrap();
        host.agent_pids.insert(11, "assistant".into());
        host.agent_pids.insert(12, "assistant".into());
        host.agent_exited(11).unwrap();
        assert!(host.workspace.current_agent("shell").is_some());

        let db = rusqlite::Connection::open(root.join("workbench.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TRIGGER failed_exit BEFORE UPDATE ON meta
                          BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END;",
        )
        .unwrap();
        assert!(host.agent_exited(12).is_err());
        assert!(host.pending_agent_exits.contains("assistant"));
        assert!(host.workspace.current_agent("shell").is_some());

        db.execute_batch("DROP TRIGGER failed_exit").unwrap();
        host.agent_pids.insert(13, "assistant".into());
        host.retry_agent_exits().unwrap();
        assert!(
            host.workspace.current_agent("shell").is_some(),
            "a new PID still owns it"
        );
        db.execute_batch(
            "CREATE TRIGGER failed_exit BEFORE UPDATE ON meta
                          BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END;",
        )
        .unwrap();
        assert!(host.agent_exited(13).is_err());
        db.execute_batch("DROP TRIGGER failed_exit").unwrap();
        host.retry_agent_exits().unwrap();
        assert!(host.pending_agent_exits.is_empty());
        assert!(host.workspace.current_agent("shell").is_none());
        assert_eq!(host.workspace.terminals[0].state, ProcessState::Running);
        let persisted: bool = db
            .query_row(
                "SELECT is_current FROM agent_sessions WHERE id='assistant'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!persisted);
        drop(db);
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }
}
