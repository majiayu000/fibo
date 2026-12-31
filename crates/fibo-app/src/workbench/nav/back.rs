//! 回到刚才 (#515): ⌘J and a notification note where they left from; the shortcut goes
//! back there, and pressed again returns to where it was pressed.
use super::super::*;
use super::{HostedSpot, Page, PeekSpot, Spot, Surface};

impl Workbench {
    /// Where the user is now, to come back to.
    pub(in crate::workbench) fn spot(&self, cx: &gpui::App) -> Spot {
        let peek = self.peek.as_ref().map(|peek| PeekSpot {
            host: peek.remote.as_ref().map(|r| r.machine.clone()),
            terminal: peek.terminal.clone(),
            session: peek.session.clone(),
        });
        Spot {
            host: self.hosts.showing.clone(),
            behind_board: self.hosts.behind_board.clone(),
            hosted: self
                .front_remote_history(cx)
                .map(|(_, id)| HostedSpot::History(id))
                .or_else(|| {
                    let owner = self.hosted_view()?.read(cx);
                    if let Some(id) = &owner.nav.focused {
                        return Some(HostedSpot::Terminal(id.clone()));
                    }
                    // A new space shows its launcher before its first tab exists.
                    (owner.nav.tab.is_none()
                        && !owner.nav.space.is_empty()
                        && owner.current_page() == Page::Main(Surface::Tab))
                    .then(|| HostedSpot::EmptySpace(owner.nav.space.clone()))
                }),
            peek,
            page: self.nav.page(),
            focused: self.nav.focused.clone(),
            here: self.overview.here.clone(),
            manager: self.manager_open(),
        }
    }
    /// What is in front, as the key of the sidebar row standing for it: a peek (this
    /// machine's session, another machine's terminal); the terminal focused in the machine
    /// drawn here, and nothing of this machine's while one is; else the focused pane's
    /// session, or the terminal itself when no session is tied to it. Every row of the
    /// sidebar is lit by comparing its key to this, so one is lit at a time wherever the
    /// view went (`crates/fibo-core/tests/guard.rs` counts other reads in the sidebar).
    pub(in crate::workbench) fn in_front(&self, cx: &gpui::App) -> Option<String> {
        if let Some(peek) = &self.peek {
            return Some(match peek.remote {
                Some(_) => peek.terminal.clone(),
                None => peek.session.clone(),
            });
        }
        if self.hosted_view().is_some() {
            let (route, target) = self
                .front_remote_history(cx)
                .or_else(|| self.front_remote_terminal(cx))?;
            let view = crate::sync::lock(&self.machines[route].view);
            return Some(super::super::machines::remote_key(&view, &target));
        }
        if self.board_in_front() && self.overview.here.is_some() {
            return self.overview.here.clone();
        }
        let focused = self.nav.focused.as_ref()?;
        Some(self.local_terminal_key(focused))
    }
    /// First prompts can appear on an existing session, even when the session is deferred.
    pub(in crate::workbench) fn local_terminal_key(&self, terminal: &str) -> String {
        self.current_agent(terminal)
            .map_or_else(|| terminal.to_owned(), |s| s.id.clone())
    }
    /// What the view is on, as ⌘J counts its place in the queue: what is in front, else
    /// the board's card.
    pub(in crate::workbench) fn here_key(&self, cx: &gpui::App) -> Option<String> {
        self.front_remote_history(cx)
            .map(|(route, id)| super::super::board::remote::remote_session_id(route, &id))
            .or_else(|| self.in_front(cx))
            .or_else(|| self.overview.here.clone())
    }
    /// A jump the user did not pick a place for (⌘J, a notification) is about to go to `to`.
    pub(in crate::workbench) fn note_jump(&mut self, to: &str, cx: &gpui::App) {
        let here = self.here_key(cx);
        let from = self.spot(cx);
        self.nav.trail.jump(from, here.as_deref(), to);
    }
    /// The jump noted by `note_jump` has moved the view.
    pub(in crate::workbench) fn note_landed(&mut self) {
        let page = self.nav.page();
        self.nav.trail.landed_on(page);
    }
    /// 回到刚才: the spot the last jump left from; nothing when no jump left one.
    pub(in crate::workbench) fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // As another machine's main area, the window's key: the window noted the jump.
        if self.hosts.embedded {
            cx.emit(super::super::hosts::HostEvent::Back);
            return;
        }
        let from = self.spot(cx);
        let Some(mut to) = self.nav.trail.back(from) else {
            return;
        };
        self.cancel_host_pick();
        self.reveal_workbench(cx);
        // Restore what Esc should uncover before giving the peek the keyboard.
        let peek = to.peek.take();
        if peek.is_none() || self.spot(cx) != to {
            self.restore_page(to, window, cx);
        }
        if let Some(peek) = peek {
            self.restore_peek(peek, window, cx);
        }
    }

    fn restore_peek(&mut self, peek: PeekSpot, window: &mut Window, cx: &mut Context<Self>) {
        let host = peek.host.as_deref();
        if let Some(host) = host
            && let Some((index, row)) = self.remote_row_with_key(host, &peek.terminal)
            && row.card.session.as_deref().unwrap_or_default() == peek.session
        {
            self.nav.pending_focus = false;
            self.reveal_machine(Some(index), Some(&row.card.space));
            self.open_remote_peek(index, row.card, &row.host_name, window, cx);
            return;
        }
        // Local and quiet-space peeks may have no card. A reused terminal
        // must never open a different conversation on the way back.
        let Some(owner) = self.sidebar_source(host, cx) else {
            return;
        };
        let Some(session) = owner
            .workspace
            .agent_sessions
            .iter()
            .find(|s| s.id == peek.session)
        else {
            return;
        };
        let Some(terminal) = owner.row_terminal(session) else {
            return;
        };
        let key = match host.and_then(|h| self.machine_of(h)) {
            Some(m) => super::super::machines::remote_key(&crate::sync::lock(&m.view), terminal),
            None => terminal.to_owned(),
        };
        if key == peek.terminal {
            let session = session.clone();
            self.nav.pending_focus = false;
            if host.is_none() {
                // Restore the recorded overlay even if a new click would select the tab.
                // The page beneath it (possibly a remote alias) stays in place for Esc.
                self.open_peek(&session, peek.terminal, window, cx);
            } else {
                self.click_row(host, &session, None, window, cx);
            }
        }
    }

    fn restore_page(&mut self, to: Spot, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(host) = to.host
            && let Some(view) = self.machine_view_by_host(&host)
            && let Some(route) = self.machine_index(&host)
        {
            let workspace = &view.read(cx).workspace;
            let space = match &to.hosted {
                Some(HostedSpot::Terminal(id)) => {
                    workspace.terminal_tab(id).map(|tab| tab.space.as_str())
                }
                Some(HostedSpot::History(id)) => workspace
                    .agent_sessions
                    .iter()
                    .find(|s| s.id == *id)
                    .and_then(|s| workspace.session_space(s)),
                Some(HostedSpot::EmptySpace(id)) => Some(id.as_str()),
                None => None,
            };
            self.reveal_machine(Some(route), space);
            let go = match to.hosted {
                Some(HostedSpot::Terminal(id)) => Some(id),
                Some(HostedSpot::History(id)) => {
                    if self.open_remote_board_session(route, &id, window, cx) {
                        return;
                    }
                    None
                }
                Some(HostedSpot::EmptySpace(id)) => {
                    if workspace.shown_spaces().any(|space| space.id == id) {
                        self.show_space(&SpaceFilter::new(Some(&host), &id), cx);
                        return;
                    }
                    None
                }
                None => None,
            };
            self.show_host(host, go, window, cx);
            return;
        }
        let (space, tab, overview, detail) = to.page;
        self.reveal_machine(None, Some(&space));
        if overview {
            self.leave_host(cx);
            self.hosts.behind_board = to.behind_board;
            self.nav.space = space;
            // The tab under the board, too: leaving it shows the panes of nav.tab.
            if let Some(tab) = tab.filter(|t| self.workspace.tabs.iter().any(|w| w.id == *t)) {
                self.nav.tab = Some(tab);
            }
            self.show_board_or_manager(to.manager, cx);
            self.overview.here = to.here;
        } else if let Some(terminal) = to
            .focused
            .filter(|t| self.workspace.terminal_tab(t).is_some())
        {
            self.focus_terminal(&terminal, window, cx);
        } else {
            if self.nav.overview() {
                self.leave_overview(cx);
            }
            self.pick_space(&space, cx);
            if let Some(tab) = tab.filter(|t| self.workspace.tabs.iter().any(|w| w.id == *t)) {
                self.show_tab(&tab, window, cx);
            }
        }
        self.nav.task_detail = detail;
        cx.notify();
    }
}
#[cfg(feature = "visual-test")]
impl Workbench {
    pub fn visual_go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go_back(window, cx);
    }
}
