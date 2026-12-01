//! Which finished turns were looked at. Each window tracks what it shows (`track_unseen`)
//! and tells the session's host about a finished turn it shows, so every window on any
//! machine that looks at that host shows the turn as looked at (`Workspace::seen_turns`).
//! A host from before it kept them (None) is never told; its windows go by their own.
use super::*;

impl Workbench {
    /// Whether `terminal` is in front of the user here: a pane of the drawn tab, or this
    /// machine's own peek. Another machine's workbench kept here undrawn shows nothing.
    fn terminal_shown(&self, terminal: &str) -> bool {
        (!self.undrawn() && self.layout.panes.contains_key(terminal))
            || (self.peek.as_ref()).is_some_and(|p| p.remote.is_none() && p.terminal == terminal)
    }
    /// Follows each live session's phase against what is shown, then tells the host.
    pub(super) fn track_seen(&mut self, cx: &mut Context<Self>) {
        let live: Vec<_> = (self.workspace.agent_sessions.iter())
            .filter_map(|s| {
                let shown = s
                    .terminal
                    .as_deref()
                    .is_some_and(|t| self.terminal_shown(t));
                let key = self
                    .workspace
                    .current_turn(&s.id)
                    .unwrap_or_default()
                    .to_owned();
                live_phase(&self.workspace, s).map(|p| (s.id.clone(), p, shown, key))
            })
            .collect();
        let shown: Vec<String> = (live.iter())
            .filter(|(_, phase, shown, _)| *shown && *phase == Phase::Idle)
            .map(|(id, ..)| id.clone())
            .collect();
        let a = &mut self.attention;
        track_unseen(&mut a.phases, &mut a.seen, &mut a.unseen, live);
        a.reported.retain(|id, _| a.phases.contains_key(id));
        for id in shown {
            self.report_seen(&id, cx);
        }
    }
    /// Tells the host `session`'s current turn was looked at, once per turn.
    fn report_seen(&mut self, session: &str, cx: &mut Context<Self>) {
        let Some(turn) = self.workspace.turn_to_report(session).map(str::to_owned) else {
            return;
        };
        if self.attention.reported.get(session) == Some(&turn) {
            return;
        }
        self.attention
            .reported
            .insert(session.to_owned(), turn.clone());
        let session = session.to_owned();
        self.edit(Edit::SeeTurn { session, turn }, cx);
    }
    /// This machine's `terminal` peeked at from the window looking at it: its finished
    /// turn is looked at, as a pane's is. True when that changed what the row shows.
    pub(super) fn see_peeked(&mut self, terminal: &str, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.workspace.current_agent(terminal) else {
            return false;
        };
        if live_phase(&self.workspace, s) != Some(Phase::Idle) {
            return false;
        }
        let id = s.id.clone();
        let key = self
            .workspace
            .current_turn(&id)
            .unwrap_or_default()
            .to_owned();
        self.attention.seen.insert(id.clone(), key);
        let changed = self.attention.unseen.remove(&id);
        self.report_seen(&id, cx);
        changed
    }
    /// The peek over this window shows another machine's terminal: that machine's
    /// workbench here counts it as looked at.
    pub(super) fn see_remote_peek(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.peek.as_ref().and_then(|p| p.remote.as_ref()) else {
            return;
        };
        let (index, terminal) = (r.machine, r.terminal.clone());
        let Some(view) = self.machine_view(index) else {
            return;
        };
        if view.update(cx, |w, cx| w.see_peeked(&terminal, cx)) {
            cx.notify();
        }
    }
}
