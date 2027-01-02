//! Talking to 总管: its way in, and starting it, going on with its last conversation or
//! beginning again. It is Fibo's own Agent, in a space no list shows
//! (`Workspace::manager`): this page is where it is.
use super::*;

/// A new conversation, asked for and not confirmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Again {
    /// The one it would end, as it was when asked.
    pub(super) terminal: String,
    pub(super) agent: Agent,
}

#[derive(Default)]
pub(in crate::workbench) struct Talk {
    /// Its terminal is shown in place of the chat.
    pub(super) terminal: bool,
    /// The terminal asked for, until it appears or the host answers.
    pub(super) starting: Option<String>,
    /// Why it did not start.
    pub(super) note: Option<String>,
    pub(super) again: Option<Again>,
    /// Something was said to it from this window.
    pub(super) spoken: bool,
    /// Its terminal, and when this window first saw it without a conversation.
    pub(super) up: Option<(String, Instant)>,
    /// The page was just opened: the last conversation goes on by itself, once.
    opened: bool,
    /// What was last asked for: with whom, and in whose place.
    pub(super) tried: Option<(Option<Agent>, Option<String>)>,
    /// What waits to be sent is looked at again in a second.
    pub(super) looks_again: bool,
}

impl Workbench {
    /// 总管's terminal, while that is what its page shows.
    pub(in crate::workbench) fn talk_terminal(&self) -> Option<&str> {
        if !self.manager_open() || !self.manager_shown() || !self.overview.manager.talk.terminal {
            return None;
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
            // Over there, one of its conversations may be in front.
            match self.linked_manager() {
                true if !self.manager_open() => self.show_manager(cx),
                true => cx.emit(hosts::HostEvent::Home),
                false => cx.emit(hosts::HostEvent::Overview(true)),
            }
            return;
        }
        if self.open_linked_manager(window, cx) {
            return;
        }
        if !self.manager_open() {
            self.show_manager(cx);
        } else if self.typing_to_manager(window, cx) || !self.focus_manager(window, cx) {
            self.leave_overview(cx);
        }
    }
    pub(in crate::workbench) fn show_manager(&mut self, cx: &mut Context<Self>) {
        self.search.hide();
        self.overview.drawer = None;
        self.overview.here = None;
        self.overview.card_menu = None;
        self.overview.show_closed = false;
        self.overview.show_hidden = false;
        // As it was left, unless the todo was marked done or taken away meanwhile.
        let left = (self.overview.manager.went_to.take()).filter(|left| {
            let flows = self.manager_flows(now());
            (left.open.as_ref()).is_some_and(|id| flows.iter().any(|f| f.task.id == *id))
        });
        let page = &mut self.overview.manager;
        page.on = true;
        (page.open, page.step) = left.map_or((None, None), |left| (left.open, left.step));
        (page.peek, page.compose.menu) = (false, None);
        (page.talk.terminal, page.talk.opened, page.talk.again) = (false, true, None);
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
    /// Where the keyboard goes: its terminal while that is shown, else the box.
    fn manager_focus(&self, cx: &gpui::App) -> Option<gpui::FocusHandle> {
        if !self.manager_in_front() {
            return None;
        }
        if let Some(id) = self.talk_terminal() {
            return Some(self.layout.panes.get(id)?.focus_handle(cx));
        }
        let (field, _) = self.overview.manager.compose.field.as_ref()?;
        self.has_manager().then(|| field.focus_handle(cx))
    }
    fn typing_to_manager(&self, window: &Window, cx: &gpui::App) -> bool {
        (self.manager_focus(cx)).is_some_and(|handle| handle.is_focused(window))
    }
    /// Puts the keyboard in the conversation; false when none is in front.
    pub(in crate::workbench) fn focus_manager(
        &self,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> bool {
        let handle = self.manager_focus(cx);
        if let Some(handle) = &handle {
            window.focus(handle, cx);
        }
        handle.is_some()
    }
    pub(super) fn show_talk_terminal(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.overview.manager.talk.terminal = shown;
        self.overview.manager.peek = false;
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
            self.overview.manager.compose.pick = None;
        }
        // It did start, or another is there now: what went wrong then is past.
        if let Manager::Up { terminal, .. } = self.workspace.manager() {
            let talk = &mut self.overview.manager.talk;
            let stays = (talk.tried.as_ref())
                .is_some_and(|(_, replaced)| replaced.as_ref() == Some(&terminal.id));
            if !stays {
                talk.note = None;
            }
        }
        if !self.has_manager() {
            return;
        }
        if !self.manager_open() {
            // Said, and left before it was there to hear it.
            return self.flush_said(cx);
        }
        self.ready_to_write(cx);
        self.keep_asks(cx);
        self.sync_chat(cx);
        if self.linked_manager() {
            return self.flush_said(cx);
        }
        let talk = &self.overview.manager.talk;
        if let Manager::Down {
            lost,
            last: Some(last),
            ..
        } = self.workspace.manager()
            && (talk.opened || lost)
            && talk.starting.is_none()
            && talk.note.is_none()
            && !self.agent_missing(last.runtime)
        {
            self.start_manager(None, None, cx);
        }
        self.overview.manager.talk.opened = false;
        self.flush_said(cx);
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
        talk.tried = Some((agent, replace_terminal.clone()));
        (talk.note, talk.again, talk.up) = (None, None, None);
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
            Ok(Reply::Workspace(w)) => {
                self.overview.manager.compose.pick = None;
                self.apply_host_workspace(instance, w, cx)
            }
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
        if fibo_core::task_flow::asks_you(&self.workspace, now()) {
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

    /// The Agents this computer has, `first` before the others. With none of them here it is
    /// every one Fibo knows, each marked so: one just installed is found when picked.
    pub(super) fn talk_choices(&self, first: Agent) -> Vec<Agent> {
        let (here, missing): (Vec<Agent>, Vec<Agent>) = std::iter::once(first)
            .chain(self.host.agents().into_iter().filter(|a| *a != first))
            .partition(|a| !self.agent_missing(*a));
        if here.is_empty() { missing } else { here }
    }
}
