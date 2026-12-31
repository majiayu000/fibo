//! Background commands of a CLI only whose screen says some run (`BackgroundCommands::Screen`).
//! Its child processes, matched against its own log, say which, and they get the same
//! judgment as listed shells. Only while a screen says so: nothing polls otherwise.
//! docs/decisions/2026-11-04-background-shell-own-client.md has the rules.
use super::*;
use crate::agents::BackgroundCommands;
use fibo_core::content::{ShellTask, Turn};
use std::path::PathBuf;

/// The process reports the CLI's own id, which can differ from the workspace key.
pub(super) struct Looking {
    pub session: String,
    pub agent: Agent,
    pub cli_id: String,
    pub log: PathBuf,
}

impl Looking {
    /// Cache a negative match only once the command had time to reach a readable log.
    pub(super) fn claims(
        &self,
        pid: u32,
        command: &str,
        claimed: &mut HashMap<(String, u32), bool>,
    ) -> io::Result<bool> {
        let key = (self.session.clone(), pid);
        if let Some(known) = claimed.get(&key) {
            return Ok(*known);
        }
        let ran = crate::cli_commands::log_ran(&self.log, command)?;
        if ran || crate::background_shells::age(pid) > 60 {
            claimed.insert(key, ran);
        }
        Ok(ran)
    }
}

pub(super) fn reports_background(runtime: Agent, tail: &str) -> bool {
    match crate::agents::adapter(runtime).background_commands() {
        BackgroundCommands::Screen(left) => left(tail),
        BackgroundCommands::Hooks => false,
    }
}

impl Host {
    /// A quiet screen, read: does its CLI say a command was left running?
    pub(super) fn screen_background(&mut self, terminal: &str, tail: &str) -> io::Result<()> {
        let left = self
            .workspace
            .current_agent(terminal)
            .is_some_and(|s| reports_background(s.runtime, tail));
        let watch = &mut self.shell_watch;
        if left == watch.on_screen.contains(terminal) {
            return Ok(());
        }
        if left {
            watch.on_screen.insert(terminal.into());
            watch.poke();
        } else {
            watch.on_screen.remove(terminal);
            if let Some(s) = self.workspace.current_agent(terminal) {
                let id = s.id.clone();
                self.shell_watch.forget(&id);
            }
        }
        self.bump_overlay_revision()
    }
    /// Sessions whose log says the turn ended while the screen says a command runs.
    pub(super) fn looking(&self) -> Vec<Looking> {
        self.shell_watch
            .on_screen
            .iter()
            .filter_map(|terminal| self.workspace.current_agent(terminal))
            .filter(|s| self.turn_over(&s.id))
            .map(|s| Looking {
                session: s.id.clone(),
                agent: s.runtime,
                cli_id: s.cli_session_id.clone(),
                log: PathBuf::from(&s.transcript),
            })
            .collect()
    }
    fn turn_over(&self, session: &str) -> bool {
        let content = self.workspace.content.get(session);
        content.is_some_and(|c| c.turn == Turn::Completed)
    }
    /// The commands a screen says `session` left running, for `overlay_shells`. The
    /// footer alone is enough for a note. Keeping the turn open requires a job verdict.
    pub(super) fn found_tasks(&self, terminal: &str, session: &str) -> Option<Vec<ShellTask>> {
        if !self.shell_watch.on_screen.contains(terminal) {
            return None;
        }
        // An interrupted turn can leave a process too. Keep the screen note, but
        // only a completed turn can still be waiting for an identified job.
        self.workspace.content.get(session)?.ended_turn()?;
        let task = |id: &str, job: bool, why: &str| ShellTask {
            id: id.into(),
            description: "后台命令".into(),
            job,
            why: why.into(),
            port: self.shell_watch.port(session, id),
            ended: self.shell_watch.ended(session, id),
        };
        let found = self
            .shell_watch
            .found
            .get(session)
            .filter(|pids| !pids.is_empty() && self.turn_over(session));
        Some(match found {
            Some(f) => f
                .iter()
                .map(|pid| {
                    task(
                        pid,
                        self.shell_watch.job(session, pid),
                        self.shell_watch.why(session, pid),
                    )
                })
                .collect(),
            None => vec![task("screen", false, "屏幕说有后台终端，没对上具体命令")],
        })
    }
    /// A CLI reports `working` for a turn that ended as long as a command runs, server or
    /// not, and its title may spin. The log and the commands know better.
    pub(super) fn keep_ended_turns(&self, w: &mut Workspace) {
        for terminal in &self.shell_watch.on_screen {
            let Some(id) = w.current_agent(terminal).map(|s| s.id.clone()) else {
                continue;
            };
            if !self.turn_over(&id) {
                continue;
            }
            // Only a running one is changed: a copy of every other would be thrown away.
            if let Some(c) = (w.content.get_mut(&id))
                .filter(|c| c.turn == Turn::Running)
                .map(std::sync::Arc::make_mut)
            {
                c.turn = Turn::Completed;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cli_log_read_error_never_claims_a_command_was_absent() {
        let (_, root) = crate::host::tests::fixture();
        let target = Looking {
            session: "s".into(),
            agent: Agent::Codex,
            cli_id: "s".into(),
            log: root.join("delayed.jsonl"),
        };
        let mut claimed = HashMap::new();
        assert!(target.claims(1, "cargo test", &mut claimed).is_err());
        assert!(claimed.is_empty());
        fs::write(&target.log, "cargo test").unwrap();
        assert!(target.claims(1, "cargo test", &mut claimed).unwrap());
        fs::remove_dir_all(root).unwrap();
    }
}
