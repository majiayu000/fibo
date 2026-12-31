//! Matching the shown panes to the current tab.
use super::*;

/// The zoom a jump to `target` keeps: its own. Another pane zoomed shows alone, so
/// `sync_panes` would hand the keyboard back to it instead of the pane jumped to.
pub(super) fn zoom_kept(zoomed: Option<String>, target: &str) -> Option<String> {
    zoomed.filter(|z| z == target)
}

impl Workbench {
    pub(super) fn sync_panes(&mut self, cx: &mut Context<Self>) {
        self.keep_manager(cx);
        let ids = if self.overview_active() {
            // 总管's terminal is in no tab strip: its page shows it.
            (self.talk_terminal().map(str::to_owned).into_iter()).collect()
        } else {
            self.workspace
                .tabs
                .iter()
                .find(|t| Some(&t.id) == self.nav.tab.as_ref())
                .map(|t| self.workspace.tab_terminals(&t.id))
                .unwrap_or_default()
        };
        if self.nav.zoomed.as_ref().is_some_and(|id| !ids.contains(id)) {
            self.nav.zoomed = None;
        }
        let ids = if let Some(id) = &self.nav.zoomed {
            vec![id.clone()]
        } else {
            ids
        };
        // Another machine's workbench kept here undrawn shows no tab yet.
        let undrawn = self.undrawn();
        if self.resuming.held.is_some() && self.resuming.held != self.nav.tab {
            self.resuming.held = None;
        }
        let held = self.resuming.held.is_some() && !self.overview_active();
        // A shell the host lost on restart comes back in place as soon as its tab shows,
        // unless closing another tab is what showed it.
        if !undrawn
            && !self.store.busy()
            && self.tasks.chosen_agent.is_none()
            && !self.store.agent_waits()
            && let Some(id) = reopen_candidate(&self.workspace, &ids, &self.layout.reopened)
        {
            if !held {
                self.layout.reopened.insert(id.clone());
            }
            if self.drop_lost_pane(&id, cx) {
                return;
            }
            if !held {
                self.reopen(id, cx);
            }
        }
        let ids = attachable_ids(&self.workspace, ids);
        self.drop_shown_peek(&ids);
        if self.nav.focused.as_ref().is_none_or(|id| !ids.contains(id)) {
            let focused = ids.first().cloned();
            // A workspace update on the board has no panes to synchronize. It should not
            // move the keyboard from a card back to the board's container.
            if self.nav.focused != focused || !self.overview_active() {
                self.nav.pending_focus = true;
            }
            self.nav.focused = focused;
        }
        let workspace = &self.workspace;
        let can_return = |id: &str| {
            workspace.terminal_tab(id).is_some()
                && !crate::model::session_state::interrupted(workspace, id)
        };
        let reading = &mut self.layout.reading;
        reading.retain(|id, _| can_return(id));
        self.layout.panes.retain(|id, pane| {
            if ids.contains(id) {
                return true;
            }
            if can_return(id)
                && let Some(bookmark) = pane.update(cx, |p, cx| p.remember_reading(cx))
            {
                reading.insert(id.clone(), bookmark);
            }
            false
        });
        self.prune_pins(cx);
        let split = ids.len() > 1;
        // Tab switches, restores and synced splits only show the terminal. The local
        // window can inherit a free terminal; a window through an SSH forward only watches
        // until it is used (`take_input`).
        for id in ids {
            if !undrawn
                && !self.layout.panes.contains_key(&id)
                && !self
                    .layout
                    .opening
                    .as_ref()
                    .is_some_and(|o| o.terminal == id)
            {
                let bookmark = self.layout.reading.remove(&id);
                let pane = cx.new(|cx| {
                    let mut pane = Pane::new(self.store.socket(), &id, false, cx);
                    pane.use_reading_bookmark(bookmark);
                    pane
                });
                Self::adopt_pane(&pane, cx);
                self.layout.panes.insert(id, pane);
            }
        }
        for pane in self.layout.panes.values() {
            pane.update(cx, |p, cx| {
                if p.split != split {
                    p.split = split;
                    cx.notify();
                }
            });
        }
        self.track_seen(cx);
        self.mark_pane_agents(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::zoom_kept;

    #[test]
    fn a_jump_to_another_pane_ends_the_zoom_and_one_to_the_zoomed_pane_keeps_it() {
        assert_eq!(zoom_kept(Some("p0".into()), "p2"), None);
        assert_eq!(zoom_kept(Some("p2".into()), "p2"), Some("p2".into()));
        assert_eq!(zoom_kept(None, "p2"), None);
    }
}
