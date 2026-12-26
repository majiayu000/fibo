use super::*;

impl ShownSession {
    /// Only the parent can reverse a parent closure. Both the expanded row and
    /// the context menu take you there without changing either outcome.
    pub(in crate::workbench) fn ending_action(
        &self,
        undo: &'static str,
    ) -> (&'static str, SessionAction) {
        if let Some(id) = &self.closed_task {
            return (t!("打开待办详情"), SessionAction::ParentTodo(id.clone()));
        }
        let (label, next) = match self.seen.outcome {
            Outcome::Open => (t!("标记完成"), Outcome::Completed),
            _ => (undo, Outcome::Open),
        };
        (label, SessionAction::Settle(next, Box::new(self.clone())))
    }
}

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
            let Some(shown) = this
                .sidebar_source(host.as_deref(), cx)
                .and_then(|w| w.shown_session(&id))
            else {
                return;
            };
            this.layout.session_menu = Some((host.clone(), shown, event.position));
            cx.stop_propagation();
            cx.notify();
        })
    }
    /// What the session menu lists, in order: 打开, then 置顶 / 取消置顶 for a session
    /// whose terminal runs (the pin being that terminal), 重命名, 标记完成 (撤销结局 once
    /// it has an ending), 关闭终端, and last 放弃 while it is not given up.
    pub(in crate::workbench) fn session_menu_entries(
        &self,
        session: &ShownSession,
    ) -> Vec<(&'static str, SessionAction)> {
        let terminal = session.terminal.clone();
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
        out.push(session.ending_action(t!("撤销结局")));
        if let Some(t) = terminal {
            out.push((t!("关闭终端"), SessionAction::Close(t)));
        }
        if session.closed_task.is_none() && session.seen.outcome != Outcome::Abandoned {
            out.push((
                t!("放弃"),
                SessionAction::Settle(Outcome::Abandoned, Box::new(session.clone())),
            ));
        }
        out
    }
    pub(in crate::workbench) fn session_menu_view(
        &self,
        host: Option<&str>,
        shown: &ShownSession,
        position: gpui::Point<gpui::Pixels>,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let owner = self.sidebar_source(host, cx)?;
        let opened = (host.map(str::to_owned), shown.clone(), position);
        let entries: Vec<_> = owner
            .session_menu_entries(shown)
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
                        &opened.1.id,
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
            owner.session_action(id, action, drawn, window, cx)
        });
        if run == Some(false)
            && host.is_some()
            && matches!(
                action,
                SessionAction::Settle(..) | SessionAction::ParentTodo(_)
            )
        {
            // A local refusal has no host receipt to forward out of the embedded view.
            self.error = self
                .sidebar_source(host, cx)
                .and_then(|owner| owner.error.clone());
            self.unsure = None;
        }
        if run == Some(true)
            && matches!(
                action,
                SessionAction::Open
                    | SessionAction::Continue
                    | SessionAction::Close(_)
                    | SessionAction::ParentTodo(_)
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
    ) -> bool {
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
            SessionAction::ParentTodo(task) => {
                if self.shown_session(id).and_then(|s| s.closed_task).as_ref() != Some(task)
                    || !self.workspace.tasks.iter().any(|t| t.id == *task)
                {
                    self.error = Some(t!("卡片已变化，请看过当前内容再操作").into());
                    self.unsure = None;
                    cx.notify();
                    return false;
                }
                self.go(Navigate::Task(task.clone()), cx);
            }
            SessionAction::Settle(outcome, shown) => {
                return self.settle_session(shown, outcome.clone(), drawn, cx);
            }
        }
        true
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
                    let entries = owner.session_menu_entries(&owner.shown_session(&id).unwrap());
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

#[cfg(all(test, feature = "visual-test"))]
#[gpui::test]
fn undo_names_closing_owner(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    for outcome in [Outcome::Completed, Outcome::Abandoned] {
        let mut ws = fibo_core::sample::every_state();
        ws.agent_sessions.retain(|s| s.id == "tasked");
        ws.agent_sessions[0].current = false;
        ws.task_outcomes.insert("task".into(), outcome.clone());
        let bench = crate::workbench::tests::bench(cx, "here", ws);
        bench.update_in(cx, |w, window, cx| {
            let shown = w.shown_session("tasked").unwrap();
            let menu = w.session_menu_entries(&shown);
            assert!(
                !menu
                    .iter()
                    .any(|(_, a)| matches!(a, SessionAction::Settle(..)))
            );
            let (label, action) = shown.ending_action(t!("撤销完成"));
            assert_eq!(label, t!("打开待办详情"));
            assert!(
                menu.iter()
                    .any(|(_, a)| matches!(a, SessionAction::ParentTodo(task) if task == "task"))
            );
            w.dispatch_session_action(None, "tasked", &action, window, cx);
            assert_eq!(w.nav.task_detail.as_deref(), Some("task"));
            assert_eq!(w.workspace.task_outcomes["task"], outcome);
            assert_eq!(w.workspace.agent_sessions[0].outcome, Outcome::Open);
            w.nav.task_detail = None;
            w.workspace.task_outcomes.clear();
            w.dispatch_session_action(None, "tasked", &action, window, cx);
            assert!(w.nav.task_detail.is_none());
            let shown = w.shown_session("tasked").unwrap();
            assert!(matches!(
                shown.ending_action(t!("撤销结局")).1,
                SessionAction::Settle(Outcome::Completed, _)
            ));
        });
    }
}
