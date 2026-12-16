//! Persist the end of a managed Agent separately from the shell that hosted it.
use super::*;

#[derive(Default)]
pub(super) struct PendingExits {
    sessions: std::collections::HashSet<String>,
    launches: HashMap<String, AgentStart>,
}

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
        let Some(process) = self.agent_pids.remove(&pid) else {
            return launch;
        };
        let id = process.session;
        let before = self.workspace.revision;
        let persisted = self.persist_agent_exit(&id);
        if persisted.is_err() && self.pending_agent_exits.sessions.insert(id) {
            self.wake_exit_retry();
        }
        // The last pid can leave before a failed write is retried. A remaining
        // wrapper can also become unambiguous without changing the stored session.
        let published = if self.workspace.revision == before {
            self.bump_overlay_revision()
        } else {
            Ok(())
        };
        launch.and(persisted).and(published)
    }

    pub(super) fn launch_attempt_exited(
        &mut self,
        terminal: &str,
        start: &AgentStart,
    ) -> io::Result<()> {
        let result = self.persist_launch_exit(terminal, start);
        if result.is_err() {
            self.pending_agent_exits
                .launches
                .insert(terminal.to_owned(), start.clone());
            self.wake_exit_retry();
        }
        result
    }

    pub(super) fn forget_launch_exit(&mut self, terminal: &str) {
        self.pending_agent_exits.launches.remove(terminal);
        self.started_clis
            .retain(|_, start| start.terminal != terminal);
    }

    pub(super) fn retry_agent_exits(&mut self) -> io::Result<()> {
        let mut failure = None;
        for id in std::mem::take(&mut self.pending_agent_exits.sessions) {
            if let Err(error) = self.persist_agent_exit(&id) {
                self.pending_agent_exits.sessions.insert(id);
                failure.get_or_insert(error);
            }
        }
        for (terminal, start) in std::mem::take(&mut self.pending_agent_exits.launches) {
            if let Err(error) = self.persist_launch_exit(&terminal, &start) {
                self.pending_agent_exits.launches.insert(terminal, start);
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }

    fn wake_exit_retry(&self) {
        if let Some(tx) = &self.deadlines {
            let _ = tx.try_send(());
        }
    }

    fn persist_launch_exit(&mut self, terminal: &str, start: &AgentStart) -> io::Result<()> {
        if self.workspace.agent_starts.get(terminal) != Some(start) {
            return Ok(());
        }
        let mut next = self.workspace.clone();
        next.agent_starts.remove(terminal);
        self.commit(next)
    }

    fn persist_agent_exit(&mut self, id: &str) -> io::Result<()> {
        if self.agent_pids.values().any(|other| other.session == id) {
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
    fn a_failed_launch_exit_retries_without_removing_a_replacement_start() {
        let (mut host, root) = super::super::tests::fixture();
        let mut next = host.workspace.clone();
        next.spaces.push(Space {
            id: "space".into(),
            name: "Fixture".into(),
            cwd: "/".into(),
        });
        let old = AgentStart::resuming(Agent::Codex, "old");
        let other = AgentStart::resuming(Agent::Codex, "control");
        for (terminal, pid, start) in [("shell", 10, &old), ("control", 20, &other)] {
            next.terminals.push(Terminal {
                id: terminal.into(),
                space: "space".into(),
                argv: vec![],
                cwd: "/".into(),
                pid: Some(pid),
                state: ProcessState::Running,
                exit_code: None,
                error: None,
            });
            next.agent_starts.insert(terminal.into(), start.clone());
        }
        host.commit(next).unwrap();
        let db = rusqlite::Connection::open(root.join("workbench.sqlite")).unwrap();
        let present = |terminal: &str| {
            db.query_row(
                "SELECT EXISTS (SELECT 1 FROM agent_starts WHERE terminal_id=?1)",
                [terminal],
                |row| row.get::<_, bool>(0),
            )
            .unwrap()
        };
        let refuse = || {
            db.execute_batch(
                "CREATE TRIGGER failed_launch_exit BEFORE DELETE ON agent_starts
                         BEGIN SELECT RAISE(ABORT, 'fixture launch exit failure'); END;",
            )
            .unwrap();
        };
        let unblock = || db.execute_batch("DROP TRIGGER failed_launch_exit").unwrap();

        // An already-observed CLI exits while both terminal shells remain open.
        host.started_clis.insert(
            11,
            launch_probe::StartedCli {
                terminal: "shell".into(),
                start: old.clone(),
                shadowed: false,
            },
        );
        refuse();
        assert!(host.agent_exited(11).is_err());
        assert!(present("shell"));
        unblock();
        host.retry_agent_exits().unwrap();
        assert!(!present("shell"));
        assert!(present("control"));

        // A shell exit mark can fail the same write. Its later retry belongs to that
        // start, even if the same shell now runs a new one.
        let mut next = host.workspace.clone();
        next.agent_starts.insert("shell".into(), old.clone());
        host.commit(next).unwrap();
        refuse();
        assert!(launch_probe::finish_waiting(&mut host, "shell").is_err());
        let replacement = AgentStart::resuming(Agent::Codex, "replacement");
        let mut next = host.workspace.clone();
        next.agent_starts
            .insert("shell".into(), replacement.clone());
        host.commit(next).unwrap();
        unblock();
        host.retry_agent_exits().unwrap();
        assert_eq!(host.workspace.agent_starts.get("shell"), Some(&replacement));

        // A still-in-flight PID observation taken for the old start is also stale.
        host.started_clis.insert(
            12,
            launch_probe::StartedCli {
                terminal: "shell".into(),
                start: old,
                shadowed: false,
            },
        );
        host.agent_exited(12).unwrap();
        assert!(present("shell"));
        assert_eq!(host.workspace.agent_starts.get("shell"), Some(&replacement));
        assert!(present("control"));
        assert!(host
            .workspace
            .terminals
            .iter()
            .all(|terminal| terminal.state == ProcessState::Running));
        drop(db);
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }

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
        next.agent_sessions
            .push(super::super::tests::session("assistant", 10, Some("shell"), true).into());
        host.commit(next).unwrap();
        host.bind_process(11, "shell", "assistant");
        host.bind_process(12, "shell", "assistant");
        host.agent_exited(11).unwrap();
        assert!(host.workspace.current_agent("shell").is_some());

        let db = rusqlite::Connection::open(root.join("workbench.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TRIGGER failed_exit BEFORE UPDATE ON meta
                          BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END;",
        )
        .unwrap();
        assert!(host.agent_exited(12).is_err());
        assert!(host.pending_agent_exits.sessions.contains("assistant"));
        assert!(host.workspace.current_agent("shell").is_some());

        db.execute_batch("DROP TRIGGER failed_exit").unwrap();
        host.bind_process(13, "shell", "assistant");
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
        assert!(host.pending_agent_exits.sessions.is_empty());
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
