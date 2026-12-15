use super::*;

impl Workbench {
    pub(in crate::workbench) fn session_menu_host(&self) -> Option<&str> {
        self.layout.session_menu.as_ref()?.0.as_deref()
    }

    /// Right-click on a session row: its menu at the pointer.
    pub(in crate::workbench) fn open_session_menu(
        &self,
        host: Option<String>,
        session: &AgentSession,
        cx: &Context<Self>,
    ) -> impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static {
        let id = session.id.clone();
        cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
            this.layout.session_menu = Some((host.clone(), id.clone(), event.position));
            cx.stop_propagation();
            cx.notify();
        })
    }
    /// What the session menu lists, in order: 打开, then 置顶 / 取消置顶 for a session
    /// whose terminal runs (the pin being that terminal), 重命名, 标记完成 (撤销结局 once
    /// it has an ending), 关闭终端, and last 放弃 while it is not given up.
    pub(in crate::workbench) fn session_menu_entries(
        &self,
        id: &str,
    ) -> Vec<(&'static str, SessionAction)> {
        let Some(session) = self.workspace.agent_sessions.iter().find(|s| s.id == id) else {
            return vec![];
        };
        let terminal = live_terminal(&self.workspace, session).map(|t| t.id.clone());
        let mut out = vec![(t!("打开"), SessionAction::Open)];
        if let Some(t) = terminal.as_ref().filter(|_| self.can_pin()) {
            let pinned = self.pins().contains(t);
            out.push((
                if pinned {
                    t!("取消置顶")
                } else {
                    t!("置顶")
                },
                SessionAction::Pin(t.clone()),
            ));
        }
        out.push((t!("重命名"), SessionAction::Rename));
        out.push(match session.outcome {
            Outcome::Open => (t!("标记完成"), SessionAction::Settle(Outcome::Completed)),
            _ => (t!("撤销结局"), SessionAction::Settle(Outcome::Open)),
        });
        if let Some(t) = terminal {
            out.push((t!("关闭终端"), SessionAction::Close(t)));
        }
        if session.outcome != Outcome::Abandoned {
            out.push((t!("放弃"), SessionAction::Settle(Outcome::Abandoned)));
        }
        out
    }
    pub(in crate::workbench) fn session_menu_view(
        &self,
        host: Option<&str>,
        id: &str,
        position: gpui::Point<gpui::Pixels>,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let owner = self.sidebar_source(host, cx)?;
        let opened = (host.map(str::to_owned), id.to_owned(), position);
        let entries: Vec<_> = owner
            .session_menu_entries(id)
            .into_iter()
            .map(|(name, action)| {
                let opened = opened.clone();
                button(
                    gpui::SharedString::from(format!("session-menu-{name}")),
                    name,
                )
                .w_full()
                .justify_start()
                .border_0()
                .when(name == t!("放弃"), |d| d.text_color(Tone::Danger.ink()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.layout.session_menu.as_ref() != Some(&opened) {
                        return;
                    }
                    this.layout.session_menu = None;
                    this.dispatch_session_action(
                        opened.0.as_deref(),
                        &opened.1,
                        &action,
                        window,
                        cx,
                    );
                    cx.notify();
                }))
                .into_any_element()
            })
            .collect();
        (!entries.is_empty()).then(|| {
            self.popup(position, entries, cx, |this| {
                this.layout.session_menu = None
            })
        })
    }

    /// Menu commands address the session that was clicked. Bring the owner
    /// forward when the command needs its main area or a close confirmation.
    pub(in crate::workbench) fn dispatch_session_action(
        &mut self,
        host: Option<&str>,
        id: &str,
        action: &SessionAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drawn = self.shows_host(host);
        let run = self.on_sidebar_owner(host, cx, |owner, cx| {
            if let SessionAction::Pin(terminal) | SessionAction::Close(terminal) = action {
                let live = owner
                    .workspace
                    .agent_sessions
                    .iter()
                    .find(|s| s.id == id)
                    .and_then(|s| live_terminal(&owner.workspace, s));
                if live.is_none_or(|t| t.id != *terminal) {
                    return false;
                }
            }
            owner.session_action(id, action, drawn, window, cx);
            true
        });
        if run == Some(true)
            && matches!(
                action,
                SessionAction::Open | SessionAction::Continue | SessionAction::Close(_)
            )
        {
            self.show_sidebar_owner(host, window, cx);
        }
        cx.notify();
    }

    fn session_action(
        &mut self,
        id: &str,
        action: &SessionAction,
        drawn: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            SessionAction::Open | SessionAction::Continue => {
                if let Some(s) = self.workspace.agent_sessions.iter().find(|s| s.id == id) {
                    let s = s.clone();
                    if matches!(action, SessionAction::Continue) {
                        self.continue_session(&s, window, cx);
                    } else {
                        self.open_session(&s, window, cx);
                    }
                }
            }
            SessionAction::Pin(terminal) => self.toggle_pin(terminal, cx),
            SessionAction::Rename => self.rename_session(id, window, cx),
            SessionAction::Close(terminal) => self.close_pane(terminal, cx),
            SessionAction::Settle(outcome) => {
                if let Some(s) = self.workspace.agent_sessions.iter().find(|s| s.id == id) {
                    let s = s.clone();
                    // 标记完成 plays its animation on the session's pane when one shows it.
                    self.settle_session(&s, outcome.clone(), drawn, cx);
                }
            }
        }
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    /// With a waiting turn, close must bring up the owning confirmation.
    /// This runs only in the two-host fixture, never the real selection walk.
    pub(crate) fn visual_check_session_menus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let remote = self.machine_host(0).unwrap();
        let mut menus = Vec::new();
        for (host, term) in [(Some(remote.as_str()), "far"), (None, "here")] {
            let (id, before, entries) = self
                .on_sidebar_owner(host, cx, |owner, _| {
                    let id = owner.current_agent(term).unwrap().id.clone();
                    let before = owner.workspace.content.get(&id).unwrap().clone();
                    Self::visual_history_waiting(&mut owner.workspace, &id);
                    owner.facts.forget();
                    assert!(interrupts(
                        &owner.running_agents(&Closing::Pane(term.into()))
                    ));
                    let entries = owner.session_menu_entries(&id);
                    (id, before, entries)
                })
                .unwrap();
            let close = &entries
                .iter()
                .find(|(name, _)| *name == t!("关闭终端"))
                .unwrap()
                .1;
            self.dispatch_session_action(host, &id, close, window, cx);
            let active = self.shown_workbench(cx);
            assert!(
                active.visual_confirming_close(),
                "no close confirmation on {term}"
            );
            assert_eq!(self.visual_hosts().0.as_deref(), host);
            self.on_sidebar_owner(host, cx, |owner, cx| {
                owner.visual_cancel_close(cx);
                owner.workspace.content.insert(id, before);
                owner.facts.forget();
            })
            .unwrap();
            menus.push(
                entries
                    .into_iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
            );
        }
        assert_eq!(menus[0], menus[1]);
    }
}
