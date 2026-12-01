//! 看过: the turn of each conversation someone last looked at. The host keeps it, so a
//! turn looked at in one window (that machine's own, or one looking at it from another)
//! shows as looked at in all of them, not as a finished turn still waiting to be read.
use super::*;

impl Workspace {
    /// Notes `turn` of `session` as looked at. Conversations no longer listed come off.
    /// One gone meanwhile is left out quietly: a window sends this on its own, and a
    /// refusal would show the user an error they did nothing for.
    pub(super) fn see_turn(&mut self, session: &str, turn: String) -> Result<(), String> {
        if turn.is_empty() || !self.agent_sessions.iter().any(|s| s.id == session) {
            return Ok(());
        }
        let mut seen = self.seen_turns.take().unwrap_or_default();
        seen.retain(|id, _| self.agent_sessions.iter().any(|s| &s.id == id));
        seen.insert(session.to_owned(), turn);
        self.seen_turns = Some(seen);
        Ok(())
    }
    /// The turn `session` is on, as content names it; None with no content or no key.
    pub fn current_turn(&self, session: &str) -> Option<&str> {
        (self.content.get(session).map(|c| c.turn_key.as_str())).filter(|k| !k.is_empty())
    }
    /// Whether `session`'s current turn was looked at in some window. False when the host
    /// keeps no seen turns: each window then goes by what it saw itself.
    pub fn turn_seen(&self, session: &str) -> bool {
        let Some(turn) = self.current_turn(session) else {
            return false;
        };
        (self.seen_turns.as_ref()).is_some_and(|m| m.get(session).is_some_and(|t| t == turn))
    }
    /// Whether `session`'s current turn is one a window should tell the host it looked at.
    pub fn turn_to_report(&self, session: &str) -> Option<&str> {
        let turn = self.current_turn(session)?;
        let known = self.seen_turns.as_ref()?.get(session).map(String::as_str);
        (known != Some(turn)).then_some(turn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> (Workspace, String) {
        let mut w = crate::sample::every_state();
        w.seen_turns = Some(Default::default());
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
    fn a_host_that_keeps_none_is_never_told() {
        let (mut w, id) = workspace();
        w.seen_turns = None;
        assert!(!w.turn_seen(&id));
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
        assert_eq!(w.seen_turns, Some(Default::default()));
        w.seen_turns
            .as_mut()
            .unwrap()
            .insert("gone".into(), "x".into());
        w.edit(see(&id, "t1")).unwrap();
        assert!(!w.seen_turns.as_ref().unwrap().contains_key("gone"));
    }

    #[test]
    fn an_older_hosts_workspace_reads_as_keeping_none() {
        let mut v = serde_json::to_value(Workspace::default()).unwrap();
        v.as_object_mut().unwrap().remove("seen_turns");
        let w: Workspace = serde_json::from_value(v).unwrap();
        assert!(w.seen_turns.is_none());
    }
}
