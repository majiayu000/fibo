//! 置顶: the terminals whose session the sidebar lists first. The host keeps them in the
//! workspace, so a window on another machine looking at this one sees and changes the same
//! pins (docs/decisions/2026-11-17-pins-on-host.md).
use super::*;

impl Workspace {
    /// Pins or unpins a running terminal. A pin lasts as long as its terminal runs: those
    /// of terminals that ended or were closed come off with any change.
    pub(super) fn pin_terminal(&mut self, id: &str, pinned: bool) -> Result<(), String> {
        let running = |w: &Self, id: &str| {
            (w.terminals.iter()).any(|t| t.id == id && t.state == ProcessState::Running)
        };
        if pinned && !running(self, id) {
            return Err(t!("终端不存在").into());
        }
        let mut pins = self.pinned_terminals.take().unwrap_or_default();
        pins.retain(|p| p != id && running(self, p));
        if pinned {
            pins.push(id.to_owned());
        }
        self.pinned_terminals = Some(pins);
        Ok(())
    }

    /// Takes the pins off the terminals whose conversation `which` names. Only the act of
    /// calling it done or giving it up does this, so one you pin after that stays pinned.
    /// An older conversation of a terminal says nothing about the one running there now.
    pub(super) fn unpin_sessions(&mut self, which: impl Fn(&AgentSession) -> bool) {
        let Some(pins) = self.pinned_terminals.as_mut().filter(|p| !p.is_empty()) else {
            return;
        };
        for session in self.agent_sessions.iter().filter(|s| s.current && which(s)) {
            pins.retain(|p| session.terminal.as_ref() != Some(p));
        }
    }

    /// The pins left by builds where marking something done kept its pin; the host drops
    /// them once (`store::settled_pins`).
    pub fn unpin_settled(&mut self) {
        let done: Vec<String> = (self.agent_sessions.iter())
            .filter(|s| s.current)
            .filter(|s| s.outcome.settled() || crate::status::task_closed(self, s))
            .map(|s| s.id.clone())
            .collect();
        self.unpin_sessions(|s| done.contains(&s.id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> Workspace {
        let mut w = crate::sample::every_state();
        w.pinned_terminals = Some(Vec::new());
        w
    }
    fn running(w: &Workspace) -> Vec<String> {
        (w.terminals.iter())
            .filter(|t| t.state == ProcessState::Running)
            .map(|t| t.id.clone())
            .collect()
    }

    #[test]
    fn pins_keep_their_order_and_come_off_again() {
        let mut w = workspace();
        let ids = running(&w);
        assert!(ids.len() >= 2, "the sample needs two running terminals");
        for id in [&ids[1], &ids[0]] {
            w.edit(Edit::PinTerminal {
                id: id.clone(),
                pinned: true,
            })
            .unwrap();
        }
        assert_eq!(
            w.pinned_terminals,
            Some(vec![ids[1].clone(), ids[0].clone()])
        );
        // Pinning again does not list it twice.
        w.edit(Edit::PinTerminal {
            id: ids[1].clone(),
            pinned: true,
        })
        .unwrap();
        assert_eq!(
            w.pinned_terminals,
            Some(vec![ids[0].clone(), ids[1].clone()])
        );
        w.edit(Edit::PinTerminal {
            id: ids[0].clone(),
            pinned: false,
        })
        .unwrap();
        assert_eq!(w.pinned_terminals, Some(vec![ids[1].clone()]));
    }

    #[test]
    fn a_terminal_that_ended_cannot_be_pinned_and_drops_its_pin() {
        let mut w = workspace();
        let ids = running(&w);
        w.edit(Edit::PinTerminal {
            id: ids[0].clone(),
            pinned: true,
        })
        .unwrap();
        assert!(
            w.edit(Edit::PinTerminal {
                id: "nobody".into(),
                pinned: true
            })
            .is_err()
        );
        let t = w.terminals.iter_mut().find(|t| t.id == ids[0]).unwrap();
        t.state = ProcessState::Exited;
        w.edit(Edit::PinTerminal {
            id: ids[1].clone(),
            pinned: true,
        })
        .unwrap();
        assert_eq!(w.pinned_terminals, Some(vec![ids[1].clone()]));
    }

    fn pin(w: &mut Workspace, id: &str) {
        let id = id.to_owned();
        w.edit(Edit::PinTerminal { id, pinned: true }).unwrap();
    }
    fn pins(w: &Workspace) -> Vec<&str> {
        let pins = w.pinned_terminals.as_ref().unwrap();
        pins.iter().map(String::as_str).collect()
    }
    fn set(w: &mut Workspace, outcome: Outcome) {
        let id = "review".to_owned();
        let seen = None;
        w.edit(Edit::SetOutcome { id, outcome, seen }).unwrap();
    }

    #[test]
    fn what_you_call_done_or_give_up_leaves_the_pins() {
        for outcome in [Outcome::Completed, Outcome::Abandoned] {
            let mut w = workspace();
            pin(&mut w, "pty-review");
            pin(&mut w, "pty-waiting");
            set(&mut w, outcome.clone());
            assert_eq!(pins(&w), ["pty-waiting"], "{outcome:?}");
            // Pinned again after that, it is wanted there: only the act takes it off.
            pin(&mut w, "pty-review");
            set(&mut w, outcome);
            assert_eq!(pins(&w), ["pty-waiting", "pty-review"]);
        }
        // Put off is not done.
        let mut w = workspace();
        pin(&mut w, "pty-review");
        let reason = "later".into();
        let until = crate::content::now() + 60;
        set(&mut w, Outcome::Deferred { reason, until });
        assert_eq!(pins(&w), ["pty-review"]);
    }

    #[test]
    fn closing_a_todo_unpins_the_conversations_working_on_it() {
        let mut w = workspace();
        w.agent_sessions
            .iter_mut()
            .find(|s| s.id == "review")
            .unwrap()
            .task = Some("task".into());
        w.agent_sessions
            .iter_mut()
            .find(|s| s.id == "waiting")
            .unwrap()
            .task = None;
        pin(&mut w, "pty-review");
        pin(&mut w, "pty-waiting");
        w.edit(Edit::SetTaskOutcome {
            id: "task".into(),
            outcome: Outcome::Completed,
            seen: None,
        })
        .unwrap();
        assert_eq!(pins(&w), ["pty-waiting"]);
    }

    #[test]
    fn an_older_conversation_of_the_terminal_does_not_take_its_pin() {
        let mut w = workspace();
        let mut older =
            AgentSession::clone(w.agent_sessions.iter().find(|s| s.id == "review").unwrap());
        older.id = "older".into();
        older.cli_session_id = "older".into();
        older.current = false;
        w.agent_sessions.push(older.into());
        pin(&mut w, "pty-review");
        w.change_outcome("older", Outcome::Completed, 1, "test")
            .unwrap();
        assert_eq!(pins(&w), ["pty-review"]);
    }

    /// A window from before pins moved to the host reads a workspace that has them, and a
    /// new window reads one from an old host as having none of its own.
    #[test]
    fn pins_pass_old_readers_and_old_hosts() {
        let mut w = workspace();
        w.pinned_terminals = Some(vec!["a".into()]);
        let json = serde_json::to_value(&w).unwrap();
        assert_eq!(json["pinned_terminals"], serde_json::json!(["a"]));
        let mut old = json.clone();
        old.as_object_mut().unwrap().remove("pinned_terminals");
        let read: Workspace = serde_json::from_value(old).unwrap();
        assert_eq!(read.pinned_terminals, None);
    }
}
