//! Picking a conversation back up without leaving a nameless tab behind or running it twice.
use super::*;
use crate::host::store::Resume;

/// The first shown pane whose terminal the host lost and that has not been tried yet.
pub(super) fn reopen_candidate(
    w: &Workspace,
    shown: &[String],
    tried: &HashSet<String>,
) -> Option<String> {
    shown
        .iter()
        .find(|id| interrupted(w, id) && !tried.contains(*id))
        .cloned()
}
/// Whether showing this tab would start something the host lost.
pub(super) fn holds_lost(w: &Workspace, tab: &str) -> bool {
    w.tab_terminals(tab).iter().any(|id| interrupted(w, id))
}
impl Workbench {
    /// A launch note only bridges the gap before the host binds a conversation.
    /// The terminal keeps running its shell even after a successful resume exits.
    pub(super) fn refresh_resumes(&mut self) {
        let w = &self.workspace;
        let active = |id: &str| {
            w.terminals.iter().any(|t| {
                t.id == id && matches!(t.state, ProcessState::Starting | ProcessState::Running)
            }) && w.terminal_tab(id).is_some()
        };
        let resumed = &mut self.resuming.resumed;
        resumed.retain(|_, id| {
            active(id)
                && (w.agent_starts.contains_key(id)
                    || !w
                        .agent_sessions
                        .iter()
                        .any(|s| s.terminal.as_ref() == Some(id)))
        });
        // Codex can name a conversation in argv before its server refuses the resume.
        // The failure notice and the workspace can arrive in either order.
        for (id, failed) in &self.store.recognition().terminal_launches {
            if failed.server_shutting_down
                && active(id)
                && w.current_agent(id).is_none()
                && let Some(s) = w
                    .agent_sessions
                    .iter()
                    .find(|s| s.terminal.as_ref() == Some(id) && failed.start.resumes(s))
            {
                resumed.entry(s.id.clone()).or_insert_with(|| id.clone());
            }
        }
    }

    /// An explicit 继续对话 clears the ending once the conversation is available.
    pub(super) fn continue_session(
        &mut self,
        session: &AgentSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_peek(cx);
        if let Some(current) = self
            .workspace
            .agent_sessions
            .iter()
            .find(|s| s.id == session.id)
        {
            let same_decision = current.outcome == session.outcome;
            self.show_session(&current.clone(), same_decision, window, cx);
        }
    }

    pub(super) fn open_session(
        &mut self,
        session: &AgentSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 总管 is on its own page, whatever led to it.
        if self.workspace.is_manager(session) && !self.hosts.embedded {
            return self.show_manager(cx);
        }
        self.show_session(session, false, window, cx);
    }

    fn show_session(
        &mut self,
        session: &AgentSession,
        continuing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // From outside 逐个清理 / 逐个验收 (a sidebar row, ⌘J, ⌘P), the queue's page would
        // cover the session and a resume would start behind it: leave it as 继续 does (#614).
        self.go(Navigate::Session, cx);
        self.reply_looked(&session.id);
        self.search.hide();
        self.overview.here = None;
        self.nav.zoomed = None;
        let live = live_terminal(&self.workspace, session);
        let Some(terminal) =
            live.or_else(|| resume_terminal(&self.workspace, &self.resuming.resumed, session))
        else {
            // Its old tab comes back as it shows (`sync_panes`); a click retries a failed try.
            if let Some(lost) = interrupted_pane(&self.workspace, &session.id) {
                let lost = lost.id.clone();
                // Showing a closed conversation's pane removes it; this click asked for it.
                if lost_session_settled(&self.workspace, &lost, now()) {
                    self.layout.reopened.insert(lost.clone());
                    self.focus_terminal(&lost, window, cx);
                    self.reopen_pane(lost, continuing, cx);
                    return;
                }
                self.layout.reopened.remove(&lost);
                self.focus_terminal(&lost, window, cx);
                return;
            }
            let resume = self.resume_for(session, continuing);
            self.launch_in_slot(
                Launch {
                    task: session.task.clone(),
                    resume: Some(resume),
                    ..Launch::default()
                },
                cx,
            );
            return;
        };
        let terminal_id = terminal.id.clone();
        let space = terminal.space.clone();
        let already_resumed = live.is_some()
            && self
                .workspace
                .agent_starts
                .get(&terminal_id)
                .is_none_or(|start| start.reopen_after.is_none() || !start.resumes(session));
        if !self.focus_terminal(&terminal_id, window, cx) {
            let tab = Tab {
                id: id(),
                space,
                default_task: session.task.clone(),
                title: String::new(),
                layout: Some(Layout::Leaf(terminal_id.clone())),
            };
            self.leave_host(cx);
            self.nav.space = tab.space.clone();
            self.nav.tab = Some(tab.id.clone());
            // This known live terminal is waiting only for its tab to be created.
            self.nav.focused = Some(terminal_id.clone());
            // The tab is only present once the host acknowledges CreateTab.
            self.go(Navigate::CreateTab, cx);
            self.edit(Edit::CreateTab { tab }, cx);
        }
        if continuing
            && already_resumed
            && matches!(session.outcome, Outcome::Completed | Outcome::Abandoned)
        {
            let shown = ShownSession::capture(&self.workspace, session);
            self.settle_session(&shown, Outcome::Open, false, cx);
        }
    }
    /// What showing a lost pane does before it comes back by itself: true when the pane
    /// went away, because its conversation runs elsewhere or you already closed it.
    pub(super) fn drop_lost_pane(&mut self, lost: &str, cx: &mut Context<Self>) -> bool {
        if self.drop_pane_running_elsewhere(lost, cx) {
            return true;
        }
        if !lost_session_settled(&self.workspace, lost, now()) {
            return false;
        }
        self.layout.reopened.insert(lost.to_owned());
        self.close_now(Closing::Pane(lost.to_owned()), cx);
        self.sync_panes(cx);
        true
    }
    /// A lost pane whose conversation already runs elsewhere goes away instead of starting
    /// it again; alone in the shown tab, the view moves to where it runs. True when it did.
    fn drop_pane_running_elsewhere(&mut self, lost: &str, cx: &mut Context<Self>) -> bool {
        let Some(running) = lost_session_runs_in(&self.workspace, &self.resuming.resumed, lost)
            .map(|t| t.id.clone())
        else {
            return false;
        };
        self.layout.reopened.insert(lost.to_owned());
        let alone = self.workspace.terminal_tab(lost).is_some_and(|t| {
            Some(&t.id) == self.nav.tab.as_ref() && self.workspace.tab_terminals(&t.id).len() == 1
        });
        if alone && let Some(tab) = self.workspace.terminal_tab(&running) {
            (self.nav.space, self.nav.tab) = (tab.space.clone(), Some(tab.id.clone()));
            self.nav.focused = Some(running);
            self.nav.pending_focus = true;
        }
        self.close_now(Closing::Pane(lost.to_owned()), cx);
        self.sync_panes(cx);
        true
    }
    /// Reopens a lost terminal in place, resuming the conversation it was running, even one
    /// you closed: this is you asking (the pane's button, its row), or a still open one.
    pub(super) fn reopen(&mut self, id: String, cx: &mut Context<Self>) {
        self.reopen_pane(id, false, cx);
    }

    fn reopen_pane(&mut self, id: String, continuing: bool, cx: &mut Context<Self>) {
        self.resuming.held = None;
        if self.drop_pane_running_elsewhere(&id, cx) {
            return;
        }
        let mut resume = None;
        if let Some(s) = interrupted_session(&self.workspace, &id).cloned() {
            resume = Some(self.resume_for(&s, continuing));
        }
        self.launch_in_slot(
            Launch {
                split: true,
                replace: Some(id),
                resume,
                ..Launch::default()
            },
            cx,
        );
    }

    fn resume_for(&self, session: &AgentSession, continuing: bool) -> Resume {
        Resume {
            command: (!self.host.attached()).then(|| self.workspace.resume_command(session)),
            cwd: session.cwd.clone(),
            session: session.id.clone(),
            start: self.workspace.resume_start(session, continuing),
        }
    }
    /// Remote templates are resolved on demand. The returned text goes only to
    /// the clipboard on a deliberate copy, never into the local shell.
    pub(super) fn copy_resume(
        &mut self,
        key: &'static str,
        session: &AgentSession,
        cx: &mut Context<Self>,
    ) {
        if !self.host.attached() {
            self.copy_text(key, self.workspace.resume_command(session), cx);
            return;
        }
        let host = self.host.clone();
        let agent = session.runtime;
        let id = session.id.clone();
        let owner = self.store.instance().map(str::to_owned);
        let revision = self.host.agent_revision();
        let instance = owner.clone().unwrap_or_default();
        let job =
            cx.background_spawn(async move { host.agent_command(&instance, agent, Some(id)) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                match this.agent_answer(owner.as_deref(), revision, result) {
                    Ok((command, _)) => this.copy_text(key, command, cx),
                    Err(e) => {
                        this.error = Some(e.to_string());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    /// Opens a conversation by its CLI id, as clicking its sidebar row does.
    #[cfg(feature = "visual-test")]
    pub fn visual_open_cli_session(
        &mut self,
        cli_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.workspace.agent_sessions.iter();
        let session = found
            .into_iter()
            .find(|s| s.cli_session_id == cli_id)
            .expect("session")
            .clone();
        self.open_session(&session, window, cx);
    }
    /// Whether this window sees `lost` as lost, `tab` no longer holding `reopened`, and no
    /// launch running.
    #[cfg(feature = "visual-test")]
    pub fn visual_panes_lost(&self, lost: &[&str], tab: &str, reopened: &str) -> bool {
        lost.iter().all(|id| interrupted(&self.workspace, id))
            && !self.store.busy()
            && !self
                .workspace
                .tab_terminals(tab)
                .iter()
                .any(|t| t == reopened)
    }
    #[cfg(feature = "visual-test")]
    pub fn visual_revision(&self) -> u64 {
        self.workspace.revision
    }
    /// The shown tab's id.
    #[cfg(feature = "visual-test")]
    pub fn visual_shown_tab(&self) -> Option<String> {
        self.nav.tab.clone()
    }
}
