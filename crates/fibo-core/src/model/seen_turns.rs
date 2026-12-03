//! 看过: the turn of each conversation someone last looked at. The host keeps it, so a
//! turn looked at in one window (that machine's own, or one looking at it from another)
//! shows as looked at in all of them, not as a finished turn still waiting to be read.
use super::*;

impl Workspace {
    /// Notes `turn` of `session` as looked at. Conversations no longer listed come off.
    /// A removed session or a report for a turn that has moved on is ignored: windows
    /// send this automatically and can report different turns out of order.
    pub(super) fn see_turn(&mut self, session: &str, turn: String) -> Result<(), String> {
        if self.current_turn(session) != Some(turn.as_str())
            || !self.agent_sessions.iter().any(|s| s.id == session)
        {
            return Ok(());
        }
        let listed: std::collections::HashSet<&str> =
            self.agent_sessions.iter().map(|s| s.id.as_str()).collect();
        self.seen_turns.retain(|id, _| listed.contains(id.as_str()));
        self.seen_turns.insert(session.to_owned(), turn);
        Ok(())
    }
    /// The turn `session` is on, as content names it; None with no content or no key.
    pub fn current_turn(&self, session: &str) -> Option<&str> {
        (self.content.get(session).map(|c| c.turn_key.as_str())).filter(|k| !k.is_empty())
    }
    /// Whether `session`'s current turn was looked at in some window.
    pub fn turn_seen(&self, session: &str) -> bool {
        self.current_turn(session)
            .is_some_and(|turn| self.seen_turns.get(session).is_some_and(|t| t == turn))
    }
    /// `session`'s current turn when the host does not list it as looked at yet.
    pub fn turn_to_report(&self, session: &str) -> Option<&str> {
        let turn = self.current_turn(session)?;
        (self.seen_turns.get(session).map(String::as_str) != Some(turn)).then_some(turn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> (Workspace, String) {
        let mut w = crate::sample::every_state();
        let id = w.agent_sessions[0].id.clone();
        let mut c = (*w.content.get(&id).cloned().unwrap_or_default()).clone();
        c.turn_key = "t1".into();
        w.content.insert(id.clone(), std::sync::Arc::new(c));
        (w, id)
    }

    #[test]
    fn a_turn_looked_at_is_seen_until_the_next_one() {
        let (mut w, id) = workspace();
        assert!(!w.turn_seen(&id));
        assert_eq!(w.turn_to_report(&id), Some("t1"));
        w.edit(Edit::SeeTurn {
            session: id.clone(),
            turn: "t1".into(),
        })
        .unwrap();
        assert!(w.turn_seen(&id));
        assert_eq!(w.turn_to_report(&id), None);
        let mut c = (*w.content[&id]).clone();
        c.turn_key = "t2".into();
        w.content.insert(id.clone(), std::sync::Arc::new(c));
        assert!(!w.turn_seen(&id), "a new turn is not seen yet");
        assert_eq!(w.turn_to_report(&id), Some("t2"));
    }

    #[test]
    fn a_delayed_report_cannot_replace_the_current_turn() {
        let (mut w, id) = workspace();
        let mut content = (*w.content[&id]).clone();
        content.turn_key = "t2".into();
        w.content.insert(id.clone(), std::sync::Arc::new(content));
        let see = |turn: &str| Edit::SeeTurn {
            session: id.clone(),
            turn: turn.into(),
        };

        w.edit(see("t1")).unwrap();
        assert!(w.seen_turns.is_empty());
        w.edit(see("t2")).unwrap();
        w.edit(see("t1")).unwrap();
        assert!(w.turn_seen(&id));
        assert_eq!(w.turn_to_report(&id), None);
    }

    #[test]
    fn unknown_conversations_and_empty_turns_are_left_out_and_gone_ones_drop() {
        let (mut w, id) = workspace();
        let see = |session: &str, turn: &str| Edit::SeeTurn {
            session: session.into(),
            turn: turn.into(),
        };
        w.edit(see("nope", "t1")).unwrap();
        w.edit(see(&id, "")).unwrap();
        assert!(w.seen_turns.is_empty());
        w.seen_turns.insert("gone".into(), "x".into());
        w.edit(see(&id, "t1")).unwrap();
        assert!(!w.seen_turns.contains_key("gone"));
    }
}
