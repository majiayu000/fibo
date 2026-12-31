//! Exercise the actual sidebar, Store and receipt paths in a headless workbench.
//! Only the host replies are supplied by the test.
use super::*;

#[gpui::test]
fn opening_history_sends_its_original_folder_even_when_gone(cx: &mut gpui::TestAppContext) {
    use fibo_core::protocol::{CONTROL, MAJOR, receive, send};
    use fibo_platform::local::Listener;

    let cx = cx.add_empty_window();
    let mut w = super::super::tests::fixture();
    w.tabs.clear();
    let gone = std::env::temp_dir()
        .join(id())
        .to_string_lossy()
        .into_owned();
    w.agent_sessions[0].cwd = gone.clone();
    let view = super::super::tests::bench(cx, "cwd", w);
    let socket = view.update(cx, |this, _| this.store.socket().to_owned());
    let listener = Listener::bind(&socket).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let reason = t!("这段对话的目录已经不在了");
    std::thread::spawn(move || {
        loop {
            let mut stream = listener.accept().unwrap();
            receive::<Request>(&mut stream).unwrap();
            let hello = Reply::Hello {
                major: MAJOR,
                instance: "cwd".into(),
                build: Default::default(),
            };
            send(&mut stream, CONTROL, &hello).unwrap();
            if let Request::Launch {
                cwd,
                start: Some(start),
                ..
            } = receive(&mut stream).unwrap()
            {
                tx.send((cwd, start.resume)).unwrap();
                send(&mut stream, CONTROL, &Reply::Error(reason.into())).unwrap();
                break;
            }
        }
    });
    view.update_in(cx, |this, window, cx| {
        let session = this.workspace.agent_sessions[0].clone();
        this.open_session(&session, window, cx);
    });
    cx.run_until_parked();
    let _ = std::fs::remove_file(socket);
    assert_eq!(rx.try_recv().unwrap(), (gone, Some("cli".into())));
    view.update(cx, |this, _| {
        assert_eq!(
            this.shown_error(),
            Some(t!("没能启动：{e}", e = reason).as_str())
        );
    });
}

fn with_launch(
    cx: &mut gpui::TestAppContext,
    run: impl FnOnce(&mut Workbench, TaskLaunch, &mut Window, &mut Context<Workbench>),
) {
    let (_, cx) = cx.add_window_view(|_, _| gpui::EmptyView);
    cx.update(|window, cx| {
        let mut w = super::super::tests::fixture();
        w.tabs[0].layout = None;
        w.tabs.push(Tab {
            id: "other".into(),
            ..w.tabs[0].clone()
        });
        w.tasks.push(Task {
            id: "a".into(),
            space: "space".into(),
            title: "A".into(),
            description: String::new(),
            acceptance: vec![],
            agent: Agent::Claude,
        });
        w.agent_sessions.clear();
        w.terminals.clear();
        let bench = cx.new(|cx| {
            let (status, _) = futures::channel::mpsc::unbounded();
            let socket = std::env::temp_dir().join(format!("launch-{}.sock", id()));
            let store = Store::new(socket, status);
            let nav = Nav::new(w.tabs[0].space.clone(), Some(w.tabs[0].id.clone()), false);
            Workbench::initial(
                crate::attach::Host::of(store.socket()),
                store,
                w,
                nav,
                Search::new(window, cx),
                cx,
            )
        });
        bench.update(cx, |this, cx| {
            this.store.begin_busy(None);
            run(
                this,
                TaskLaunch::capture(this, &this.workspace.tasks[0], Agent::Claude),
                window,
                cx,
            );
        });
    });
}

fn workspace_with_a(this: &Workbench) -> Workspace {
    let mut w = this.workspace.clone();
    w.revision += 1;
    w.terminals.push(Terminal {
        id: "pty-a".into(),
        ..super::super::tests::fixture().terminals[0].clone()
    });
    w.tabs.push(Tab {
        id: "tab-a".into(),
        default_task: Some("a".into()),
        layout: Some(Layout::Leaf("pty-a".into())),
        ..w.tabs[0].clone()
    });
    w.agent_starts
        .insert("pty-a".into(), AgentStart::new(Agent::Claude, None));
    w
}

fn landed_a(
    this: &mut Workbench,
    origin: &TaskLaunch,
    cx: &mut Context<Workbench>,
) -> Option<Entity<Pane>> {
    this.end_busy();
    this.apply_host_workspace(None, workspace_with_a(this), cx);
    this.reveal_launch("tab-a".into(), "pty-a", false, Some(origin), None, cx)
}

fn confirm_queued_save(this: &mut Workbench, cx: &mut Context<Workbench>) -> String {
    let Some((Request::Edit { request, edit }, None)) = this.store.next_queued() else {
        panic!("queued save missing");
    };
    let Edit::AddTask(task) = &edit else {
        panic!("expected a new task")
    };
    let id = task.id.clone();
    this.workspace.edit(edit).unwrap();
    // Hold the launch to inspect it without opening a real terminal.
    this.store.begin_busy(None);
    this.settle_save(
        &requests::Receipt {
            id: request,
            error: None,
            notice: None,
            unknown: false,
            sent_at: None,
            applied: None,
        },
        true,
        cx,
    );
    this.end_busy();
    id
}

#[gpui::test]
fn a_late_launch_does_not_cancel_a_second_save_and_start(cx: &mut gpui::TestAppContext) {
    with_launch(cx, |this, origin, window, cx| {
        this.show_quick_task(window, cx);
        this.tasks
            .quick_task
            .as_ref()
            .unwrap()
            .0
            .update(cx, |f, _| f.set_text("B"));
        this.save_quick_task(true, cx);
        assert!(landed_a(this, &origin, cx).is_none());
        assert!(this.overview.toast.is_some());
        assert!(this.workspace.terminal_tab("pty-a").is_some());
        let id = confirm_queued_save(this, cx);
        assert_eq!(this.store.next_launch().and_then(|l| l.task), Some(id));
        assert!(this.store.next_launch().is_none());
    });
}

#[gpui::test]
fn a_late_launch_keeps_the_tab_chosen_since_dispatch(cx: &mut gpui::TestAppContext) {
    with_launch(cx, |this, origin, _, cx| {
        this.nav.tab = Some("other".into());
        this.go(Navigate::ChooseTab, cx);
        assert!(landed_a(this, &origin, cx).is_none());
        assert!(this.overview.toast.is_some());
        assert!(this.workspace.terminal_tab("pty-a").is_some());
        assert_eq!(this.nav.tab.as_deref(), Some("other"));
    });
}

#[gpui::test]
fn an_exited_resume_gives_the_running_shell_back_to_the_sidebar(cx: &mut gpui::TestAppContext) {
    for replaced in [false, true] {
        with_launch(cx, |this, _, _, cx| {
            let mut w = super::super::tests::fixture();
            w.revision += 1;
            this.resuming.resumed.insert("history".into(), "t2".into());
            this.apply_host_workspace(None, w.clone(), cx);
            // The launch has not bound yet, or failed before it could bind.
            assert!(this.session_open(&w.agent_sessions[0]));

            w.agent_sessions[0].terminal = Some("t2".into());
            w.agent_sessions[0].current = true;
            w.revision += 1;
            this.apply_host_workspace(None, w.clone(), cx);
            assert!(this.session_open(&w.agent_sessions[0]));
            // If the launch receipt itself already shows the binding, recording the
            // attempt after applying that snapshot must not revive the note either.
            this.resuming.resumed.insert("history".into(), "t2".into());
            this.refresh_resumes();
            assert!(this.resuming.resumed.is_empty());
            w.agent_sessions[0].current = false;
            if replaced {
                let mut other = w.agent_sessions[0].clone();
                other.id = "another".into();
                other.cli_session_id = "other-cli".into();
                other.current = true;
                w.agent_sessions.push(other);
                w.revision += 1;
                this.apply_host_workspace(None, w.clone(), cx);
                assert!(!this.session_open(&w.agent_sessions[0]));
                w.agent_sessions[1].current = false;
            }
            w.revision += 1;
            this.apply_host_workspace(None, w.clone(), cx);
            assert!(
                this.session_closed(&w.agent_sessions[0]),
                "replaced: {replaced}"
            );
            assert!(
                this.unlinked_in(true, |_| true)
                    .iter()
                    .any(|r| r.terminal == "t2")
            );
        });
    }
}

#[gpui::test]
fn a_codex_resume_can_fail_after_its_argv_bound_the_conversation(cx: &mut gpui::TestAppContext) {
    for notice_first in [true, false] {
        with_launch(cx, |this, _, _, cx| {
            let mut w = super::super::tests::fixture();
            w.agent_sessions[0].terminal = Some("t2".into());
            w.agent_sessions[0].current = true;
            w.revision += 1;
            this.resuming.resumed.insert("history".into(), "t2".into());
            this.apply_host_workspace(None, w.clone(), cx);
            let mut status = this.store.recognition().clone();
            status.workspace_revision = w.revision;
            status.terminal_launches.insert(
                "t2".into(),
                EndedStart {
                    start: AgentStart::resuming(Agent::Codex, "cli"),
                    exit: Some(1),
                    server_shutting_down: true,
                    at: now(),
                },
            );
            if notice_first {
                this.receive_recognition(status.clone(), cx);
            }
            w.agent_sessions[0].current = false;
            w.revision += 1;
            this.apply_host_workspace(None, w.clone(), cx);
            if !notice_first {
                this.receive_recognition(status.clone(), cx);
            }
            assert!(this.session_open(&w.agent_sessions[0]));
            status.terminal_launches.clear();
            this.receive_recognition(status, cx);
            assert!(this.session_closed(&w.agent_sessions[0]));
        });
    }
}

#[gpui::test]
fn a_shell_moves_back_and_forth_then_yields_its_row_to_the_conversation(
    cx: &mut gpui::TestAppContext,
) {
    use fibo_core::sidebar::Bucket;
    with_launch(cx, |this, _, window, cx| {
        let mut w = super::super::tests::fixture();
        w.tabs[0].title.clear();
        w.revision += 1;
        this.end_busy();
        this.apply_host_workspace(None, w, cx);
        this.reveal_launch("tab".into(), "t0", false, None, None, cx);
        let rows = this.unlinked_in(true, |_| true);
        assert_eq!(rows.len(), 3); // the fourth pane exited
        let shell = rows.iter().find(|r| r.terminal == "t0").unwrap();
        assert_eq!(shell.note, "tmp · sh");
        assert!(shell.focused(this.in_front(cx).as_deref(), None));
        assert_eq!(shell.section(true), Some(Bucket::Fresh));
        assert!(this.unlinked_in(false, |_| true).is_empty());
        assert!(this.unlinked_in(true, |tab| tab.space == "away").is_empty());
        assert!(this.focus_terminal("t2", window, cx));
        assert_eq!(
            shell.section(shell.focused(this.in_front(cx).as_deref(), None)),
            None
        );
        assert!(this.focus_terminal("t0", window, cx));
        assert!(shell.focused(this.in_front(cx).as_deref(), None));

        let mut status = this.store.recognition().clone();
        status.terminal_agents.insert("t0".into(), Agent::Codex);
        status.terminal_agents.insert("t2".into(), Agent::Codex);
        this.store.set_recognition(status, this.workspace.revision);
        let rows = this.unlinked_in(true, |_| true);
        let get = |id: &str| rows.iter().find(|r| r.terminal == id).unwrap();
        assert_eq!(get("t0").section(false), Some(Bucket::Fresh));
        assert_eq!(get("t0").note, "Codex · 等待输入");
        assert_eq!(get("t2").note, "Codex 2 · 等待输入");

        let mut w = this.workspace.clone();
        let s = &mut w.agent_sessions[0];
        s.terminal = Some("t0".into());
        s.current = true;
        s.outcome = Outcome::Open;
        w.revision += 1;
        this.apply_host_workspace(None, w, cx);
        assert_eq!(this.in_front(cx).as_deref(), Some("history"));
        assert!(
            !this
                .unlinked_in(true, |_| true)
                .iter()
                .any(|r| r.terminal == "t0")
        );
        assert_eq!(this.waiting_title(Agent::Codex, "t0"), get("t0").note);
        assert_eq!(this.waiting_title(Agent::Codex, "t2"), get("t2").note);
        let mut w = this.workspace.clone();
        w.content.insert(
            "history".into(),
            std::sync::Arc::new(super::super::sessions::running_turn("src/lib.rs")),
        );
        w.revision += 1;
        this.apply_host_workspace(None, w, cx);
        let s = this.current_agent("t0").unwrap();
        assert_eq!(
            this.row_bucket(&(s, status_of(&this.workspace, s), false)),
            Bucket::Running
        );
        assert!(
            !this
                .unlinked_in(true, |_| true)
                .iter()
                .any(|r| r.terminal == "t0")
        );
    });
}

#[gpui::test]
fn a_terminal_prompt_or_report_stays_visible_even_after_switching_away(
    cx: &mut gpui::TestAppContext,
) {
    use fibo_core::sidebar::Bucket;
    with_launch(cx, |this, _, _, cx| {
        let mut w = super::super::tests::fixture();
        w.revision += 1;
        this.end_busy();
        this.apply_host_workspace(None, w, cx);
        let mut status = this.store.recognition().clone();
        status.terminal_agents.insert("t0".into(), Agent::Codex);
        status.terminal_trust.insert(
            "t0".into(),
            TrustPrompt {
                instance: String::new(),
                agent: Agent::Codex,
                question: "Trust?".into(),
                folder: "/tmp".into(),
            },
        );
        status.terminal_reports.insert(
            "t2".into(),
            ProgramReport {
                state: "working".into(),
                child_pending: false,
                kind: None,
                progress: None,
                app: "build".into(),
                title: String::new(),
                msg: String::new(),
                since: 0,
            },
        );
        status.terminal_agents.insert("t3".into(), Agent::Claude);
        status.terminal_notes.insert(
            "t3".into(),
            TerminalNote {
                note: "No transcript".into(),
                why: "Recording disabled".into(),
            },
        );
        this.store.set_recognition(status, this.workspace.revision);
        let before_resume = this.unlinked_in(true, |_| true);
        assert_eq!(
            before_resume
                .iter()
                .find(|r| r.terminal == "t3")
                .unwrap()
                .note,
            "No transcript"
        );
        this.resuming.resumed.insert("history".into(), "t3".into());
        let rows = this.unlinked_in(true, |_| true);
        assert_eq!(rows.len(), 2);
        let question = rows.iter().find(|r| r.terminal == "t0").unwrap();
        assert_eq!(question.section(false), Some(Bucket::Attention));
        assert!(question.why.contains("Trust?"));
        assert_eq!(
            rows.iter()
                .find(|r| r.terminal == "t2")
                .unwrap()
                .section(false),
            Some(Bucket::Running)
        );
        let mut w = this.workspace.clone();
        w.quiet_spaces.insert("space".into());
        w.revision += 1;
        this.apply_host_workspace(None, w, cx);
        assert!(this.unlinked_in(true, |_| true).is_empty());
    });
}

#[gpui::test]
fn a_task_launch_still_enters_the_original_new_pane(cx: &mut gpui::TestAppContext) {
    with_launch(cx, |this, origin, _, cx| {
        let pane = landed_a(this, &origin, cx).expect("handoff target");
        assert_eq!(this.nav.tab.as_deref(), Some("tab-a"));
        assert_eq!(pane.read(cx).terminal_id(), "pty-a");
    });
}

#[gpui::test]
fn a_tab_default_without_the_original_agent_is_not_a_paste_target(cx: &mut gpui::TestAppContext) {
    with_launch(cx, |this, origin, _, cx| {
        let mut w = workspace_with_a(this);
        w.agent_starts.clear();
        this.end_busy();
        this.apply_host_workspace(None, w, cx);
        assert!(
            this.reveal_launch("tab-a".into(), "pty-a", false, Some(&origin), None, cx)
                .is_none()
        );
        assert!(this.overview.toast.is_some());
    });
}

#[gpui::test]
fn an_open_pane_can_finish_only_its_own_launch(cx: &mut gpui::TestAppContext) {
    with_launch(cx, |this, origin, _, cx| {
        let mut w = workspace_with_a(this);
        let mut s = super::super::tests::fixture().agent_sessions[0].clone();
        s.id = "first".into();
        s.current = true;
        s.task = Some("a".into());
        s.terminal = Some("pty-a".into());
        s.runtime = Agent::Claude;
        w.agent_sessions.push(s);
        w.agent_starts.clear();
        w.agent_runs.insert(
            "first".into(),
            RunStamp {
                token: "original".into(),
                input: Some(0),
            },
        );
        let run = w.agent_run("pty-a").unwrap();
        this.end_busy();
        this.nav.tab = Some("tab-a".into());
        this.apply_host_workspace(None, w, cx);
        let visible = this.layout.panes["pty-a"].clone();
        let receive = |this: &mut Workbench, cx: &mut Context<Workbench>| {
            this.reveal_launch(
                "tab-a".into(),
                "pty-a",
                false,
                Some(&origin),
                Some(run.clone()),
                cx,
            )
        };
        assert_eq!(receive(this, cx), Some(visible));
        this.workspace.terminals[0].state = ProcessState::Exited;
        assert!(receive(this, cx).is_none());
        this.workspace.terminals[0].state = ProcessState::Running;
        this.workspace.agent_runs.get_mut("first").unwrap().token = "restarted".into();
        assert!(receive(this, cx).is_none());
        assert!(this.overview.toast.is_some());
    });
}

#[gpui::test]
fn a_hidden_workbench_keeps_a_notice_without_creating_an_input_target(
    cx: &mut gpui::TestAppContext,
) {
    with_launch(cx, |this, origin, _, cx| {
        this.hosts.embedded = true;
        assert!(landed_a(this, &origin, cx).is_none());
        assert!(this.layout.panes.is_empty());
        assert!(
            this.error
                .as_deref()
                .is_some_and(|message| message.contains("A"))
        );
        assert!(this.unsure.is_none());
    });
}

fn queue_left_capture(
    this: &mut Workbench,
    start: bool,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) {
    let mut layout = Layout::Leaf("t0".into());
    layout.split("t0", "t2".into(), Axis::Right);
    this.workspace.tabs[0].layout = Some(layout);
    this.workspace.terminals = super::super::tests::fixture()
        .terminals
        .into_iter()
        .filter(|t| t.id == "t0" || t.id == "t2")
        .collect();
    this.nav.tab = Some("tab".into());
    this.nav.focused = Some("t0".into());
    this.show_quick_task(window, cx);
    this.tasks
        .quick_task
        .as_ref()
        .unwrap()
        .0
        .update(cx, |f, _| f.set_text("From left"));
    this.save_quick_task(start, cx);
}

#[gpui::test]
fn a_saved_task_cannot_steal_the_other_panes_focus_or_pending_launch(
    cx: &mut gpui::TestAppContext,
) {
    with_launch(cx, |this, _, window, cx| {
        queue_left_capture(this, true, window, cx);
        let page = this.nav.page();
        this.nav.focused = Some("t2".into());
        assert_eq!(this.nav.page(), page);
        assert!(!this.store.admit_launch(&Launch {
            task: Some("a".into()),
            ..Launch::default()
        }));
        this.error = Some("new error".into());
        this.end_busy();
        let saved = confirm_queued_save(this, cx);
        assert!(this.workspace.tasks.iter().any(|t| t.id == saved));
        assert_eq!(this.nav.focused.as_deref(), Some("t2"));
        assert_eq!(
            this.store.next_launch().and_then(|l| l.task).as_deref(),
            Some("a")
        );
        assert!(this.store.next_launch().is_none());
        assert_eq!(this.error.as_deref(), Some("new error"));
        assert!(
            this.overview
                .toast
                .as_ref()
                .is_some_and(|t| t.text.contains("From left"))
        );
    });
}

#[gpui::test]
fn expanding_a_pending_draft_keeps_its_original_start(cx: &mut gpui::TestAppContext) {
    with_launch(cx, |this, _, window, cx| {
        queue_left_capture(this, true, window, cx);
        this.tasks.found = Some(HashSet::new());
        this.expand_quick_task(window, cx);
        this.end_busy();
        let saved = confirm_queued_save(this, cx);
        assert!(this.tasks.form.is_none());
        assert_eq!(this.store.next_launch().and_then(|l| l.task), Some(saved));
        assert!(this.store.next_launch().is_none());
        assert!(this.overview.toast.is_none());
    });
}

#[gpui::test]
fn moving_between_panes_does_not_change_an_ordinary_save(cx: &mut gpui::TestAppContext) {
    with_launch(cx, |this, _, window, cx| {
        queue_left_capture(this, false, window, cx);
        this.nav.focused = Some("t2".into());
        this.end_busy();
        let saved = confirm_queued_save(this, cx);
        assert!(this.workspace.tasks.iter().any(|t| t.id == saved));
        assert!(this.tasks.quick_task.is_none());
        assert!(this.store.next_launch().is_none());
        assert!(this.overview.toast.is_none());
        assert_eq!(this.nav.focused.as_deref(), Some("t2"));
    });
}

/// While another action runs, the launch asked for last replaces the one that waits, with
/// everything picked for it: a CLI, a command or a pane to split does not outlive its start.
#[gpui::test]
fn a_plain_terminal_asked_for_last_replaces_what_was_picked_before_it(
    cx: &mut gpui::TestAppContext,
) {
    with_launch(cx, |this, _, _, cx| {
        this.tasks.chosen_agent = Some(Agent::Codex);
        this.launch(false, None, cx);
        assert!(this.tasks.chosen_agent.is_none());
        assert!(this.store.agent_waits());
        this.layout.pending_command = Some(("make".into(), "/tmp".into()));
        this.layout.split_target = Some(("t0".into(), Axis::Down));
        this.launch(true, None, cx);
        assert!(!this.store.agent_waits());
        this.launch(false, None, cx);
        this.end_busy();
        assert_eq!(this.store.next_launch(), Some(Launch::default()));
        assert!(this.tasks.chosen_agent.is_none());
        assert!(this.layout.pending_command.is_none());
        assert!(this.layout.split_target.is_none());

        // And the other way round: the CLI picked last is the one that starts.
        this.store.begin_busy(None);
        this.launch(false, None, cx);
        this.tasks.chosen_agent = Some(Agent::Claude);
        this.launch(false, None, cx);
        this.end_busy();
        let held = this.store.next_launch().expect("the launch that waited");
        assert_eq!(held.agent, Some(Agent::Claude));
        assert_eq!((held.run, held.beside), (None, None));
    });
}

/// A task whose terminal is already open is only shown; the CLI picked for it must not
/// start in the next plain terminal.
#[gpui::test]
fn showing_a_tasks_open_terminal_drops_the_cli_picked_for_it(cx: &mut gpui::TestAppContext) {
    with_launch(cx, |this, _, _, cx| {
        this.end_busy();
        this.apply_host_workspace(None, workspace_with_a(this), cx);
        this.tasks.chosen_agent = Some(Agent::Codex);
        this.launch(false, Some("a".into()), cx);
        assert!(!this.store.busy(), "nothing was started");
        assert_eq!(this.nav.focused.as_deref(), Some("pty-a"));
        assert!(this.tasks.chosen_agent.is_none());
    });
}

#[gpui::test]
fn a_remote_open_waits_for_its_receipt_and_follows_only_the_original_page(
    cx: &mut gpui::TestAppContext,
) {
    with_launch(cx, |this, _, _, cx| {
        this.nav.tab = Some("tab-a".into());
        this.nav.focused = Some("pty-a".into());
        this.layout.opening = Some(Opening {
            origin: Origin::here(this),
            terminal: "pty-a".into(),
            beside: None,
            pane: cx.new(|cx| Pane::opening(this.store.socket(), "pty-a", Some("host"), cx)),
        });
        // A pushed workspace can beat the receipt on another socket.
        this.apply_host_workspace(None, workspace_with_a(this), cx);
        assert!(this.opening_here().is_some());
        assert!(!this.layout.panes.contains_key("pty-a"));
        this.close_key(cx);
        assert!(this.layout.opening.is_none());
        assert!(this.layout.confirm_close.is_none());
        assert!(this.store.next_queued().is_none());
        this.layout.opening = Some(Opening {
            origin: Origin::here(this),
            terminal: "pty-b".into(),
            beside: Some(("pty-a".into(), Axis::Right)),
            pane: cx.new(|cx| Pane::opening(this.store.socket(), "pty-b", Some("host"), cx)),
        });
        this.nav.tab = Some("other".into());
        this.go(Navigate::ChooseTab, cx);
        assert!(this.opening_here().is_none());
        assert!(!this.layout.panes.contains_key("pty-a"));
        this.nav.tab = Some("tab-a".into());
        this.nav.focused = Some("pty-a".into());
        this.go(Navigate::ChooseTab, cx);
        assert!(this.layout.opening.is_none(), "old opening must not return");
    });
}

#[gpui::test]
fn a_late_agent_answer_cannot_outlive_a_reload_or_the_chosen_host(cx: &mut gpui::TestAppContext) {
    with_launch(cx, |this, _, _, _| {
        this.store.observe_instance("first");
        let path = std::env::temp_dir().join("agent-late/workbench.sock");
        this.host = crate::attach::as_far(&path, || crate::attach::Host::of(&path));
        let revision = this.host.agent_revision();
        let resolve = |w: &Workbench| {
            w.agent_answer(
                Some("first"),
                revision,
                Ok(("target --first".into(), vec![])),
            )
        };
        assert_eq!(resolve(this).unwrap().0, "target --first");
        this.host.forget_agents();
        assert_eq!(
            resolve(this).unwrap_err().to_string(),
            t!("Agent 声明已更新，请重新选择")
        );
        this.store.observe_instance("second");
        assert_eq!(
            resolve(this).unwrap_err().to_string(),
            t!("后台连接已更换，请重新打开后再试")
        );
    });
}

#[gpui::test]
fn a_route_change_refreshes_the_open_picker_even_on_the_same_instance(
    cx: &mut gpui::TestAppContext,
) {
    with_launch(cx, |this, _, window, cx| {
        let path = std::env::temp_dir().join("agent-route/workbench.sock");
        let route = || crate::attach::as_far(&path, || crate::attach::Host::of(&path));
        this.host = route();
        this.store.observe_instance("same");
        this.host.forget_agents();
        let old = this.host.agent_revision();
        this.tasks.found = Some(HashSet::from(["first-cli".into()]));
        this.open_settings(window, cx);
        this.follow_forward(this.host.clone(), cx);
        assert_eq!(old, this.host.agent_revision());
        assert!(this.tasks.found.is_some());
        this.follow_forward(route(), cx);
        assert!(this.tasks.found.is_none());
        assert!(this.tasks.probing);
        let panel = this.settings.as_ref().unwrap().read(cx);
        assert!(panel.agent_host.same_forward(&this.host));
        assert!(
            this.agent_answer(Some("same"), old, Ok(("first-cli".into(), vec![])))
                .is_err()
        );
    });
}

#[gpui::test]
fn remote_only_agent_is_offered_and_a_queued_shell_keeps_no_agent(cx: &mut gpui::TestAppContext) {
    with_launch(cx, |this, _, _, cx| {
        let path = std::env::temp_dir().join("agent-picker/workbench.sock");
        this.host = crate::attach::as_far(&path, || crate::attach::Host::of(&path));
        this.store.observe_instance("there");
        let remote = Agent::from_key("there-only");
        this.host.set_agents(vec![fibo_core::agent::AgentChoice {
            agent: remote,
            name: "There only".into(),
            executable: "there-cli".into(),
            input_hint: vec![],
        }]);
        this.workspace.settings.default_agent = remote;
        this.tasks.last_agent = Some(Agent::Claude);
        this.tasks.found = Some(HashSet::from(["there-cli".into()]));
        assert_eq!(this.first_agent(), remote);
        assert!(!this.agent_missing(remote));

        this.tasks.chosen_agent = Some(remote);
        this.launch(false, None, cx);
        this.end_busy();
        let queued = this.store.next_launch().unwrap();
        assert_eq!(queued.agent, Some(remote));
        assert_eq!(queued.agent_instance.as_deref(), Some("there"));

        this.store.begin_busy(None);
        this.launch(false, None, cx);
        this.end_busy();
        assert_eq!(this.store.next_launch(), Some(Launch::default()));
    });
}
