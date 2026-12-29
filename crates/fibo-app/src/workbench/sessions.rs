//! Session grouping, the 「你在这里」 card, the "needs you" queue and navigation into a session.
use super::board::Column;
use super::board_drawer::SessionTarget;
use super::*;
use std::rc::Rc;

mod here_card;
#[cfg(all(test, feature = "visual-test"))]
mod menu_tests;
mod tip;

/// Keep the exact decision shown when the menu opened, including the remote attachment.
pub(super) enum CardMenu {
    Local(ShownSession),
    Remote(SessionTarget, Column),
}

enum CardAction {
    Save,
    Defer,
    Settle(Outcome),
}

impl CardMenu {
    fn entries(&self) -> Vec<(&'static str, &'static str, CardAction)> {
        let seen = match self {
            Self::Local(s) => &s.seen,
            Self::Remote(s, _) => &s.seen,
        };
        let mut entries = vec![
            ("card-save", t!("存为待办"), CardAction::Save),
            ("card-defer", t!("稍后再看"), CardAction::Defer),
        ];
        for (key, label, outcome) in [
            ("card-complete", t!("标记完成"), Outcome::Completed),
            ("card-abandon", t!("放弃"), Outcome::Abandoned),
            ("card-reopen", t!("撤销结局"), Outcome::Open),
        ] {
            if outcome != seen.outcome {
                entries.push((key, label, CardAction::Settle(outcome)));
            }
        }
        entries
    }
}

/// Which finished turns the user has not looked at yet.
pub(super) struct Attention {
    /// Last live phase of each session whose agent runs in a Fibo terminal.
    pub(super) phases: HashMap<String, Phase>,
    /// The turn key each session had when last idle in view (or when first met idle).
    pub(super) seen: HashMap<String, String>,
    /// Sessions whose turn ended while their pane was out of view, until it is shown.
    pub(super) unseen: HashSet<String>,
    /// The turn last told to the host as looked at, so it is told once (`seen_turns.rs`).
    pub(super) reported: HashMap<String, String>,
}
/// The terminals each conversation was resumed in.
pub(super) struct Resuming {
    /// Terminals opened to resume a session, so clicking it again returns there
    /// instead of opening another tab while the resume has not taken.
    pub(super) resumed: HashMap<String, String>,
    /// A tab with lost panes that closing another one put in front. Nobody asked for it, so
    /// it starts nothing until it is picked, or its button is.
    pub(super) held: Option<String>,
}
impl Workbench {
    /// Shows the tab holding `terminal_id` and focuses its pane; false when no tab holds it.
    pub(super) fn focus_terminal(
        &mut self,
        terminal_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.workspace.terminal_tab(terminal_id) else {
            return false;
        };
        if tab.space == MANAGER_SPACE && !self.hosts.embedded {
            self.show_manager(cx);
            return true;
        }
        self.nav.focused = Some(terminal_id.to_owned());
        self.nav.pending_focus = true;
        self.nav.zoomed = super::pane_sync::zoom_kept(self.nav.zoomed.take(), terminal_id);
        self.nav.space = tab.space.clone();
        self.nav.tab = Some(tab.id.clone());
        self.resuming.held = None;
        self.leave_host(cx);
        self.go(Navigate::Terminal, cx);
        if let Some(pane) = self.layout.panes.get(terminal_id) {
            window.focus(&pane.focus_handle(cx), cx);
        }
        self.ring_landing(terminal_id, cx);
        cx.notify();
        true
    }
    /// See `Workspace::session_title`; every surface names a conversation the same way.
    pub(super) fn session_title(&self, s: &AgentSession) -> String {
        self.workspace.session_title(s)
    }
    /// A sidebar row's title in `cell` (its size and ink already set): the words shorten
    /// before what tells two of one task apart (` · Codex`), which a narrow column keeps
    /// whole. Only such a row gets the extra boxes (R9).
    pub(super) fn session_title_cell(&self, s: &AgentSession, cell: gpui::Div) -> gpui::Div {
        let (words, tail) = self.workspace.session_title_parts(s);
        if tail.is_empty() {
            return cell.truncate().child(words);
        }
        cell.flex()
            .overflow_hidden()
            .whitespace_nowrap()
            .child(div().min_w_0().truncate().child(words))
            .child(div().flex_shrink_0().child(tail))
    }
    /// Double-click names a conversation; an empty name hands it back to its CLI and
    /// first ask.
    pub(super) fn rename_session(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.save_session_name(cx);
        let Some(session) = self.workspace.agent_sessions.iter().find(|s| s.id == id) else {
            return;
        };
        let automatic = self.session_title(&AgentSession {
            name: String::new(),
            ..session.clone().into_inner()
        });
        let current = session.name.clone();
        let field = cx.new(|cx| {
            Field::new(t!("会话名"), &current, cx)
                .inline()
                .ends_on_click_out()
                .placeholder(&automatic)
        });
        field.update(cx, |f, _| f.select_all());
        let events = cx.subscribe(&field, |this, _, event, cx| match event {
            crate::ui::field::FieldEvent::Submit | crate::ui::field::FieldEvent::ClickOut => {
                this.save_session_name(cx);
                this.nav.pending_focus = true;
            }
            crate::ui::field::FieldEvent::Cancel => {
                this.layout.renaming_session = None;
                this.nav.pending_focus = true;
                cx.notify();
            }
        });
        // Clicking anywhere else keeps the name, as with tabs.
        let blur = cx.on_blur(&field.focus_handle(cx), window, |this, _, cx| {
            this.save_session_name(cx)
        });
        window.focus(&field.focus_handle(cx), cx);
        self.layout.renaming_session = Some((id.to_owned(), field, [events, blur]));
        cx.notify();
    }
    fn save_session_name(&mut self, cx: &mut Context<Self>) {
        let Some((id, field, _)) = self.layout.renaming_session.take() else {
            return;
        };
        let Some(session) = self.workspace.agent_sessions.iter().find(|s| s.id == id) else {
            return;
        };
        let name = field.read(cx).text.trim().to_owned();
        // Keeping the shown name unchanged must not pin today's automatic one.
        let name = if session.name.is_empty() && name == self.session_title(session) {
            String::new()
        } else {
            name
        };
        if name != session.name {
            self.edit(Edit::RenameSession { id, name }, cx);
        }
        cx.notify();
    }
    /// When its conversation last moved.
    pub(super) fn session_updated(&self, s: &AgentSession) -> u64 {
        self.workspace.session_updated(s)
    }
    pub(super) fn session_line(&self, s: &AgentSession) -> String {
        session_line_in(&self.workspace, s)
    }
    pub(super) fn save_session_task(
        &mut self,
        session: &AgentSession,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let Some(c) = self.workspace.content.get(&session.id) else {
            return Ok(());
        };
        if c.asks.is_empty() {
            return Err(t!("尾段没有用户原话，不能凭空建立待办"));
        }
        let task = Task {
            id: id(),
            space: self.nav.space.clone(),
            title: self.session_title(session),
            description: c
                .asks
                .iter()
                .map(|q| q.text.as_str())
                .collect::<Vec<_>>()
                .join(t!("\n\n追加要求：")),
            acceptance: vec![],
            agent: session.runtime,
        };
        self.edit(
            Edit::SaveSessionTask {
                session: session.id.clone(),
                task,
            },
            cx,
        );
        Ok(())
    }
    /// A Fibo terminal ran it and is closed now; it resumes in a new pane.
    pub(super) fn session_closed(&self, s: &AgentSession) -> bool {
        session_closed_in(&self.workspace, &self.resuming.resumed, s)
    }
    /// It is still in a live terminal or running in its CLI's background.
    pub(super) fn session_open(&self, s: &AgentSession) -> bool {
        session_open_in(&self.workspace, &self.resuming.resumed, s)
    }
    pub(super) fn session_hidden(&self, s: &AgentSession) -> Option<&str> {
        session_hidden_in(&self.workspace, s)
    }
    pub(super) fn enter_card(
        &mut self,
        s: &AgentSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overview.card_menu = None;
        self.overview.filter_space = None;
        self.overview.changed_only = false;
        self.overview.closed_only = false;
        self.overview.show_stale =
            status_of(&self.workspace, s) == Status::Stale || self.overview.show_stale;
        self.overview.show_running =
            status_of(&self.workspace, s).moving() || self.overview.show_running;
        if live_terminal(&self.workspace, s).is_some() {
            self.open_session(s, window, cx);
        } else {
            // A background question has no pane to bring its workbench forward.
            // A review may already be covering a board with its own return route.
            if self.hosts.behind_board.is_none() {
                self.hosts.behind_board = self.hosts.showing.clone();
            }
            self.close_peek(cx);
            self.leave_host(cx);
            self.overview.agent = self.overview.agent.filter(|&a| a == s.runtime);
            self.overview.drawer = None;
            self.go(Navigate::HereCard, cx);
            self.overview.here = Some(s.id.clone());
            cx.notify();
        }
    }
    pub(super) fn card_menu_for(
        &self,
        id: &str,
        remote: Option<&SessionTarget>,
    ) -> Option<&Rc<CardMenu>> {
        self.overview
            .card_menu
            .as_ref()
            .filter(|opened| match (opened.as_ref(), remote) {
                (CardMenu::Local(s), None) => s.id == id,
                (CardMenu::Remote(s, _), Some(target)) => s.same_remote_card(target),
                _ => false,
            })
    }

    pub(super) fn toggle_card_menu(
        &mut self,
        id: &str,
        remote: Option<(&SessionTarget, Column)>,
        cx: &mut Context<Self>,
    ) {
        self.overview.here = None;
        self.overview.card_menu = if self.card_menu_for(id, remote.map(|(s, _)| s)).is_some() {
            None
        } else if let Some((target, column)) = remote {
            target
                .menu_owner(self, cx)
                .map(|_| Rc::new(CardMenu::Remote(target.clone(), column)))
        } else {
            self.shown_session(id).map(|s| Rc::new(CardMenu::Local(s)))
        };
        cx.notify();
    }

    pub(super) fn session_actions(
        &self,
        id: &str,
        opened: &Rc<CardMenu>,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(gpui::SharedString::from(format!("actions-{id}")))
            .w(px(T::MENU_WIDTH))
            .p(px(T::S6))
            .bg(T::color(T::raised()))
            .border(px(T::BORDER_WIDTH))
            .border_color(T::color(T::control()))
            .rounded(px(T::CONTROL_RADIUS))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(T::S4))
            .on_click(|_, _, cx| cx.stop_propagation())
            .children(opened.entries().into_iter().map(|(key, label, action)| {
                let opened = opened.clone();
                button(key, label).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.run_card_action(&opened, &action, window, cx);
                }))
            }))
    }

    fn run_card_action(
        &mut self,
        opened: &Rc<CardMenu>,
        action: &CardAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .overview
            .card_menu
            .take_if(|m| Rc::ptr_eq(m, opened))
            .is_none()
        {
            return;
        }
        cx.notify();
        let changed = || t!("卡片已变化，请看过当前内容再操作").to_owned();
        let (id, remote) = match opened.as_ref() {
            CardMenu::Local(shown) => {
                if let CardAction::Settle(outcome) = action {
                    // A local completion can play on its open pane.
                    let focus = shown.terminal.as_ref().filter(|t| {
                        *outcome == Outcome::Completed
                            && self.workspace.terminal_tab(t).is_some()
                            && self.layout.panes.contains_key(*t)
                    });
                    if self.settle_session(shown, outcome.clone(), focus.is_some(), cx)
                        && let Some(t) = focus
                    {
                        self.focus_terminal(t, window, cx);
                    }
                    return;
                }
                (&shown.id, None)
            }
            CardMenu::Remote(target, column) => {
                let Some((host, view)) = target.menu_owner(self, cx) else {
                    self.error = Some(changed());
                    return;
                };
                if let CardAction::Settle(outcome) = action {
                    // Like a drop, the window owns the receipt and undo. Never focus
                    // or close a pane on a workbench behind the global board.
                    if !self.submit_drop(
                        target,
                        *column,
                        outcome.clone(),
                        outcome_label(outcome),
                        cx,
                    ) {
                        self.error = Some(changed());
                    }
                    return;
                }
                let owner = view.read(cx);
                if !target.current(&owner.workspace, owner.store.instance(), *column) {
                    self.error = Some(changed());
                    return;
                }
                (&target.id, Some((host, view)))
            }
        };
        let mut apply = |owner: &mut Self, cx: &mut Context<Self>| {
            if matches!(action, CardAction::Defer) {
                owner.overview.here = Some(id.clone());
                owner.show_form(FormKind::Defer, window, cx);
            } else if let Some(session) = owner
                .workspace
                .agent_sessions
                .iter()
                .find(|s| s.id == *id)
                .cloned()
            {
                return owner.save_session_task(&session, cx);
            }
            Ok(())
        };
        let result = if let Some((host, view)) = remote {
            let result = view.update(cx, apply);
            if matches!(action, CardAction::Defer) {
                self.show_sidebar_owner(Some(&host), window, cx);
            }
            result
        } else {
            apply(self, cx)
        };
        if let Err(reason) = result {
            self.error = Some(reason.into());
        }
    }
}
/// The card's receipts by kind: commands that exited 0, file changes, and failures.
/// Test and commit receipts repeat their command's, so they are not counted again.
pub(super) fn evidence_tally(evidence: &[fibo_core::content::Evidence]) -> (usize, usize, usize) {
    let count = |f: &dyn Fn(&fibo_core::content::Evidence) -> bool| {
        evidence.iter().filter(|e| f(e)).count()
    };
    (
        count(&|e| e.kind == "command" && e.exit_code == Some(0)),
        count(&|e| e.kind == "file" && e.exit_code == Some(0)),
        count(&|e| e.kind == "error"),
    )
}
/// 做成了: what this turn's receipts prove, newest first, at most four. A file reads as its path
/// inside the session's directory, once, with how many times it changed.
pub(super) fn done_items(
    card: &fibo_core::content::Content,
    cwd: &str,
) -> Vec<(String, usize, bool)> {
    let mut items: Vec<(String, usize, bool)> = Vec::new();
    for proof in card.proofs() {
        let e = proof.record;
        let (text, file) = match e.kind.as_str() {
            "file" => {
                let path = e.summary.trim_start_matches(not_ui!("文件修改："));
                let inside = Path::new(path)
                    .strip_prefix(cwd)
                    .ok()
                    .and_then(|p| p.to_str())
                    .filter(|p| !p.is_empty());
                (inside.unwrap_or(path).to_owned(), true)
            }
            _ => (proof.say(fibo_core::content::short(&e.summary, 180)), false),
        };
        match items.iter().position(|(t, _, _)| *t == text) {
            Some(i) => items[i].1 += 1,
            None if items.len() < 4 => items.push((text, 1, file)),
            None => {}
        }
    }
    items
}
pub(super) fn session_open_in(
    w: &Workspace,
    resumed: &HashMap<String, String>,
    s: &AgentSession,
) -> bool {
    // A running terminal can briefly lose its tab while the host hands it over.
    // It still belongs in the live list, and opening it can give it a tab again.
    live_terminal(w, s).is_some()
        || resume_terminal(w, resumed, s).is_some()
        // Its CLI runs it outside any terminal: listed, and a click attaches one.
        || w.background_job(s).is_some()
}

pub(super) fn session_closed_in(
    w: &Workspace,
    resumed: &HashMap<String, String>,
    s: &AgentSession,
) -> bool {
    s.managed() && !session_open_in(w, resumed, s)
}
/// 在跑's test content, for the board's and the sidebar's tests too.
#[cfg(test)]
pub(super) use tests::running_turn;
pub(super) fn session_line_in(w: &Workspace, s: &AgentSession) -> String {
    w.content
        .get(&s.id)
        .map(|c| fibo_core::content::short(&c.headline(), 100))
        .unwrap_or_else(|| t!("内容尚未索引").into())
}
/// What a running turn is at, for 在跑's board cards and 会话优先's rows (#516): its
/// latest tool or command this turn in words (`正在改 tabs.rs`), never the ask its title
/// already says, so a fresh turn shows nothing. It reads the content alone, not the clock:
/// it changes only when the log does and asks for no frame of its own.
pub(super) fn running_line_in(w: &Workspace, s: &AgentSession) -> Option<String> {
    let doing = w.content.get(&s.id)?.doing_recorded()?;
    Some(t!("正在{d}", d = doing))
}
/// Why the window's lists, counts and board leave a session out: it is automation or 总管,
/// which has its own way in, or its space is put aside (先不管).
pub(super) fn session_hidden_in<'a>(w: &'a Workspace, s: &AgentSession) -> Option<&'a str> {
    automation_hidden_in(w, s)
        .or_else(|| w.is_manager(s).then_some(t!("总管")))
        .or_else(|| w.session_quiet(s).then_some(t!("先不管")))
}
/// Hidden as automation, whichever space it is in: the only hiding search looks past.
pub(super) fn automation_hidden_in<'a>(w: &'a Workspace, s: &AgentSession) -> Option<&'a str> {
    match w.content.get(&s.id) {
        Some(c) => c.hidden_for(s),
        // A hook can bind a new conversation before its first prompt writes anything.
        None if s.current && s.binding.is_some() => None,
        None => Some(t!("缺少交互入口证据#workbench")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::content::{Content, Evidence, Quote, Turn};

    /// 在跑's card and row said nothing of what the Agent was doing (#516). They say its
    /// latest record this turn, and nothing until it has one: the title is the ask.
    #[test]
    fn a_running_turn_says_its_latest_record() {
        let mut w = super::super::tests::fixture();
        let s = w.agent_sessions[0].clone();
        let record = |kind: &str, summary: &str, at| Evidence {
            kind: kind.into(),
            summary: summary.into(),
            exit_code: None,
            at,
            source: Default::default(),
        };
        let mut c = Content {
            turn: Turn::Running,
            turn_started: 100,
            asks: vec![Quote {
                text: "修复登录".into(),
                ..Default::default()
            }],
            evidence: vec![record("command", "cargo test -p fibo-core", 50)],
            ..Default::default()
        };
        assert_eq!(running_line_in(&w, &s), None, "no content yet");
        w.content
            .insert(s.id.clone(), std::sync::Arc::new(c.clone()));
        assert_eq!(
            running_line_in(&w, &s),
            None,
            "an earlier turn's record, then the ask"
        );
        c.evidence
            .push(record("file", "文件修改：crates/app/src/tabs.rs", 120));
        w.content
            .insert(s.id.clone(), std::sync::Arc::new(c.clone()));
        assert_eq!(running_line_in(&w, &s).as_deref(), Some("正在改 tabs.rs"));
        c.evidence.push(record(
            "command",
            "cd /x && cargo build -p app 2>&1 | tail",
            130,
        ));
        w.content.insert(s.id.clone(), std::sync::Arc::new(c));
        assert_eq!(
            running_line_in(&w, &s).as_deref(),
            Some("正在运行 cargo build -p app")
        );
    }

    /// A running turn that has changed `file` since it was asked, for 在跑's tests.
    pub(in crate::workbench) fn running_turn(file: &str) -> fibo_core::content::Content {
        use fibo_core::content::{Content, Evidence, Quote, Turn};
        Content {
            turn: Turn::Running,
            turn_started: 100,
            asks: vec![Quote {
                text: "fix the login".into(),
                ..Default::default()
            }],
            evidence: vec![Evidence {
                kind: "file".into(),
                summary: file.into(),
                exit_code: None,
                at: 120,
                source: Default::default(),
            }],
            ..Default::default()
        }
    }
}
