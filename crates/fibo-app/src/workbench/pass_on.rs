//! 交给另一个 Agent 接着做: the buttons on a card whose turn the usage limit ended, and in
//! its drawer the words the new conversation would be told. Nothing starts until the user
//! has them in front of them and says so. Who it can go to and the words come from core
//! (`pass_on.rs`); the host reads the old conversation and starts the new one.
use super::forms::{plain, solid};
use super::*;
use fibo_core::delivery::Settled;
use fibo_core::pass_on::PassOn;

/// One being looked at before it starts.
pub(super) struct Passing {
    session: String,
    /// The turn it stands on, as content keys it.
    turn_key: String,
    agent: Agent,
    /// None while the host reads.
    text: Option<Result<String, String>>,
    /// The terminal it opens, the same for a second click: the host starts it once.
    terminal: String,
}

impl Workbench {
    /// `brief`: a board card, where a click opens the drawer to read it first. `self` owns
    /// the session; `host` is its machine when another window shows the card.
    pub(super) fn pass_on_row(
        &self,
        session: &str,
        brief: bool,
        host: Option<&str>,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let open = (self.tasks.pass_on.as_ref()).filter(|p| !brief && p.session == session);
        let to = self.workspace.pass_on_to(session);
        if to.is_empty() {
            return None;
        }
        let turn = self.workspace.current_turn(session)?.to_owned();
        let open = open.filter(|p| p.turn_key == turn);
        let mut buttons = div().flex().flex_wrap().gap(px(T::S6));
        for agent in to {
            let (session, turn) = (session.to_owned(), turn.clone());
            let host = host.map(str::to_owned);
            buttons = buttons.child(
                plain(button(
                    gpui::SharedString::from(format!("pass-on-{session}-{}", agent.executable())),
                    t!("交给 {agent} 接着做", agent = agent.name()),
                ))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_pass_on(host.as_deref(), &session, &turn, agent, window, cx);
                })),
            );
        }
        Some(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(T::S8))
                .child(buttons)
                .children(open.map(|p| self.passing_view(p, cx)))
                .into_any_element(),
        )
    }
    fn passing_view(&self, p: &Passing, cx: &Context<Self>) -> gpui::Div {
        let agent = p.agent.name();
        let note = |text: String| {
            div()
                .text_size(px(T::META))
                .text_color(T::color(T::muted()))
                .child(text)
        };
        let body = div()
            .p(px(T::S12))
            .rounded(px(T::CARD_RADIUS))
            .bg(T::color(T::popover()))
            .border(px(T::BORDER_WIDTH))
            .border_color(T::color(T::card_border()))
            .flex()
            .flex_col()
            .gap(px(T::S8));
        let cancel =
            plain(button("pass-on-cancel", t!("取消"))).on_click(cx.listener(|this, _, _, cx| {
                this.tasks.pass_on = None;
                cx.notify();
            }));
        let text = match &p.text {
            None => return body.child(note(t!("正在读原来的对话").into())),
            Some(Err(e)) => {
                return body
                    .child(note(t!("没能写出交接内容：{e}", e)))
                    .child(div().flex().child(cancel));
            }
            Some(Ok(text)) => text,
        };
        let copied = text.clone();
        body.child(note(t!(
            "会发给 {agent} 的话。它在同一个目录开新会话，原来的会话留着不动",
            agent
        )))
        .child(
            div()
                .id("pass-on-text")
                .max_h(px(T::HERE_HEIGHT / 2.))
                .overflow_y_scroll()
                .text_size(px(T::BODY_SIZE))
                .line_height(gpui::relative(1.5))
                .text_color(T::color(T::body()))
                .child(text.clone()),
        )
        .child(
            div()
                .flex()
                .gap(px(T::S6))
                .child(
                    solid(button("pass-on-start", t!("发给 {agent}，开始", agent))).on_click(
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.start_pass_on(cx);
                        }),
                    ),
                )
                .child(
                    plain(button(
                        "pass-on-copy",
                        self.copy_label("pass-on-copy", t!("复制")),
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_text("pass-on-copy", copied.clone(), cx)
                    })),
                )
                .child(cancel),
        )
    }
    /// Reads it where the session is, in the drawer of that machine's own board.
    pub(super) fn open_pass_on(
        &mut self,
        host: Option<&str>,
        session: &str,
        turn: &str,
        agent: Agent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = self.on_sidebar_owner(host, cx, |owner, cx| {
            owner.read_pass_on(session, turn, agent, cx)
        });
        if read.is_some()
            && let Some(index) = host.and_then(|h| self.machine_index(h))
        {
            self.open_remote_board_session(index, session, window, cx);
        }
    }
    fn read_pass_on(&mut self, session: &str, turn: &str, agent: Agent, cx: &mut Context<Self>) {
        let (session, turn, terminal) = (session.to_owned(), turn.to_owned(), id());
        self.overview.drawer = Some(session.clone());
        self.tasks.pass_on = Some(Passing {
            session: session.clone(),
            turn_key: turn.clone(),
            agent,
            text: None,
            terminal: terminal.clone(),
        });
        let ask = Request::PassOn(PassOn::Read { session, turn });
        let read = cx.background_spawn(self.store.send(ask));
        cx.spawn(async move |this, cx| {
            let text = match read.await {
                Ok(Reply::Text(text)) => Ok(text),
                Ok(_) => Err(t!("后台没有回话").into()),
                Err(e) => Err(e.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                // Another one may have been opened meanwhile.
                if let Some(p) = &mut this.tasks.pass_on
                    && p.terminal == terminal
                {
                    p.text = Some(text);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    fn start_pass_on(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.tasks.pass_on.as_ref().filter(|_| !self.store.busy()) else {
            return;
        };
        let Some(Ok(text)) = &p.text else {
            return;
        };
        let terminal = p.terminal.clone();
        let request = Request::PassOn(PassOn::Start {
            session: p.session.clone(),
            turn: p.turn_key.clone(),
            agent: p.agent,
            text: text.clone(),
            terminal: terminal.clone(),
        });
        self.begin_busy(Some(&request), cx);
        let sent = self.store.instance().map(str::to_owned);
        let job = cx.background_spawn(self.store.deliver(request));
        cx.spawn(async move |this, cx| {
            let (instance, settled, _) = job.await;
            let _ = this.update(cx, |this, cx| {
                this.end_busy();
                match settled {
                    Settled::Confirmed(Reply::Workspace(w)) => {
                        if (this.store).observe_receipt(sent.as_deref(), instance.as_deref()) {
                            this.apply_host_workspace(instance.as_deref(), w, cx);
                        }
                        this.tasks.pass_on = None;
                        this.show_passed(&terminal, cx);
                    }
                    Settled::Confirmed(_) => this.sync(cx),
                    Settled::Refused(e) => this.error = Some(t!("没能交接：{e}", e)),
                    // The same terminal id goes again, so a second click is safe.
                    Settled::Unknown { .. } => {
                        this.error = Some(
                            t!("没收到回音，新会话可能已经开了；再点一次不会开出第二个").into(),
                        );
                        this.sync(cx);
                    }
                }
                this.run_waiting(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn show_passed(&mut self, terminal: &str, cx: &mut Context<Self>) {
        let Some(tab) = self.workspace.terminal_tab(terminal).map(|t| t.id.clone()) else {
            return;
        };
        self.overview.drawer = None;
        let pane = self.reveal_launch(tab, terminal, false, None, None, cx);
        if self.host.attached()
            && let Some(pane) = pane
        {
            pane.update(cx, |pane, cx| pane.take_input(Vec::new(), cx));
        }
    }
    #[cfg(feature = "visual-test")]
    pub(super) fn visual_pass_on_read(&self) -> bool {
        (self.tasks.pass_on.as_ref()).is_some_and(|p| matches!(p.text, Some(Ok(_))))
    }
    #[cfg(feature = "visual-test")]
    pub(super) fn visual_pass_on(&mut self, cx: &mut Context<Self>) {
        let found = (self.workspace.agent_sessions.iter())
            .find_map(|s| Some((s.id.clone(), *self.workspace.pass_on_to(&s.id).first()?)));
        if let Some((session, agent)) = found
            && let Some(turn) = self.workspace.current_turn(&session).map(str::to_owned)
        {
            self.read_pass_on(&session, &turn, agent, cx);
        }
    }
}
