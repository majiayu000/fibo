//! Tabs whose terminals the host lost on a restart: what each can still pick up, and which
//! have nothing left to pick up (docs/decisions/2026-12-29-dead-tabs-after-restart.md).
use super::*;

impl Workspace {
    /// The conversation to pick up again in a terminal the host lost: the one it was running
    /// then, as the host recorded. A terminal lost before that record was kept falls back to
    /// the latest one it ran that has no outcome yet, which may have been quit already.
    pub fn lost_conversation(&self, terminal: &str) -> Option<&AgentSession> {
        match self.lost_agents.get(terminal) {
            Some(id) => id
                .as_ref()
                .and_then(|id| self.agent_sessions.iter().find(|s| &s.id == id))
                .map(|s| &**s),
            None => self
                .agent_sessions
                .iter()
                .map(|s| &**s)
                .filter(|s| s.terminal.as_deref() == Some(terminal) && s.outcome == Outcome::Open)
                .max_by_key(|s| self.session_updated(s)),
        }
    }

    /// Closes the tabs a restart left with nothing to pick up: every terminal in them is
    /// gone, and each was a bare shell or ran a conversation you already closed. Returns how
    /// many went. The conversations stay in the sidebar. A tab stays whole while one of its
    /// panes can still go on, when you named it, or when it belongs to an open todo.
    pub fn close_dead_tabs(&mut self, now: u64) -> usize {
        let dead: Vec<String> = (self.tabs.iter())
            .filter(|t| self.dead_tab(t, now))
            .map(|t| t.id.clone())
            .collect();
        for id in &dead {
            // It was found in `tabs` just now, the only thing this refuses for.
            let closed = self.edit_tabs(Edit::CloseTab {
                id: id.clone(),
                expect: None,
            });
            debug_assert!(closed.is_ok());
        }
        dead.len()
    }

    fn dead_tab(&self, tab: &Tab, now: u64) -> bool {
        // 总管 replaces its own stopped tab.
        if tab.space == MANAGER_SPACE {
            return false;
        }
        let named = tab
            .custom_title()
            .is_some_and(|title| !tab.is_side() || !super::workspace_edit::side_tab_default(title));
        let has_open_todo = tab.default_task.as_ref().is_some_and(|id| {
            self.tasks.iter().any(|t| &t.id == id)
                && !matches!(
                    self.task_outcomes.get(id),
                    Some(Outcome::Completed | Outcome::Abandoned)
                )
        });
        let terminals = self.tab_terminals(&tab.id);
        !named
            && !has_open_todo
            && !terminals.is_empty()
            && terminals.iter().all(|id| {
                (self.terminals.iter()).any(|t| &t.id == id && t.state == ProcessState::Interrupted)
                    && self.lost_conversation(id).is_none_or(|s| {
                        crate::status::of(self, s, now) == crate::status::Status::Closed
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Axis, Layout};

    const NOW: u64 = 1_000;

    /// One tab per entry, each pane a lost terminal and the conversation it was running.
    fn lost(tabs: &[(&str, &[Option<Outcome>])]) -> Workspace {
        let mut w = Workspace::default();
        w.spaces.push(Space {
            id: "s".into(),
            name: "s".into(),
            cwd: "/tmp".into(),
        });
        for (tab, panes) in tabs {
            let mut layout: Option<Layout> = None;
            for (i, ran) in panes.iter().enumerate() {
                let id = format!("{tab}-{i}");
                match &mut layout {
                    None => layout = Some(Layout::Leaf(id.clone())),
                    Some(l) => {
                        l.split(&format!("{tab}-{}", i - 1), id.clone(), Axis::Right);
                    }
                }
                w.terminals.push(Terminal {
                    id: id.clone(),
                    space: "s".into(),
                    argv: vec!["/bin/zsh".into(), "-l".into()],
                    cwd: "/tmp".into(),
                    pid: None,
                    state: ProcessState::Interrupted,
                    exit_code: None,
                    error: None,
                });
                let session = ran.as_ref().map(|_| format!("s-{id}"));
                if let Some(outcome) = ran {
                    w.agent_sessions.push(
                        AgentSession {
                            id: format!("s-{id}"),
                            runtime: crate::agent::Agent::Claude,
                            cli_session_id: id.clone(),
                            terminal: Some(id.clone()),
                            current: false,
                            task: None,
                            outcome: outcome.clone(),
                            updated: 1,
                            cwd: "/tmp".into(),
                            transcript: String::new(),
                            binding: None,
                            name: format!("talk {id}"),
                        }
                        .into(),
                    );
                }
                w.lost_agents.insert(id, session);
            }
            w.tabs.push(Tab {
                id: (*tab).into(),
                space: "s".into(),
                default_task: None,
                title: String::new(),
                layout,
            });
        }
        w
    }
    fn tabs(w: &Workspace) -> Vec<&str> {
        w.tabs.iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn a_restart_leaves_only_the_tabs_with_something_to_pick_up() {
        let mut w = lost(&[
            ("shell", &[None]),
            ("open", &[Some(Outcome::Open)]),
            ("done", &[Some(Outcome::Completed)]),
            ("given-up", &[Some(Outcome::Abandoned)]),
            ("two-dead", &[None, Some(Outcome::Completed)]),
            ("half", &[None, Some(Outcome::Open)]),
        ]);
        let sessions = w.agent_sessions.len();
        assert_eq!(w.close_dead_tabs(NOW), 4);
        assert_eq!(tabs(&w), ["open", "half"]);
        assert_eq!(w.tab_terminals("half").len(), 2, "a kept tab stays whole");
        assert_eq!(w.agent_sessions.len(), sessions, "conversations stay");
        let mut listed: Vec<_> = w.lost_agents.keys().map(String::as_str).collect();
        listed.sort_unstable();
        assert_eq!(listed, ["half-0", "half-1", "open-0"]);
        assert_eq!(w.close_dead_tabs(NOW), 0, "and only once");
    }

    #[test]
    fn a_tab_you_named_or_tied_to_an_open_todo_stays() {
        let mut w = lost(&[
            ("named", &[None]),
            ("side~x", &[None]),
            ("todo", &[None]),
            ("closed-todo", &[None]),
            ("alive", &[None, None]),
        ]);
        for (tab, title) in [("named", "发布"), ("side~x", "Codex 的旁屏")] {
            w.tabs.iter_mut().find(|t| t.id == tab).unwrap().title = title.into();
        }
        for task in ["todo", "closed-todo"] {
            w.tasks.push(Task {
                id: task.into(),
                space: "s".into(),
                title: task.into(),
                description: String::new(),
                acceptance: Vec::new(),
                agent: crate::agent::Agent::Claude,
            });
            w.tabs
                .iter_mut()
                .find(|t| t.id == task)
                .unwrap()
                .default_task = Some(task.into());
        }
        w.task_outcomes
            .insert("closed-todo".into(), Outcome::Completed);
        // Handed over alive beside one that was lost.
        w.terminals
            .iter_mut()
            .find(|t| t.id == "alive-1")
            .unwrap()
            .state = ProcessState::Running;
        assert_eq!(w.close_dead_tabs(NOW), 2);
        assert_eq!(tabs(&w), ["named", "todo", "alive"]);
    }

    #[test]
    fn a_side_tab_keeps_its_splits_if_you_renamed_it() {
        let mut w = lost(&[("side~x", &[None]), ("side~x~2", &[None, None])]);
        w.tabs[0].title = "Terminal side".into();
        w.tabs[1].title = "Terminal side 2".into();
        w.edit(Edit::RenameTab {
            id: "side~x~2".into(),
            title: "部署".into(),
        })
        .unwrap();
        assert_eq!(w.close_dead_tabs(NOW), 1);
        assert_eq!(tabs(&w), ["side~x~2"]);
        assert_eq!(w.tab_terminals("side~x~2"), ["side~x~2-0", "side~x~2-1"]);
    }

    #[test]
    fn a_lost_tab_is_called_what_its_conversation_is_called() {
        let mut w = lost(&[
            ("a", &[Some(Outcome::Open)]),
            ("b", &[Some(Outcome::Open)]),
            ("shell", &[None]),
        ]);
        let none = std::collections::HashMap::new();
        assert_eq!(w.tab_titles(&none, None), ["talk a-0", "talk b-0", "zsh"]);
        // Nothing asked in it yet: its Agent, never the shell it was started from.
        w.agent_sessions[1].name.clear();
        assert_eq!(w.tab_titles(&none, None)[1], "Claude Code");
        // Once it runs in another tab, only that one carries its name.
        w.terminals.push(Terminal {
            id: "new".into(),
            state: ProcessState::Running,
            ..w.terminals[0].clone()
        });
        w.tabs.push(Tab {
            id: "new".into(),
            layout: Some(Layout::Leaf("new".into())),
            ..w.tabs[0].clone()
        });
        w.agent_sessions[0].terminal = Some("new".into());
        w.agent_sessions[0].current = true;
        assert_eq!(
            w.tab_titles(&none, None),
            ["zsh", "Claude Code", "zsh 2", "talk a-0"]
        );
    }
}
