//! 总管: the one Agent Fibo comes with. You hand it work and ask it how things stand; it
//! starts the Agents that do the work and keeps their steps. Its conversation runs in a space
//! of its own that no list shows: it has its own way in, and it is not one of the things it
//! looks after (docs/decisions/2026-12-25-todo-steps.md).
use super::*;
use crate::content::Turn;

/// The space 总管 runs in. The host adds it the first time 总管 starts, on the folder Fibo
/// writes its rules in; a window or CLI from before 总管 shows it as any other space.
pub const MANAGER_SPACE: &str = "fibo-manager";
/// The user's own rules, in 总管's folder beside the ones Fibo writes.
pub const MANAGER_RULES: &str = "mine.md";

/// What there is of 总管 on this machine.
#[derive(Clone, Copy, Debug)]
pub enum Manager<'a> {
    /// Nobody started it yet, or nothing of its conversation is left.
    Never,
    /// Its terminal runs. `session` is None until its Agent has a conversation.
    Up {
        terminal: &'a Terminal,
        session: Option<&'a AgentSession>,
    },
    /// Its terminal ended, or the host restarted under it (`lost`).
    Down {
        lost: bool,
        exit: Option<i32>,
        /// Who it was started as, which it may have ended too early to have said.
        agent: Option<Agent>,
        /// The conversation to go on with.
        last: Option<&'a AgentSession>,
    },
}

impl Workspace {
    /// The spaces every list, count and picker shows: all but 总管's own.
    pub fn shown_spaces(&self) -> impl DoubleEndedIterator<Item = &Space> + Clone {
        self.spaces.iter().filter(|s| s.id != MANAGER_SPACE)
    }
    fn manager_space(&self) -> Option<&Space> {
        // Added after the spaces there were: looked for from the end.
        self.spaces.iter().rev().find(|s| s.id == MANAGER_SPACE)
    }
    /// 总管's own folder, once it has one.
    pub fn manager_folder(&self) -> Option<&str> {
        self.manager_space().map(|s| s.cwd.as_str())
    }
    /// Whether a conversation is 总管's: it runs in its space, or ran in its folder.
    pub fn is_manager(&self, s: &AgentSession) -> bool {
        let Some(space) = self.manager_space() else {
            return false;
        };
        s.cwd == space.cwd
            || s.current && (s.terminal.as_ref()).is_some_and(|t| self.is_manager_terminal(t))
    }
    pub fn is_manager_terminal(&self, id: &str) -> bool {
        self.manager_space().is_some() && self.terminal_home(id) == Some(MANAGER_SPACE)
    }
    /// 总管 as it is now. With two tabs the newer one counts, but not one that is only taking
    /// over: until its receipt is good the old one is 总管.
    pub fn manager(&self) -> Manager<'_> {
        let terminal = (self.tabs.iter().rev())
            .filter(|t| t.space == MANAGER_SPACE)
            .filter_map(|t| t.layout.as_ref()?.ids().into_iter().next())
            .filter(|id| !self.takes_over(id))
            .find_map(|id| self.terminals.iter().find(|t| t.id == id));
        if let Some(terminal) = terminal
            && matches!(
                terminal.state,
                ProcessState::Starting | ProcessState::Running
            )
        {
            return Manager::Up {
                terminal,
                session: self.current_agent(&terminal.id),
            };
        }
        let last = self.manager_last();
        if terminal.is_none() && last.is_none() {
            return Manager::Never;
        }
        Manager::Down {
            lost: terminal.is_some_and(|t| t.state == ProcessState::Interrupted),
            exit: terminal.and_then(|t| t.exit_code),
            agent: (terminal.and_then(|t| Agent::named_in_command(&t.argv)))
                .or(last.map(|s| s.runtime)),
            last,
        }
    }
    /// The conversation 总管 had last, one with something said in it: a CLI cannot go back to
    /// one nobody spoke in.
    fn manager_last(&self) -> Option<&AgentSession> {
        let folder = self.manager_folder()?;
        let new = self.handover().and_then(|h| self.current_agent(&h.to));
        let passed = |s: &AgentSession| {
            new.is_some_and(|new| new.id == s.id)
                || (self.manager_desk.as_ref()).is_some_and(|d| d.passed_over.contains(&s.id))
        };
        (self.agent_sessions.iter())
            .filter(|s| s.cwd == folder && !passed(s))
            .filter(|s| self.content.get(&s.id).is_some_and(|c| !c.asks.is_empty()))
            .max_by_key(|s| self.session_updated(s))
            .map(|s| &**s)
    }
}

impl Manager<'_> {
    /// Who it is, or was: its conversation says, and before there is one, what it was
    /// started with.
    pub fn agent(&self) -> Option<Agent> {
        match self {
            Self::Never => None,
            Self::Up { terminal, session } => {
                (session.map(|s| s.runtime)).or_else(|| Agent::named_in_command(&terminal.argv))
            }
            Self::Down { agent, .. } => *agent,
        }
    }
    /// Whether its last turn ended: nothing it does would be cut off by closing it.
    pub fn idle(&self, w: &Workspace) -> bool {
        match self {
            Self::Up {
                session: Some(s), ..
            } => (w.content.get(&s.id))
                .is_none_or(|c| !matches!(c.turn, Turn::Running | Turn::Waiting)),
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{Content, Quote};

    const FOLDER: &str = "/r/manager";

    /// The sample workspace with 总管's space, tab and terminal in it.
    fn with_manager(state: ProcessState) -> Workspace {
        let mut w = crate::sample::every_state();
        w.spaces.push(Space {
            id: MANAGER_SPACE.into(),
            name: "总管".into(),
            cwd: FOLDER.into(),
        });
        w.tabs.push(Tab {
            id: "tab-m".into(),
            space: MANAGER_SPACE.into(),
            default_task: None,
            title: String::new(),
            layout: Some(Layout::Leaf("m".into())),
        });
        w.terminals.push(Terminal {
            id: "m".into(),
            space: MANAGER_SPACE.into(),
            argv: vec!["zsh".into()],
            cwd: FOLDER.into(),
            pid: None,
            state,
            exit_code: None,
            error: None,
        });
        w
    }
    fn talk(w: &mut Workspace, id: &str, said: &str, current: bool) {
        let mut s = (*w.agent_sessions[0]).clone();
        s.id = id.into();
        s.cli_session_id = id.into();
        s.cwd = FOLDER.into();
        s.task = None;
        s.terminal = current.then(|| "m".into());
        s.current = current;
        w.agent_sessions.push(s.into());
        let asks = (!said.is_empty()).then(|| Quote {
            text: said.into(),
            ..Default::default()
        });
        let c = Content {
            asks: asks.into_iter().collect(),
            ..Default::default()
        };
        w.content.insert(id.into(), std::sync::Arc::new(c));
    }

    #[test]
    fn its_own_conversation_is_in_no_list_and_asks_in_no_count() {
        let mut w = with_manager(ProcessState::Running);
        let (before, others) = (w.attended_spaces(), w.agent_sessions.len());
        talk(&mut w, "s-m", "派个活", true);
        let own = w.agent_sessions.last().unwrap().clone();
        assert!(w.is_manager(&own) && w.session_quiet(&own));
        assert!(w.terminal_quiet("m"));
        assert!(!w.needs_you(&own, crate::content::now()));
        assert!(w.shown_spaces().all(|s| s.id != MANAGER_SPACE));
        assert_eq!(w.shown_spaces().count(), w.spaces.len() - 1);
        assert_eq!(w.attended_spaces(), before, "not a space you look after");
        assert!(!w.recent_dirs().contains(&FOLDER));
        for s in &w.agent_sessions[..others] {
            assert!(!w.is_manager(s), "{} is somebody's work", s.id);
        }
        // Closed, it is still its conversation, not one of the board's ended ones.
        let mut closed = (*own).clone();
        closed.terminal = None;
        closed.current = false;
        assert!(w.is_manager(&closed) && w.session_quiet(&closed));
    }

    #[test]
    fn it_goes_on_with_the_last_conversation_something_was_said_in() {
        let mut w = with_manager(ProcessState::Interrupted);
        assert!(matches!(
            w.manager(),
            Manager::Down {
                lost: true,
                last: None,
                ..
            }
        ));
        talk(&mut w, "s-old", "第一件事", false);
        talk(&mut w, "s-empty", "", false);
        let Manager::Down { last: Some(s), .. } = w.manager() else {
            panic!("{:?}", w.manager());
        };
        assert_eq!(s.id, "s-old");
        w.tabs.pop();
        assert!(matches!(w.manager(), Manager::Down { lost: false, .. }));
    }

    /// A computer without that command: it ends before any conversation, and the page named
    /// the Agent of choice as the missing one.
    #[test]
    fn who_it_was_started_as_is_known_before_it_says_anything() {
        let mut w = with_manager(ProcessState::Exited);
        let shell = |script: &str| ["/bin/zsh", "-l", "-i", "-c", script].map(String::from);
        for (script, agent) in [
            ("claude; exit $?", Agent::Claude),
            ("codex resume 0199; exit $?", Agent::Codex),
        ] {
            let terminal = w.terminals.last_mut().unwrap();
            terminal.argv = shell(script).into();
            assert_eq!(w.manager().agent(), Some(agent), "{script}");
            w.terminals.last_mut().unwrap().state = ProcessState::Running;
            assert_eq!(w.manager().agent(), Some(agent), "{script}");
            w.terminals.last_mut().unwrap().state = ProcessState::Exited;
        }
    }

    #[test]
    fn the_newer_tab_is_it_while_one_replaces_the_other() {
        let mut w = with_manager(ProcessState::Running);
        let mut tab = w.tabs.last().unwrap().clone();
        (tab.id, tab.layout) = ("tab-n".into(), Some(Layout::Leaf("n".into())));
        w.tabs.push(tab);
        let mut terminal = w.terminals.last().unwrap().clone();
        terminal.id = "n".into();
        w.terminals.push(terminal);
        let Manager::Up { terminal, session } = w.manager() else {
            panic!("{:?}", w.manager());
        };
        assert_eq!(terminal.id, "n");
        assert!(session.is_none() && w.manager().idle(&w));
        assert!(matches!(
            crate::sample::every_state().manager(),
            Manager::Never
        ));
    }
}
