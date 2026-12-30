//! Talking to 总管: its way in, its terminal beside what it keeps, and starting it, going on
//! with its last conversation or beginning again. It is Fibo's own Agent, in a space no list
//! shows (`Workspace::manager`): this page is where it is.
use super::*;
use fibo_core::model::Manager;

/// The conversation takes this much of the page, within these widths.
const SHARE: f32 = 0.5;
const TALK_MIN: f32 = 440.;
const TALK_MAX: f32 = 860.;
/// Under this the page shows one of the two at a time.
const BOTH: f32 = 900.;

#[derive(Default)]
pub(in crate::workbench) struct Talk {
    /// 收起: only the progress is shown.
    pub(super) hidden: bool,
    /// Which task and step the user is answering, without touching their draft.
    pub(super) answering: Option<(String, String)>,
    /// The terminal asked for, until it appears or the host answers.
    pub(super) starting: Option<String>,
    /// Why it did not start.
    pub(super) note: Option<String>,
    /// The conversation shown when 新对话 was pressed, until confirmed or cancelled.
    pub(super) again: Option<String>,
    /// Who takes over, until it starts.
    pub(super) changing: Option<super::handover::Changing>,
    /// While one takes over, the old one's terminal is looked at.
    pub(super) old_in_front: bool,
    /// A handover being taken back to pick again: the same Agent, or None for any.
    pub(super) after: Option<Option<Agent>>,
    /// The handover and the end of its time a redraw is set for.
    pub(super) awaited: Option<(String, u64)>,
    /// The page was just opened: the last conversation goes on by itself, once.
    opened: bool,
}

impl Workbench {
    /// 总管's page is what is in front, whatever it has to show.
    pub(in crate::workbench) fn manager_open(&self) -> bool {
        self.overview.manager.on
            && self.nav.overview()
            && self.tasks.form.is_none()
            && self.overview.cleanup.is_empty()
    }
    /// How wide the conversation is: None while it is put away, all of the page when there is
    /// no room for both.
    pub(super) fn talk_width(&self, page: f32) -> Option<f32> {
        if self.overview.manager.talk.hidden || !self.has_manager() {
            return None;
        }
        Some(match page < BOTH {
            true => page,
            false => (page * SHARE).clamp(TALK_MIN, TALK_MAX),
        })
    }
    /// The main column's width.
    pub(super) fn page_width(&self, window: &Window) -> f32 {
        let sidebar = if self.hosts.embedded {
            self.hosts.beside.unwrap_or(0.)
        } else if self.sidebar.collapsed {
            0.
        } else {
            self.sidebar_width()
        };
        f32::from(window.viewport_size().width) - sidebar
    }
    /// 总管's terminal, while its conversation is in front.
    pub(in crate::workbench) fn talk_terminal(&self) -> Option<&str> {
        if !self.manager_open() || self.overview.manager.talk.hidden {
            return None;
        }
        if let Some(new) = self.taking_over_terminal() {
            return Some(new);
        }
        match self.workspace.manager() {
            Manager::Up { terminal, .. } => Some(&terminal.id),
            _ => None,
        }
    }
    /// Its own button and key: to 总管 with the keyboard in the conversation, and from there
    /// back to where you were. As another machine's main area, the window's own 总管.
    pub(in crate::workbench) fn toggle_manager(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.hosts.embedded {
            cx.emit(if self.linked_manager() {
                hosts::HostEvent::Home
            } else {
                hosts::HostEvent::Overview(true)
            });
            return;
        }
        if self.open_linked_manager(window, cx) {
            return;
        }
        if !self.manager_open() {
            self.show_manager(cx);
        } else if self.typing_to_manager(window, cx) || self.talk_terminal().is_none() {
            self.leave_overview(cx);
        } else {
            self.focus_manager(window, cx);
        }
    }
    pub(in crate::workbench) fn show_manager(&mut self, cx: &mut Context<Self>) {
        self.search.hide();
        self.overview.drawer = None;
        self.overview.here = None;
        self.overview.card_menu = None;
        self.overview.show_closed = false;
        self.overview.show_hidden = false;
        let page = &mut self.overview.manager;
        page.on = true;
        page.selected = None;
        page.talk.answering = None;
        (page.talk.hidden, page.talk.opened, page.talk.again) = (false, true, None);
        self.open_overview(cx);
    }
    pub(in crate::workbench) fn show_board_or_manager(
        &mut self,
        manager: bool,
        cx: &mut Context<Self>,
    ) {
        match manager {
            true => self.show_manager(cx),
            false => self.show_overview(cx),
        }
    }
    fn typing_to_manager(&self, window: &Window, cx: &gpui::App) -> bool {
        (self
            .talk_terminal()
            .and_then(|id| self.layout.panes.get(id)))
        .is_some_and(|pane| pane.focus_handle(cx).is_focused(window))
    }
    /// Puts the keyboard in the conversation; false when none is in front.
    pub(in crate::workbench) fn focus_manager(
        &self,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> bool {
        let pane = self
            .talk_terminal()
            .and_then(|id| self.layout.panes.get(id));
        if let Some(pane) = pane {
            window.focus(&pane.focus_handle(cx), cx);
        }
        pane.is_some()
    }
    pub(super) fn hide_talk(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.overview.manager.talk.hidden = hidden;
        self.nav.pending_focus = true;
        self.sync_panes(cx);
        cx.notify();
    }

    /// With each workspace, while its page is in front: what was asked for is there, or the
    /// last conversation goes on, because the page was opened or the host restarted under it.
    pub(in crate::workbench) fn keep_manager(&mut self, cx: &mut Context<Self>) {
        let talk = &mut self.overview.manager.talk;
        let arrived = (talk.starting.as_ref())
            .is_some_and(|id| self.workspace.terminals.iter().any(|t| t.id == *id));
        if arrived {
            (talk.starting, talk.opened) = (None, false);
        }
        self.keep_changing(cx);
        if self.linked_manager()
            || !self.manager_open()
            || !self.has_manager()
            || self.overview.manager.talk.hidden
        {
            return;
        }
        let talk = &self.overview.manager.talk;
        if let Manager::Down {
            lost,
            last: Some(last),
            ..
        } = self.workspace.manager()
            && (talk.opened || lost)
            && self.workspace.handover().is_none()
            && talk.changing.is_none()
            && talk.starting.is_none()
            && talk.note.is_none()
            && !self.agent_missing(last.runtime)
        {
            self.start_manager(None, None, cx);
        }
        self.overview.manager.talk.opened = false;
    }
    /// `agent`: a new conversation with it; None goes on with the last one.
    pub(super) fn start_manager(
        &mut self,
        agent: Option<Agent>,
        replace_terminal: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let last = match self.workspace.manager() {
            Manager::Down { last, .. } => last.map(|s| s.runtime),
            _ => None,
        };
        if let Some(missing) = agent.or(last).filter(|a| self.agent_missing(*a)) {
            return self.say_not_installed(missing, cx);
        }
        let talk = &mut self.overview.manager.talk;
        if talk.starting.is_some() {
            return;
        }
        let terminal = id();
        talk.starting = Some(terminal.clone());
        (talk.note, talk.again) = (None, None);
        let instance = self.store.instance().map(str::to_owned);
        let sent = cx.background_spawn(self.store.send(Request::StartManager {
            agent,
            terminal: terminal.clone(),
            replace_terminal,
        }));
        cx.spawn(async move |this, cx| {
            let result = sent.await;
            this.update(cx, |this, cx| {
                this.settle_manager_start(&terminal, instance.as_deref(), result, cx);
                this.request(Request::Workspace, cx);
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Another window may have resumed it first. The host then returns that window's
    /// terminal and the one we asked for will never appear.
    pub(super) fn settle_manager_start(
        &mut self,
        terminal: &str,
        instance: Option<&str>,
        result: std::io::Result<Reply>,
        cx: &mut Context<Self>,
    ) {
        let talk = &mut self.overview.manager.talk;
        if talk.starting.as_deref() != Some(terminal) {
            return;
        }
        (talk.starting, talk.opened) = (None, false);
        match result {
            Ok(Reply::Workspace(w)) => self.apply_host_workspace(instance, w, cx),
            Ok(_) => {}
            Err(error) => talk.note = Some(error.to_string()),
        }
    }

    /// Where its conversation stands. An Agent that asks something before it has one (to
    /// trust its folder) waits for you too.
    pub(super) fn manager_status(&self) -> Option<Status> {
        let Manager::Up { terminal, .. } = self.workspace.manager() else {
            return None;
        };
        let asks = self.store.recognition().asks_first(&terminal.id);
        fibo_core::status::of_terminal(&self.workspace, &terminal.id, asks, None, now())
    }
    /// The state worth a mark on its button: it waits for you, it failed, or a step waits for
    /// your decision; else that it works. An answer already read says nothing.
    fn manager_mark(&self) -> Option<Status> {
        if self.hosts.embedded {
            return None;
        }
        let status = self.manager_status();
        if let Some(blocked) = status.filter(|s| s.blocked()) {
            return Some(blocked);
        }
        if self.desk_needs_you() || fibo_core::task_flow::asks_you(&self.workspace, now()) {
            return Some(Status::Waiting);
        }
        let unread = matches!(
            self.workspace.manager(),
            Manager::Up { session: Some(s), .. } if self.attention.unseen.contains(&s.id)
        );
        status.filter(|s| s.moving() || *s == Status::Review && unread)
    }
    /// The title row's own way to 总管, beside 鸟瞰.
    pub(in crate::workbench) fn manager_button(
        &self,
        terminal_style: bool,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let on = self.manager_open();
        let key = crate::keymap::current(cx)
            .chords(crate::keymap::Action::Manager)
            .first()
            .map(|c| c.display());
        let mark = self.manager_mark();
        let mut words = match on {
            true => t!("回到工作区").to_owned(),
            false => t!("总管：派活、问进度").to_owned(),
        };
        if let Some(mark) = mark {
            words = format!("{words} · {}", mark.label());
        }
        if let Some(key) = key {
            words = format!("{words}  {key}");
        }
        icon_button("manager", "icons/manager.svg", words.clone())
            .debug_selector(|| "manager".into())
            .relative()
            .map(|d| {
                d.w_auto()
                    .px(px(T::S8))
                    .gap(px(T::S6))
                    .text_size(px(T::SMALL))
                    .text_color(T::color(T::secondary()))
                    .child(t!("总管"))
            })
            .when(on, |d| d.bg(T::color(T::selection())))
            .children(mark.map(|mark| match terminal_style {
                true => div().absolute().top_1().right_1().child(dot(mark)),
                false => div().child(dot(mark)),
            }))
            .tooltip(diagnostics::tip(vec![words]))
            .on_click(
                cx.listener(|this, _, window, cx| match this.manager_open() {
                    true => this.leave_overview(cx),
                    false => this.toggle_manager(window, cx),
                }),
            )
            .into_any_element()
    }
}
