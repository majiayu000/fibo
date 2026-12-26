//! The pane menu's rows, and its 中断: for an Agent the host decides how and watches it end,
//! the same two requests as a phone's 停下. Ctrl-C would open a menu on a running Codex and
//! quit an idle one; in a shell it is what the row says.
use super::*;

pub(super) const INTERRUPT_TURN: &str = tk!("中断这一轮");
pub(super) const INTERRUPT_SHELL: &str = tk!("中断（Ctrl-C）");

/// The pane menu's items in four groups (None draws a rule between them): layout,
/// text, the session and its todo, then what stops or closes something. Items are Chinese
/// keys, which are also the action ids; the menu shows them with `i18n::say`.
/// `agent`: this was not a known shell when the menu opened.
pub(super) fn menu_rows(zoomed: bool, agent: bool) -> Vec<Option<&'static str>> {
    vec![
        Some(tk!("向右分屏")),
        Some(tk!("向下分屏")),
        Some(if zoomed { tk!("还原") } else { tk!("放大") }),
        Some(tk!("移到标签…")),
        None,
        Some(tk!("复制")),
        Some(tk!("粘贴")),
        Some(tk!("搜索滚动内容")),
        Some(tk!("在编辑器里看滚动内容")),
        None,
        Some(tk!("为什么是这个状态")),
        Some(tk!("为这个待办开一个会话")),
        Some(tk!("挂到待办…")),
        Some(tk!("取消关联")),
        None,
        Some(if agent {
            INTERRUPT_TURN
        } else {
            INTERRUPT_SHELL
        }),
        Some(tk!("停止 Agent")),
        Some(tk!("关闭窗格")),
    ]
}

/// Why 中断这一轮 is off: an Agent that is not working has no turn to interrupt, and a key
/// meant for one could quit it. None: it is on.
pub(super) fn interrupt_off(phase: Option<Phase>, interrupting: bool) -> Option<&'static str> {
    if interrupting {
        return Some(t!("正在中断，等它停下"));
    }
    (phase != Some(Phase::Working)).then_some(t!("它这会儿没在干活，没有要中断的"))
}

fn shell(w: &Workspace, seen: &RecognitionStatus, id: &str) -> bool {
    w.terminals
        .iter()
        .any(|t| t.id == id && t.state == ProcessState::Running)
        && !w.agent_starts.contains_key(id)
        && !seen.terminal_notes.contains_key(id)
        && fibo_core::remote_cards::agent(w, seen, id).is_none()
}

enum Interrupt<'a> {
    Shell,
    Turn(&'a AgentRun, &'a str),
}

impl PaneMenu {
    /// An old click cannot pick up a replacement menu, even on the same terminal.
    fn still_open(&self, current: Option<&Self>) -> bool {
        current.is_some_and(|m| {
            m.page == self.page
                && m.terminal == self.terminal
                && m.task == self.task
                && m.shell == self.shell
                && m.shown == self.shown
        })
    }

    /// Opening a menu in a split does not give it the tab's default todo.
    /// Recheck the conversation and its run, even if another one works on the same todo.
    pub(super) fn task<'a>(
        &self,
        w: &'a Workspace,
        session: Option<&AgentSession>,
    ) -> Result<&'a Task, &'static str> {
        let id = self.task.as_deref().ok_or(t!("这个窗格没有关联待办"))?;
        let same_owner = match (&self.shown, session) {
            (None, None) => true,
            (Some(shown), Some(s)) => shown.id == s.id && shown.run == w.session_run(s),
            _ => false,
        };
        w.pane_task(&self.terminal, session)
            .filter(|t| same_owner && t.id == id)
            .ok_or(t!("待办或对话已变，请重新打开菜单"))
    }

    fn interrupt(
        &self,
        w: &Workspace,
        seen: &RecognitionStatus,
        busy: bool,
    ) -> Result<Interrupt<'_>, &'static str> {
        let id = &self.terminal;
        let changed = t!("终端中的对话或轮次已变，请看一下再操作");
        let unknown = t!("Agent 进程身份未确认，未发送停止信号");
        if self.shell {
            return shell(w, seen, id)
                .then_some(Interrupt::Shell)
                .ok_or(changed);
        }
        let shown = self.shown.as_ref().ok_or(unknown)?;
        let SeenSession { turn, .. } = &shown.seen;
        let run = shown
            .run
            .as_ref()
            .filter(|r| !r.token.is_empty())
            .ok_or(unknown)?;
        let session = w
            .current_agent(id)
            .filter(|s| {
                s.id == shown.id
                    && !turn.is_empty()
                    && w.current_turn(&s.id) == Some(turn.as_str())
                    && live_terminal(w, s).is_some()
            })
            .ok_or(changed)?;
        if w.session_run(session).as_ref() != Some(run) {
            return Err(t!("Agent 进程身份已变化，未发送停止信号"));
        }
        if let Some(reason) = interrupt_off(Some(status_of(w, session).phase()), busy) {
            return Err(reason);
        }
        Ok(Interrupt::Turn(run, turn))
    }
}

fn interrupt_requests(run: &AgentRun, turn: &str) -> [Request; 2] {
    let control = |action| Request::ControlAgent {
        id: run.terminal.clone(),
        target: ControlTarget {
            session: run.session.clone(),
            turn: turn.to_owned(),
        },
        action,
    };
    [
        control(AgentControl::Interrupt {
            run: run.token.clone(),
        }),
        control(AgentControl::AwaitInterrupt {
            run: run.token.clone(),
        }),
    ]
}

/// One dedicated link for both receipts. A dropped reply is not permission
/// to press Escape a second time, even if the same turn is still visible.
fn interrupt_and_wait(
    mut stream: fibo_platform::local::Stream,
    [interrupt, confirm]: [Request; 2],
) -> std::io::Result<()> {
    crate::attach::greet(&mut stream, fibo_core::delivery::ATTEMPT_TIMEOUT)?;
    for (request, confirming) in [(interrupt, false), (confirm, true)] {
        send(&mut stream, CONTROL, &request)?;
        match (confirming, receive_reply(&mut stream)?) {
            (false, Reply::Ok) | (true, Reply::Interrupted { .. }) => {}
            (_, Reply::Error(why)) => return Err(std::io::Error::other(why)),
            _ => {
                let step = if confirming {
                    "AwaitInterrupt"
                } else {
                    "Interrupt"
                };
                return Err(std::io::Error::other(t!(
                    "后台的回复不对：{other}",
                    other = step
                )));
            }
        }
    }
    Ok(())
}

impl Workbench {
    pub(super) fn pane_menu(
        &self,
        id: &str,
        position: gpui::Point<gpui::Pixels>,
        path: Option<crate::terminal::pane::Hovered>,
    ) -> PaneMenu {
        let shown = self.shown_pane(id);
        PaneMenu {
            task: self
                .workspace
                .pane_task(id, self.current_agent(id))
                .map(|t| t.id.clone()),
            shell: shown.is_none() && shell(&self.workspace, self.store.recognition(), id),
            shown,
            terminal: id.to_owned(),
            position,
            page: MenuPage::Main,
            path,
        }
    }

    pub(super) fn take_menu_task(
        &mut self,
        opened: &PaneMenu,
        cx: &mut Context<Self>,
    ) -> Option<Task> {
        let result = if opened.still_open(self.layout.menu.as_ref()) {
            self.layout.menu = None;
            opened.task(&self.workspace, self.current_agent(&opened.terminal))
        } else {
            Err(t!("待办或对话已变，请重新打开菜单"))
        };
        cx.notify();
        match result {
            Ok(task) => Some(task.clone()),
            Err(why) => {
                self.error = Some(why.into());
                self.unsure = None;
                None
            }
        }
    }

    pub(super) fn interrupt_blocked(&self, menu: &PaneMenu) -> Option<&'static str> {
        menu.interrupt(
            &self.workspace,
            self.store.recognition(),
            self.layout.interrupting.is_some(),
        )
        .err()
    }
    /// Both commands must use the menu that installed this click handler.
    pub(super) fn process_from_menu(
        &mut self,
        menu: &PaneMenu,
        action: &str,
        cx: &mut Context<Self>,
    ) {
        if !menu.still_open(self.layout.menu.as_ref()) {
            self.error = Some(t!("终端中的对话或轮次已变，请看一下再操作").into());
            self.unsure = None;
            cx.notify();
            return;
        }
        self.layout.menu = None;
        cx.notify();
        if action == tk!("停止 Agent") {
            if let Some(run) = menu
                .shown
                .as_ref()
                .and_then(|s| s.run.as_ref())
                .filter(|run| self.workspace.agent_run(&menu.terminal).as_ref() == Some(run))
            {
                self.request_close(Closing::Agent(run.clone()), cx);
            } else {
                self.error = Some(t!("Agent 进程身份已变化，未发送停止信号").into());
                self.unsure = None;
            }
            return;
        }
        let requests = match menu.interrupt(
            &self.workspace,
            self.store.recognition(),
            self.layout.interrupting.is_some(),
        ) {
            Ok(Interrupt::Shell) => {
                if let Some(pane) = self.layout.panes.get(&menu.terminal) {
                    pane.update(cx, |p, cx| p.interrupt(cx));
                }
                return;
            }
            Ok(Interrupt::Turn(run, turn)) => interrupt_requests(run, turn),
            Err(why) => {
                self.error = Some(why.into());
                self.unsure = None;
                return;
            }
        };
        self.layout.interrupting = Some(menu.terminal.clone());
        let socket = self.store.socket().to_owned();
        let task = cx.background_spawn(async move {
            interrupt_and_wait(fibo_platform::local::Stream::connect(socket)?, requests)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.layout.interrupting = None;
                if let Err(e) = result {
                    this.error = Some(t!("没能打断：{e}", e));
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(w: &Workspace, seen: &RecognitionStatus, id: &str) -> PaneMenu {
        PaneMenu {
            terminal: id.into(),
            task: w.terminal_task(id).map(|t| t.id.clone()),
            shown: w.current_agent(id).map(|s| ShownSession::capture(w, s)),
            shell: shell(w, seen, id),
            position: gpui::point(px(0.), px(0.)),
            page: MenuPage::Main,
            path: None,
        }
    }

    fn running() -> Workspace {
        let mut w = fibo_core::sample::every_state();
        std::sync::Arc::make_mut(w.content.get_mut("running").unwrap()).turn_key = "first".into();
        w.agent_runs.insert(
            "running".into(),
            RunStamp {
                token: "original".into(),
                input: Some(0),
            },
        );
        w
    }

    #[test]
    fn menu_task_follows_its_own_pane_and_rejects_a_new_assignment() {
        let mut w = running();
        let seen = RecognitionStatus::default();
        let first = "pty-split";
        let second = "pty-split-two";
        w.tabs
            .iter_mut()
            .find(|t| t.id == "tab-split")
            .unwrap()
            .default_task = Some("task".into());
        w.tasks.push(Task {
            id: "other".into(),
            ..w.tasks[0].clone()
        });
        let assign = |w: &mut Workspace, session: &str, task: &str| {
            w.edit(Edit::AssignTask {
                id: session.into(),
                task: Some(task.into()),
            })
            .unwrap()
        };
        assign(&mut w, "split", "task");
        let a = opened(&w, &seen, first);
        let unlinked = opened(&w, &seen, second);
        assert!(unlinked.task(&w, w.current_agent(second)).is_err());
        assign(&mut w, "split-two", "other");
        let b = opened(&w, &seen, second);
        assert_eq!(a.task(&w, w.current_agent(first)).unwrap().id, "task");
        assert_eq!(b.task(&w, w.current_agent(second)).unwrap().id, "other");
        assert!(unlinked.task(&w, w.current_agent(second)).is_err());
        let picker = PaneMenu {
            page: MenuPage::Sessions,
            ..b.clone()
        };
        assert!(picker.still_open(Some(&picker)));
        assert!(!picker.still_open(Some(&b)));
        assign(&mut w, "split-two", "task");
        assert!(!b.still_open(Some(&opened(&w, &seen, second))));
        assert!(picker.task(&w, w.current_agent(second)).is_err());
    }

    #[test]
    fn menu_task_does_not_follow_a_restart_or_another_conversation_on_the_same_todo() {
        let mut w = running();
        let seen = RecognitionStatus::default();
        let id = "pty-running";
        w.edit(Edit::AssignTask {
            id: "running".into(),
            task: Some("task".into()),
        })
        .unwrap();
        let original = opened(&w, &seen, id);
        assert_eq!(original.task(&w, w.current_agent(id)).unwrap().id, "task");
        w.agent_runs.get_mut("running").unwrap().token = "restarted".into();
        assert!(original.task(&w, w.current_agent(id)).is_err());
        let restarted = opened(&w, &seen, id);
        let mut next = w.current_agent(id).unwrap().clone();
        next.id = "replacement".into();
        next.cli_session_id = "another".into();
        w.observe_agent(next).unwrap();
        assert_eq!(w.terminal_task(id).unwrap().id, "task");
        assert!(restarted.task(&w, w.current_agent(id)).is_err());
    }

    #[test]
    fn interrupt_and_confirmation_both_name_the_execution_from_the_open_menu() {
        let mut w = running();
        let seen = RecognitionStatus::default();
        let menu = opened(&w, &seen, "pty-running");
        w.revision += 1;
        let Interrupt::Turn(run, turn) = menu.interrupt(&w, &seen, false).unwrap() else {
            panic!("an Agent never gets Ctrl-C")
        };
        let [first, then] = interrupt_requests(run, turn);
        for (request, waiting) in [(first, false), (then, true)] {
            let Request::ControlAgent { id, target, action } = request else {
                panic!("a terminal id alone must not interrupt")
            };
            assert_eq!(id, "pty-running");
            assert_eq!(
                target,
                ControlTarget {
                    session: "running".into(),
                    turn: "first".into()
                }
            );
            match action {
                AgentControl::Interrupt { run } if !waiting => assert_eq!(run, "original"),
                AgentControl::AwaitInterrupt { run } if waiting => assert_eq!(run, "original"),
                _ => panic!("unexpected interrupt sequence"),
            }
        }
        assert!(menu.interrupt(&w, &seen, true).is_err());
        w.agent_runs.insert(
            "running".into(),
            RunStamp {
                token: "restarted".into(),
                input: Some(0),
            },
        );
        assert!(menu.interrupt(&w, &seen, false).is_err());
        assert!(!menu.still_open(Some(&opened(&w, &seen, "pty-running"))));
        w.agent_runs.insert(
            "running".into(),
            RunStamp {
                token: "original".into(),
                input: Some(0),
            },
        );
        std::sync::Arc::make_mut(w.content.get_mut("running").unwrap()).turn_key = "second".into();
        assert!(menu.interrupt(&w, &seen, false).is_err());
    }

    #[test]
    fn interrupt_and_confirmation_share_one_greeting_and_never_replay_the_key() {
        use fibo_platform::local::Stream;
        let w = running();
        let run = w.agent_run("pty-running").unwrap();
        let stopped = Reply::Interrupted {
            closed_background: false,
        };
        for (first, second) in [
            (Some(Reply::Ok), Some(stopped)),
            (Some(Reply::Error("turn changed".into())), None),
            (None, None), // The key may have reached the host.
            (Some(Reply::Ok), None),
            (Some(Reply::Ok), Some(Reply::Ok)), // No confirmation of the turn ending.
        ] {
            let (client, mut host) = Stream::pair().unwrap();
            host.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let requests = interrupt_requests(&run, "first");
            let call = std::thread::spawn(move || interrupt_and_wait(client, requests));
            assert!(matches!(
                receive::<Request>(&mut host),
                Ok(Request::Hello { major: MAJOR })
            ));
            send(
                &mut host,
                CONTROL,
                &Reply::Hello {
                    major: MAJOR,
                    instance: "original host".into(),
                    build: Default::default(),
                },
            )
            .unwrap();
            assert!(matches!(
                receive::<Request>(&mut host),
                Ok(Request::ControlAgent {
                    action: AgentControl::Interrupt { .. },
                    ..
                })
            ));
            if let Some(reply) = first {
                send(&mut host, CONTROL, &reply).unwrap();
                if matches!(reply, Reply::Ok) {
                    assert!(matches!(
                        receive::<Request>(&mut host),
                        Ok(Request::ControlAgent {
                            action: AgentControl::AwaitInterrupt { .. },
                            ..
                        })
                    ));
                    if let Some(reply) = &second {
                        send(&mut host, CONTROL, reply).unwrap();
                    }
                } else {
                    assert!(receive::<Request>(&mut host).is_err());
                }
            }
            let confirmed = matches!(second, Some(Reply::Interrupted { .. }));
            drop(host);
            assert_eq!(call.join().unwrap().is_ok(), confirmed);
        }
    }

    #[test]
    fn missing_turn_or_execution_never_borrows_a_later_one_or_becomes_ctrl_c() {
        let seen = RecognitionStatus::default();
        let mut w = running();
        w.agent_runs.clear();
        let no_run = opened(&w, &seen, "pty-running");
        assert!(no_run.interrupt(&w, &seen, false).is_err());
        w.agent_runs.insert(
            "running".into(),
            RunStamp {
                token: "new".into(),
                input: Some(0),
            },
        );
        assert!(no_run.interrupt(&w, &seen, false).is_err());
        let old = opened(&w, &seen, "pty-running");
        std::sync::Arc::make_mut(w.content.get_mut("running").unwrap())
            .turn_key
            .clear();
        let no_turn = opened(&w, &seen, "pty-running");
        assert!(no_turn.interrupt(&w, &seen, false).is_err());
        w.agent_sessions.clear();
        assert!(shell(&w, &seen, "pty-running"));
        assert!(old.interrupt(&w, &seen, false).is_err());
        assert!(!old.still_open(None));
    }

    #[test]
    fn ctrl_c_requires_a_shell_both_on_open_and_on_click() {
        let mut w = running();
        w.agent_sessions.clear();
        w.agent_runs.clear();
        let mut seen = RecognitionStatus::default();
        let id = "pty-running";
        let plain = opened(&w, &seen, id);
        assert!(matches!(
            plain.interrupt(&w, &seen, false),
            Ok(Interrupt::Shell)
        ));
        seen.terminal_agents.insert(id.into(), Agent::Codex);
        let unbound = opened(&w, &seen, id);
        assert!(!unbound.shell);
        assert!(plain.interrupt(&w, &seen, false).is_err());
        seen.terminal_agents.clear();
        assert!(unbound.interrupt(&w, &seen, false).is_err());
        assert!(!unbound.still_open(Some(&plain)));
    }

    /// The row says what it does in each kind of pane: a shell gets Ctrl-C and says so, an
    /// Agent gets whatever its CLI takes, which is not Ctrl-C for Codex.
    #[test]
    fn the_interrupt_row_names_what_it_does() {
        let row = |agent| {
            menu_rows(false, agent)
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
        };
        assert!(row(true).contains(&INTERRUPT_TURN));
        assert!(!row(true).iter().any(|r| r.contains("Ctrl-C")));
        assert!(row(false).contains(&INTERRUPT_SHELL));
        assert!(!row(false).contains(&INTERRUPT_TURN));
    }

    /// Only a working turn can be interrupted; on an idle Codex a key meant for it would quit.
    #[test]
    fn interrupting_is_only_for_a_turn_that_is_working() {
        assert_eq!(interrupt_off(Some(Phase::Working), false), None);
        for idle in [Phase::Idle, Phase::Waiting] {
            assert!(interrupt_off(Some(idle), false).is_some());
        }
        assert!(interrupt_off(None, false).is_some());
        assert!(
            interrupt_off(Some(Phase::Working), true).is_some(),
            "one at a time"
        );
    }
}
