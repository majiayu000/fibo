//! Peek: a session's live screen floated over the current tab.
//! An approval on it is answered from its title bar; 「↗ 打开」 switches to it for real.
use super::*;

pub(super) struct Peek {
    pub(super) terminal: String,
    pub(super) session: String,
    /// Its own attachment, in peek mode: it never resizes the terminal. Closing the peek
    /// drops it and the attachment with it; nothing keeps running.
    pub(super) pane: Entity<Pane>,
    /// An answer sent to the host and not replied to yet.
    pub(super) answering: bool,
    /// Why the host turned the last answer down, e.g. it was answered in the pane already.
    pub(super) note: Option<String>,
    /// 「关闭终端」 was clicked once on another machine's terminal: it asks before ending it.
    pub(super) confirm_end: bool,
    /// Set for another machine's terminal: what its title bar says, from that machine's
    /// card, and the link its answers go over. Nothing to open here.
    pub(super) remote: Option<RemoteTitle>,
}

#[derive(Clone)]
pub(super) struct RemoteTitle {
    pub(super) title: String,
    /// That machine's display name, for the band above the title bar.
    pub(super) host: String,
    pub(super) status: Option<Status>,
    /// Stable machine key (`Spec::host` in `machines.json`), and the terminal's id there.
    pub(super) machine: String,
    pub(super) terminal: String,
}

/// Capture what the buttons mean when drawn, including which machine owns them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PeekApproval {
    machine: Option<String>,
    terminal: String,
    target: ControlTarget,
    question: String,
    instance: String,
}

impl PeekApproval {
    fn request(&self, allow: bool) -> Request {
        Request::AnswerInstance {
            instance: self.instance.clone(),
            answer: ApprovalAnswer {
                id: self.terminal.clone(),
                target: Some(self.target.clone()),
                question: self.question.clone(),
                allow,
                ..Default::default()
            },
        }
    }
}

impl RemoteTitle {
    pub(super) fn presentation(
        &self,
        card: Option<&fibo_remote::protocol::Card>,
    ) -> (Option<Status>, String, Option<PeekApproval>) {
        match card {
            Some(card) => (
                card.status.as_deref().and_then(Status::from_key),
                super::machines::shown_title(card),
                card.approval
                    .as_ref()
                    .filter(|q| !q.is_empty())
                    .and_then(|question| {
                        Some(PeekApproval {
                            machine: Some(self.machine.clone()),
                            terminal: card.id.clone(),
                            target: fibo_core::remote_cards::control_target(card)?,
                            question: question.clone(),
                            instance: card.wait_instance.clone()?,
                        })
                    }),
            ),
            // The open pane can outlive its card. Keep the opening header in that case.
            None => (self.status, self.title.clone(), None),
        }
    }
}

impl Workbench {
    /// A row's click, or a click on a branch under it.
    pub(super) fn click_row(
        &mut self,
        host: Option<&str>,
        session: &AgentSession,
        done_key: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Peeking depends on visibility, not on which machine owns the row.
        // In particular, a local pane underneath a remote one isn't visible.
        let view = match host {
            None => None,
            Some(host) => {
                let Some(view) = self.machine_view_by_host(host) else {
                    return;
                };
                Some(view)
            }
        };
        let owner = view.as_ref().map_or(&*self, |v| v.read(cx));
        if let Some(key) = done_key
            && super::sidebar_flat::completed_card_needed(&owner.workspace, session)
        {
            self.toggle_done(key, cx);
            return;
        }
        let terminal = owner.row_terminal(session).map(str::to_owned);
        let hidden = !self.shows_host(host)
            || terminal
                .as_ref()
                .is_some_and(|t| !owner.layout.panes.contains_key(t));
        self.layout.done_open = None;
        if done_key.is_none()
            && let Some(terminal) = terminal
        {
            let peek = hidden && crate::ui::peek::enabled(cx);
            if let (Some(host), Some(view)) = (host, view) {
                let Some(index) = self.machine_index(host) else {
                    return;
                };
                // You can still look at a machine put aside without re-enabling its menus.
                if peek || self.machine_quiet(index) {
                    // A quiet space has real rows but no exported terminal cards.
                    // Recheck the clicked conversation on this exact connection.
                    let owner = view.read(cx);
                    let Some(current) = owner.workspace.agent_sessions.iter().find(|s| {
                        s.id == session.id && owner.row_terminal(s) == Some(terminal.as_str())
                    }) else {
                        return;
                    };
                    let machine = crate::sync::lock(&self.machines[index].view);
                    let title = RemoteTitle {
                        title: owner.session_title(current),
                        host: machine
                            .machine
                            .as_ref()
                            .map_or_else(|| host.to_owned(), |m| m.name.clone()),
                        status: Some(status_of(&owner.workspace, current)),
                        machine: host.to_owned(),
                        terminal,
                    };
                    drop(machine);
                    self.open_remote_terminal(index, title, session.id.clone(), window, cx);
                    return;
                }
            } else if peek {
                self.open_peek(session, terminal, window, cx);
                return;
            }
        }
        self.dispatch_session_action(
            host,
            &session.id,
            &super::sidebar_list::SessionAction::Open,
            window,
            cx,
        );
    }
    pub(super) fn open_peek(
        &mut self,
        session: &AgentSession,
        terminal: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .peek
            .as_ref()
            .is_none_or(|p| p.remote.is_some() || p.terminal != terminal || p.session != session.id)
        {
            let pane = cx.new(|cx| {
                let mut pane = Pane::new(self.store.socket(), &terminal, false, cx);
                pane.peek = true;
                pane
            });
            cx.observe(&pane, |this, _, cx| this.pane_changed(cx))
                .detach();
            // Typing in the peek is typing: it brings a space put aside back too.
            cx.subscribe(&pane, |this, pane, event, cx| {
                if matches!(event, crate::terminal::pane::PaneEvent::Typed) {
                    this.typed_in_pane(&pane, cx);
                }
            })
            .detach();
            self.peek = Some(Peek {
                terminal,
                session: session.id.clone(),
                pane,
                answering: false,
                note: None,
                confirm_end: false,
                remote: None,
            });
            // Looked at: a turn it finished out of view is not waiting to be read.
            self.track_seen(cx);
        }
        self.focus_peek(window, cx);
    }
    /// A new choice wins even if the underlying tab and pane never change.
    pub(super) fn focus_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_host_pick();
        self.cancel_pending_notice(cx);
        // Back may have just restored the host underneath. Its queued
        // terminal must take focus before the peek, not on the next frame.
        if let Some(view) = self.hosted_view()
            && view.read(cx).hosts.go.is_some()
        {
            view.update(cx, |w, cx| w.settle_hosts(window, cx));
        }
        if let Some(peek) = &self.peek {
            window.focus(&peek.pane.focus_handle(cx), cx);
        }
        cx.notify();
    }
    /// An explicit navigation brings the chosen workbench to the foreground.
    pub(super) fn reveal_workbench(&mut self, cx: &mut Context<Self>) {
        if self.hosts.embedded {
            cx.emit(super::hosts::HostEvent::RevealWorkbench);
            return;
        }
        self.cancel_pending_notice(cx);
        self.close_peek(cx);
    }
    pub(super) fn close_peek(&mut self, cx: &mut Context<Self>) {
        self.hosts.closing = None;
        if self.peek.take().is_some() {
            self.nav.pending_focus = true;
            cx.notify();
        }
    }
    /// Explicitly dismissing the focused peek returns input to the workbench beneath it.
    pub(super) fn dismiss_peek(&mut self, cx: &mut Context<Self>) {
        if self.peek.is_some() {
            self.reveal_workbench(cx);
            self.restore_shown_focus(cx);
        }
    }
    /// A tab that now shows the peeked terminal takes it over: two attachments to one
    /// terminal would leave the tab's read-only.
    pub(super) fn drop_shown_peek(&mut self, shown: &[String]) {
        if self.shows_host(None)
            && self
                .peek
                .as_ref()
                .is_some_and(|p| p.remote.is_none() && shown.contains(&p.terminal))
        {
            self.peek = None;
        }
    }
    /// While a peek covers it, the session of the pane underneath: its row keeps an
    /// outline beside the peeked row's selection, so where Esc goes back to stays in view.
    pub(super) fn peek_home(&self, session: &str) -> bool {
        self.peek.is_some()
            && self
                .nav
                .focused
                .as_ref()
                .and_then(|id| self.current_agent(id))
                .is_some_and(|s| s.id == session)
    }
    fn peek_approval(&self) -> Option<PeekApproval> {
        let peek = self.peek.as_ref()?;
        if let Some(r) = &peek.remote {
            return self.remote_peek_header(r).2;
        }
        let c = self.workspace.content.get(&peek.session)?;
        if c.approval.is_empty() {
            return None;
        }
        Some(PeekApproval {
            machine: None,
            terminal: peek.terminal.clone(),
            target: ControlTarget {
                session: peek.session.clone(),
                turn: self
                    .workspace
                    .current_turn(&peek.session)
                    .unwrap_or_default()
                    .to_owned(),
            },
            question: c.approval.clone(),
            instance: c.wait_instance.clone()?,
        })
    }
    fn answer_peek(&mut self, shown: &PeekApproval, allow: bool, cx: &mut Context<Self>) {
        if self.peek_approval().as_ref() != Some(shown) {
            if let Some(peek) = self.peek.as_mut() {
                peek.note = Some(t!("画面上的审批已经换了一条，请重新看一眼").into());
            }
            cx.notify();
            return;
        }
        let Some(peek) = self.peek.as_mut().filter(|p| !p.answering) else {
            return;
        };
        peek.answering = true;
        peek.note = None;
        let terminal = peek.terminal.clone();
        let remote = peek.remote.clone();
        let machine = remote.as_ref().map(|r| r.machine.clone());
        let request = shown.request(allow);
        let task = match &remote {
            Some(r) => cx.background_spawn(self.answer_remote(r, request, cx)),
            None => cx.background_spawn(self.store.send(request)),
        };
        match &machine {
            Some(host) => self.work_began_on_machine(host, cx),
            None => self.work_began_on_terminal(&terminal, cx),
        }
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if let Some(peek) = this.peek.as_mut().filter(|p| p.terminal == terminal) {
                    peek.answering = false;
                    peek.note = result.err().map(|e| e.to_string());
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
    fn remote_peek_header(
        &self,
        remote: &RemoteTitle,
    ) -> (Option<Status>, String, Option<PeekApproval>) {
        self.with_remote_peek_card(remote, |card| remote.presentation(Some(card)))
            .unwrap_or_else(|| remote.presentation(None))
    }

    pub(super) fn peek_view(&self, peek: &Peek, cx: &Context<Self>) -> gpui::AnyElement {
        let session = match &peek.remote {
            Some(_) => None,
            None => self
                .workspace
                .agent_sessions
                .iter()
                .find(|s| s.id == peek.session),
        };
        let (group, title, approval) = match &peek.remote {
            Some(remote) => self.remote_peek_header(remote),
            None => (
                session.map(|s| status_of(&self.workspace, s)),
                session
                    .map(|s| self.session_title(s))
                    .unwrap_or_else(|| t!("终端").into()),
                self.peek_approval(),
            ),
        };
        let remote = peek.remote.is_some();
        // Another machine's terminal is typed into and ended here while it is reached.
        let reached =
            (peek.remote.as_ref()).is_some_and(|r| self.machine_view_by_host(&r.machine).is_some());
        let read_only = remote && !reached;
        let ends = remote && reached;
        let state = match (&approval, group) {
            (Some(_), _) => Some(t!("等你批准").to_owned()),
            (None, Some(g)) => Some(g.label().to_owned()),
            _ => None,
        };
        let open = session.cloned();
        let bar = div()
            .h(px(T::ROW + T::S8))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(T::S8))
            .px(px(T::S12))
            .border_b(px(T::BORDER_WIDTH))
            .border_color(T::color(T::border()))
            .bg(T::color(T::panel()))
            .when_some(group, |d, g| d.child(dot(g)))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(T::MONO_SIZE))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .when_some(state, |d, s| {
                d.child(
                    label(s)
                        .flex_shrink_0()
                        .text_size(px(T::CHIP_SIZE))
                        .text_color(group.map_or(T::color(T::muted()), |g| g.colors().1)),
                )
            })
            .child(div().flex_1())
            // Only an approval the screen rules recognize gets the two answers; anything
            // else (a choice, an unrecognized prompt) is answered by typing or in its tab.
            .when_some(approval, |d, approval| {
                let yes = approval.clone();
                let busy = peek.answering;
                d.child(
                    button("peek-allow", t!("允许一次"))
                        .bg(T::color(T::raised()))
                        .text_color(T::color(T::link()))
                        .when(busy, |b| b.opacity(0.5))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.answer_peek(&yes, true, cx)),
                        ),
                )
                .child(
                    button("peek-deny", t!("拒绝"))
                        .when(busy, |b| b.opacity(0.5))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.answer_peek(&approval, false, cx)
                        })),
                )
            })
            .when(ends, |d| match peek.confirm_end {
                false => d.child(button("peek-end", t!("关闭终端")).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(p) = &mut this.peek {
                            p.confirm_end = true;
                        }
                        cx.notify();
                    },
                ))),
                true => d
                    .child(label(t!("关掉那边这个终端？")).text_size(px(T::CHIP_SIZE)))
                    .child(
                        button("peek-end-yes", t!("关闭"))
                            .text_color(Tone::Danger.ink())
                            .on_click(cx.listener(|this, _, _, cx| this.end_remote(cx))),
                    )
                    .child(button("peek-end-no", t!("取消")).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(p) = &mut this.peek {
                                p.confirm_end = false;
                            }
                            cx.notify();
                        },
                    ))),
            })
            .when(!remote, |d| {
                d.child(button("peek-open", t!("↗ 打开")).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.close_peek(cx);
                        if let Some(s) = &open {
                            this.open_session(s, window, cx);
                        }
                    },
                )))
            })
            .child(
                button("peek-close", "✕")
                    .aria_label(t!("关闭偷看"))
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss_peek(cx))),
            );
        // A band says what this is: a layer over the tab, whose machine gets the typing
        // (direction C, docs/multi-machine/peek-marker.html, chosen 11-04).
        let (what, how) = match &peek.remote {
            Some(r) if read_only => {
                let why = t!("只读：没连上");
                (t!("正在偷看 {host} 上的终端", host = &r.host), why)
            }
            Some(r) => (
                t!("正在偷看 {host} 上的终端", host = &r.host),
                t!("打的字会发到那台电脑"),
            ),
            None => (t!("正在偷看").to_owned(), t!("这个会话不在当前标签里")),
        };
        let band = div()
            .h(px(T::ROW))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(T::S8))
            .px(px(T::S12))
            .bg(T::color(T::accent()))
            .text_size(px(T::META))
            .text_color(T::color(T::on_accent()))
            .child(div().font_weight(gpui::FontWeight::MEDIUM).child(what))
            .child(div().opacity(0.75).child(t!("· {how} · Esc 关闭", how)));
        div()
            .id("peek")
            .absolute()
            .inset_0()
            .m(px(T::S12))
            .occlude()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(T::PANE_RADIUS))
            .border(px(T::BORDER_WIDTH))
            .border_color(T::color(T::control()))
            .bg(T::color(T::pane()))
            .shadow_lg()
            // Esc closes the peek and never reaches the Agent, where it would mean 「No」.
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                let k = &event.keystroke;
                if k.key == "escape" && !k.modifiers.modified() {
                    this.dismiss_peek(cx);
                    cx.stop_propagation();
                }
            }))
            .child(band)
            .child(bar)
            .when_some(peek.note.clone(), |d, note| {
                d.child(
                    label(note)
                        .px(px(T::S12))
                        .py(px(T::S4))
                        .text_size(px(T::META))
                        .text_color(Tone::Danger.ink()),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .pl(px(T::S4))
                    .child(peek.pane.clone()),
            )
            .into_any_element()
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub fn visual_peek_show_tab(&mut self, title: &str, cx: &mut Context<Self>) {
        let tab = self
            .workspace
            .tabs
            .iter()
            .find(|t| super::visual::visual_tab_is(&self.workspace, t, title))
            .expect("tab");
        self.nav.space = tab.space.clone();
        self.nav.tab = Some(tab.id.clone());
        self.go(Navigate::Fixture(false), cx);
        self.nav.focused = None;
        self.sync_panes(cx);
        cx.notify();
    }
    /// The sidebar row's click for the session in `terminal`; whether a peek opened.
    pub fn visual_peek_row(
        &mut self,
        terminal: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(s) = self
            .workspace
            .agent_sessions
            .iter()
            .find(|s| s.current && s.terminal.as_deref() == Some(terminal))
            .cloned()
        else {
            return false;
        };
        self.click_row(None, &s, None, window, cx);
        self.peek.is_some()
    }
    /// The peeked terminal, the approval it offers to answer, and the host's last refusal.
    pub fn visual_peek_state(&self) -> Option<(String, Option<String>, Option<String>)> {
        let p = self.peek.as_ref()?;
        Some((
            p.terminal.clone(),
            self.peek_approval().map(|a| a.question),
            p.note.clone(),
        ))
    }
    pub fn visual_peek_answer(&mut self, allow: bool, cx: &mut Context<Self>) {
        if let Some(shown) = self.peek_approval() {
            self.answer_peek(&shown, allow, cx);
        }
    }
    pub fn visual_peek_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.peek
            .as_ref()
            .is_some_and(|p| p.pane.focus_handle(cx).is_focused(window))
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    /// The pins 置顶 lists: those whose terminal still runs.
    pub fn visual_pins(&self) -> Vec<String> {
        (self.pins().iter())
            .filter(|id| {
                (self.workspace.terminals.iter())
                    .any(|t| &t.id == *id && t.state == ProcessState::Running)
            })
            .cloned()
            .collect()
    }
}

/// The outline over the row a peek will go back to; drawn on top, so rows keep their size.
pub(super) fn peek_home_outline() -> gpui::Div {
    div()
        .absolute()
        .inset_0()
        .rounded(px(T::CONTROL_RADIUS))
        .border(px(T::BORDER_WIDTH))
        .border_color(T::color(T::control()))
}

#[cfg(all(test, feature = "visual-test"))]
#[gpui::test]
fn back_restores_preview_over_its_original_tab(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let here = crate::workbench::tests::bench(cx, "here", fibo_core::sample::every_state());
    here.update_in(cx, |w, window, cx| {
        w.store.begin_busy(None);
        w.nav.space = "space".into();
        w.nav.tab = Some("tab-running".into());
        w.nav.focused = Some("pty-running".into());
        let s = w.workspace.current_agent("pty-review").unwrap().clone();
        w.open_peek(&s, "pty-review".into(), window, cx);
        assert_eq!(w.here_key(cx).as_deref(), Some("review"));
        w.open_notice("error", window, cx);
        assert_eq!(w.here_key(cx).as_deref(), Some("error"));
        w.go_back(window, cx);
        assert_eq!(w.here_key(cx).as_deref(), Some("review"));
        assert_eq!(w.nav.tab.as_deref(), Some("tab-running"));
        w.go_back(window, cx);
        assert_eq!(w.here_key(cx).as_deref(), Some("error"));
        w.go_back(window, cx);
        w.dismiss_peek(cx);
        assert_eq!(w.here_key(cx).as_deref(), Some("running"));

        // A later session on the same terminal must never inherit the preview.
        w.open_peek(&s, "pty-review".into(), window, cx);
        w.open_notice("error", window, cx);
        let reused = w
            .workspace
            .agent_sessions
            .iter_mut()
            .find(|a| a.id == s.id)
            .unwrap();
        reused.id = "replacement".into();
        w.workspace.revision += 1;
        w.go_back(window, cx);
        assert!(w.peek.is_none());
        assert_eq!(w.here_key(cx).as_deref(), Some("running"));
    });
}
