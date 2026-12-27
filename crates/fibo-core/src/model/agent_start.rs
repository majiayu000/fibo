//! What the host started a terminal's Agent with, kept as evidence of which conversation
//! the terminal runs until it runs one.
use super::*;

/// How the host was asked to start a terminal's Agent (a phone's 新任务, 接着做 or a todo's
/// 开始, the window's resume): the CLI, the first message its command line hands over, or
/// the conversation it picks back up, in that CLI's own id. A CLI that names no conversation
/// of its own (OpenCode, a shared-daemon Codex) says nothing about which one this terminal
/// runs; the host does, since it started it (`fibo-host` `recognition::launched`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentStart {
    pub agent: Agent,
    /// The first message, exactly as the command line hands it to the CLI (or `fibo run`
    /// types it in once the input shows).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// The conversation it resumes, in the CLI's own id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    /// The history position the user asked to reopen by explicitly continuing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reopen_after: Option<usize>,
    /// When the host started it, seconds since the epoch. The host sets it, whatever the
    /// caller sent: only a conversation begun after it can be the one started.
    #[serde(default)]
    pub at: u64,
}

/// A start that ended before the Agent was ready. A CLI can identify the conversation
/// on its command line and still fail to resume it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndedStart {
    pub start: AgentStart,
    /// None: only its process was seen to end.
    pub exit: Option<i32>,
    /// Codex explicitly reported server shutdown during thread/resume.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub server_shutting_down: bool,
    pub at: u64,
}

impl AgentStart {
    pub fn new(agent: Agent, prompt: Option<String>) -> Self {
        Self {
            agent,
            prompt,
            resume: None,
            reopen_after: None,
            at: 0,
        }
    }
    pub fn resuming(agent: Agent, cli_id: &str) -> Self {
        Self {
            resume: Some(cli_id.to_owned()),
            ..Self::new(agent, None)
        }
    }

    pub fn resumes(&self, session: &AgentSession) -> bool {
        self.agent == session.runtime
            && self.resume.as_deref() == Some(session.cli_session_id.as_str())
    }
}

impl Workspace {
    /// A passive visit opens the terminal without changing the decision. Continue
    /// carries the user's exact decision until the new terminal runs this conversation.
    pub fn resume_start(&self, session: &AgentSession, continuing: bool) -> AgentStart {
        let mut start = AgentStart::resuming(session.runtime, &session.cli_session_id);
        if continuing && matches!(session.outcome, Outcome::Completed | Outcome::Abandoned) {
            start.reopen_after = Some(self.outcome_history.last_position(&session.id));
        }
        start
    }

    /// Apply a delayed Continue once the host has seen the resumed Agent's input.
    /// Consume it even if a later user decision superseded it.
    pub fn confirm_resume(&mut self, terminal: &str, start: &AgentStart) {
        let resumed = self.current_agent(terminal).filter(|session| {
            start.resumes(session) && crate::status::live_terminal(self, session).is_some()
        });
        let Some((position, session)) = start.reopen_after.zip(resumed) else {
            return;
        };
        let reopen = matches!(session.outcome, Outcome::Completed | Outcome::Abandoned)
            && self.outcome_history.last_position(&session.id) == position;
        if reopen {
            let id = session.id.clone();
            self.change_outcome(
                &id,
                Outcome::Open,
                crate::content::now(),
                crate::not_ui!("用户操作"),
            )
            .expect("the resumed conversation exists");
        }
        if let Some(saved) = self.agent_starts.get_mut(terminal) {
            saved.reopen_after = None;
        }
    }

    /// Lets go of the starts that have done their part: their terminal runs a conversation
    /// now, whatever tied it, or has ended. What its Agent was started with says which
    /// conversation came first in it, never which one runs there later.
    pub fn settle_starts(&mut self) {
        if self.agent_starts.is_empty() {
            return;
        }
        let Self {
            agent_starts,
            terminals,
            agent_sessions,
            ..
        } = self;
        agent_starts.retain(|terminal, start| {
            let live = terminals.iter().any(|t| {
                &t.id == terminal
                    && matches!(t.state, ProcessState::Starting | ProcessState::Running)
            });
            live && agent_sessions
                .iter()
                .find(|s| s.current && s.terminal.as_ref() == Some(terminal))
                .is_none_or(|session| start.reopen_after.is_some() && start.resumes(session))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal(id: &str, state: ProcessState) -> Terminal {
        Terminal {
            id: id.into(),
            space: "s".into(),
            argv: vec!["sh".into()],
            cwd: "/w".into(),
            pid: Some(1),
            state,
            exit_code: None,
            error: None,
        }
    }

    #[test]
    fn a_start_lasts_until_its_terminal_runs_a_conversation_or_ends() {
        let mut w = Workspace::default();
        for (id, state) in [
            ("waiting", ProcessState::Running),
            ("starting", ProcessState::Starting),
            ("bound", ProcessState::Running),
            ("ended", ProcessState::Exited),
        ] {
            w.terminals.push(terminal(id, state));
            w.agent_starts
                .insert(id.into(), AgentStart::new(Agent::Codex, Some("x".into())));
        }
        w.agent_starts
            .insert("gone".into(), AgentStart::resuming(Agent::Claude, "c1"));
        w.agent_sessions.push(
            AgentSession {
                id: "a".into(),
                runtime: Agent::Codex,
                cli_session_id: "t".into(),
                terminal: Some("bound".into()),
                current: true,
                task: None,
                outcome: Outcome::Open,
                updated: 1,
                cwd: "/w".into(),
                transcript: "/l.jsonl".into(),
                name: String::new(),
                binding: Some(Binding::Hook),
            }
            .into(),
        );
        w.settle_starts();
        let mut left: Vec<_> = w.agent_starts.keys().cloned().collect();
        left.sort();
        assert_eq!(left, ["starting", "waiting"]);
    }

    #[test]
    fn continuing_reopens_only_the_resumed_conversation_and_the_decision_seen() {
        use crate::sample;
        let mut w = Workspace::default();
        let mut session = sample::every_state().agent_sessions.remove(0);
        session.id = "done".into();
        session.cli_session_id = "original".into();
        session.terminal = Some("resume".into());
        session.current = false;
        session.outcome = Outcome::Completed;
        w.agent_sessions = vec![session];
        w.terminals = vec![terminal("resume", ProcessState::Running)];

        let start = w.resume_start(&w.agent_sessions[0], true);
        assert!(
            w.resume_start(&w.agent_sessions[0], false)
                .reopen_after
                .is_none()
        );
        w.agent_starts.insert("resume".into(), start.clone());
        w.confirm_resume("resume", &start);
        assert!(w.outcome_history.is_empty());

        w.agent_sessions[0].current = true;
        w.agent_sessions[0].cli_session_id = "another".into();
        w.confirm_resume("resume", &start);
        assert!(w.outcome_history.is_empty());

        w.agent_sessions[0].cli_session_id = "original".into();
        w.settle_starts();
        assert!(w.agent_starts.contains_key("resume"));
        w.change_outcome("done", Outcome::Abandoned, 1, "new decision")
            .unwrap();
        w.change_outcome("done", Outcome::Completed, 2, "new decision")
            .unwrap();
        w.confirm_resume("resume", &start);
        assert_eq!(w.agent_sessions[0].outcome, Outcome::Completed);
        assert!(w.agent_starts["resume"].reopen_after.is_none());

        let start = w.resume_start(&w.agent_sessions[0], true);
        w.agent_starts.insert("resume".into(), start.clone());
        w.confirm_resume("resume", &start);
        assert_eq!(w.agent_sessions[0].outcome, Outcome::Open);
        w.settle_starts();
        assert!(w.agent_starts.is_empty());
    }

    /// A workspace an older host wrote has no starts; one this host writes reads back.
    #[test]
    fn starts_are_optional_in_what_is_stored_and_sent() {
        let old: Workspace = serde_json::from_value(serde_json::json!({
            "revision": 1, "spaces": [], "tasks": [], "tabs": [], "terminals": [],
            "agent_sessions": [], "content": {}
        }))
        .unwrap();
        assert!(old.agent_starts.is_empty());
        let start = AgentStart {
            at: 7,
            ..AgentStart::new(Agent::Codex, Some("两行\n任务".into()))
        };
        let back: AgentStart =
            serde_json::from_str(&serde_json::to_string(&start).unwrap()).unwrap();
        assert_eq!(back, start);
        let resumed: AgentStart =
            serde_json::from_str(r#"{"agent":"opencode","resume":"ses_1"}"#).unwrap();
        assert_eq!(
            (resumed.prompt, resumed.at, resumed.reopen_after),
            (None, 0, None)
        );
    }
}
