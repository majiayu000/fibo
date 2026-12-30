//! The conversation beside the steps: every state it can be in, and every way in and out.
use super::*;
use fibo_core::content::{Content, Quote};
use fibo_core::layout::Layout;
use fibo_core::model::MANAGER_SPACE;

const FOLDER: &str = "/r/manager";
/// Too narrow for the steps and the conversation side by side.
const NARROW: gpui::Size<gpui::Pixels> = gpui::size(px(NARROW_W), px(NARROW_H));
const NARROW_W: f32 = 1000.;
const NARROW_H: f32 = 700.;

/// 总管's space with one terminal in `state`, and what was said in it when `said`.
pub(super) fn managed(state: ProcessState, exit: Option<i32>, said: bool) -> Workspace {
    let mut w = stepped(1);
    w.spaces.push(Space {
        id: MANAGER_SPACE.into(),
        name: "总管".into(),
        cwd: FOLDER.into(),
    });
    let mut terminal = w.terminals[0].clone();
    terminal.id = "m".into();
    terminal.space = MANAGER_SPACE.into();
    terminal.cwd = FOLDER.into();
    (terminal.state, terminal.exit_code) = (state, exit);
    w.terminals.push(terminal);
    w.tabs.push(Tab {
        id: "tab-m".into(),
        space: MANAGER_SPACE.into(),
        default_task: None,
        title: String::new(),
        layout: Some(Layout::Leaf("m".into())),
    });
    if said {
        let mut s = AgentSession::clone(&w.agent_sessions[0]);
        (s.id, s.cli_session_id) = ("ms".into(), "ms".into());
        (s.cwd, s.task) = (FOLDER.into(), None);
        s.terminal = Some("m".into());
        s.current = state == ProcessState::Running;
        w.agent_sessions.push(s.into());
        let content = Content {
            interactive: true,
            asks: vec![Quote {
                text: "派个活".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        w.content.insert("ms".into(), content.into());
    }
    w
}
fn starting(view: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |w, _| w.overview.manager.talk.starting.is_some())
}
pub(super) fn typing(view: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    view.update_in(cx, |w, window, cx| {
        (w.layout.panes.get("m")).is_some_and(|p| p.focus_handle(cx).is_focused(window))
    })
}

#[gpui::test]
fn its_terminal_takes_the_keyboard_and_goes_with_its_page(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, managed(ProcessState::Running, None, true));
    view.update(cx, |w, cx| {
        w.nav.pending_focus = true;
        cx.notify();
    });
    cx.run_until_parked();
    assert!(typing(&view, cx));
    // What is typed there is no key of the page: `n` would open a new todo.
    cx.simulate_keystrokes("n");
    assert!(view.read_with(cx, |w, _| w.tasks.board_quick.is_none() && w.manager_open()));

    // The key again leads back out, and in from the steps to the conversation.
    let toggle = |cx: &mut VisualTestContext| {
        view.update_in(cx, |w, window, cx| w.toggle_manager(window, cx));
        cx.run_until_parked();
    };
    view.update_in(cx, |w, window, cx| window.focus(&w.overview.focus, cx));
    toggle(cx);
    assert!(typing(&view, cx));
    toggle(cx);
    assert!(view.read_with(cx, |w, _| !w.nav.overview() && !w.manager_open()));
    assert!(view.read_with(cx, |w, _| !w.layout.panes.contains_key("m")));
}

#[gpui::test]
fn put_away_it_lets_go_of_the_terminal_and_comes_back(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, managed(ProcessState::Running, None, true));
    let step = cx.debug_bounds("manager-step-a-部署").unwrap();
    let talk = cx.debug_bounds("manager-talk").unwrap();
    assert!(step.right() <= talk.left(), "side by side");
    click(cx, "manager-hide");
    assert!(cx.debug_bounds("manager-talk").is_none());
    // Its notifications come while nobody looks at it.
    assert!(view.read_with(cx, |w, _| !w.layout.panes.contains_key("m")));
    click(cx, "manager-talk-again");
    assert!(typing(&view, cx));

    // No room for both: one at a time, and nothing is cut off.
    cx.simulate_resize(NARROW);
    cx.run_until_parked();
    assert!(cx.debug_bounds("manager-step-a-部署").is_none());
    let talk = cx.debug_bounds("manager-talk").unwrap();
    assert!(talk.right() <= NARROW.width);
    click(cx, "manager-hide");
    assert!(cx.debug_bounds("manager-step-a-部署").is_some());
}

#[gpui::test]
fn a_new_conversation_is_asked_for_twice(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, managed(ProcessState::Running, None, true));
    click(cx, "manager-again");
    assert!(!starting(&view, cx));
    click(cx, "manager-again");
    assert!(cx.debug_bounds("manager-with-claude").is_none(), "folded");
    click(cx, "manager-again");
    view.update(cx, |w, cx| {
        w.start_manager(Some(Agent::Claude), Some("m".into()), cx)
    });
    assert!(starting(&view, cx));
    // No host answers here: it says so, and the one that runs is still there.
    cx.run_until_parked();
    view.read_with(cx, |w, _| {
        let talk = &w.overview.manager.talk;
        assert!(talk.note.is_some() && talk.starting.is_none() && talk.again.is_none());
        assert_eq!(w.talk_terminal(), Some("m"));
    });
}

#[gpui::test]
fn a_second_window_resumes_the_manager_started_by_the_first(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, stepped(1));
    view.update(cx, |w, cx| {
        let running = managed(ProcessState::Running, None, true);
        w.overview.manager.talk.starting = Some("second".into());
        w.settle_manager_start(
            "second",
            Some("here"),
            Ok(Reply::Workspace(running.clone())),
            cx,
        );
        assert!(w.overview.manager.talk.starting.is_none());
        assert_eq!(w.talk_terminal(), Some("m"));

        w.apply_workspace(managed(ProcessState::Exited, Some(0), true), cx);
        assert!(w.overview.manager.talk.starting.is_none());
        w.start_manager(Some(Agent::Claude), None, cx);
        let next = w.overview.manager.talk.starting.clone().unwrap();
        w.settle_manager_start("second", Some("here"), Ok(Reply::Workspace(running)), cx);
        w.settle_manager_start(
            "second",
            Some("here"),
            Err(std::io::Error::other("late")),
            cx,
        );
        let talk = &w.overview.manager.talk;
        assert_eq!(talk.starting.as_ref(), Some(&next));
        assert!(talk.note.is_none());
        assert_eq!(w.talk_terminal(), None);
    });
}

#[gpui::test]
fn never_started_it_says_what_it_is_for(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, stepped(1));
    assert!(!starting(&view, cx), "who it is to be is the user's to say");
    assert!(cx.debug_bounds("manager-start").is_some());
    assert!(cx.debug_bounds("manager-resume").is_none());

    // The Agent of choice is not on this computer: one that is takes its place.
    let found = |names: &[&str], cx: &mut VisualTestContext| {
        view.update(cx, |w, cx| {
            w.tasks.found = Some(names.iter().map(|n| n.to_string()).collect());
            cx.notify();
        });
        cx.run_until_parked();
        ["manager-start", "manager-with-claude", "manager-with-codex"]
            .map(|at| cx.debug_bounds(at).is_some())
    };
    assert_eq!(found(&["claude"], cx), [true, false, false]);
    assert_eq!(found(&["codex"], cx), [true, false, false]);
    // None at all: nothing to start, and what could be installed.
    assert_eq!(found(&[], cx), [false, true, true]);
}

#[gpui::test]
fn it_goes_on_by_itself_when_opened_or_lost_but_not_after_it_was_ended(cx: &mut TestAppContext) {
    // Ended with the page in front, by `/exit`: starting it again at once would undo that.
    let (view, cx) = window(cx, managed(ProcessState::Exited, Some(0), true));
    view.update(cx, |w, cx| w.sync_panes(cx));
    view.read_with(cx, |w, _| assert!(w.overview.manager.talk.note.is_none()));
    assert!(cx.debug_bounds("manager-resume").is_some());
    // The next time it is opened, it goes on. (No host answers here.)
    let tried = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |w, _| w.overview.manager.talk.note.is_some())
    };
    view.update(cx, |w, cx| w.show_manager(cx));
    assert!(tried(cx));
    // One refusal is said once, not asked for over and over.
    view.update(cx, |w, cx| {
        w.sync_panes(cx);
        assert!(w.overview.manager.talk.starting.is_none());
        w.overview.manager.talk.note = None;
        w.workspace = managed(ProcessState::Interrupted, None, true);
        w.sync_panes(cx);
        assert!(
            w.overview.manager.talk.starting.is_some(),
            "the host lost it"
        );
    });
}

#[gpui::test]
fn whatever_leads_to_it_leads_to_its_page(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, managed(ProcessState::Running, None, true));
    view.update_in(cx, |w, window, cx| {
        w.go(Navigate::Leave, cx);
        let space = w.nav.space.clone();
        assert!(w.focus_terminal("m", window, cx));
        assert!(w.manager_open());
        w.go(Navigate::Leave, cx);
        let session = (w.workspace.agent_sessions.iter()).find(|s| s.id == "ms");
        let session = AgentSession::clone(session.unwrap());
        w.open_session(&session, window, cx);
        assert!(w.manager_open());
        assert_eq!(w.nav.space, space, "no list shows its space");
        assert_eq!(w.session_hidden(&session), Some("总管"));
        // 鸟瞰 from here is the board, not a way out.
        w.shortcut(crate::keymap::Action::Overview, window, cx);
        assert!(w.nav.overview() && !w.manager_open());
    });
}

#[gpui::test]
fn a_host_from_before_it_says_so(cx: &mut TestAppContext) {
    let mut w = stepped(1);
    w.task_steps = None;
    let (view, cx) = window(cx, w);
    assert!(cx.debug_bounds("manager-talk").is_none());
    view.read_with(cx, |w, _| {
        assert!(w.manager_shown() && w.talk_terminal().is_none())
    });
}

#[gpui::test]
fn deleting_the_selected_space_never_selects_the_manager(cx: &mut TestAppContext) {
    let mut workspace = managed(ProcessState::Running, None, true);
    workspace.spaces.push(Space {
        id: "other".into(),
        name: "Other".into(),
        cwd: "/r/other".into(),
    });
    let (view, cx) = window(cx, workspace);
    view.update(cx, |w, _| {
        w.select_space("space");
        assert!(w.can_remove_space("space"));
        let before = w.workspace.spaces.clone();
        w.workspace.spaces.retain(|s| s.id != "space");
        w.follow_removed_spaces(&before);
        assert_eq!(w.nav.space, "other");
        assert!(w.nav.tab.is_none());
        assert!(!w.can_remove_space("other"));
    });
}

#[gpui::test]
fn a_new_manager_dismisses_the_previous_terminals_confirmation(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, managed(ProcessState::Running, None, false));
    click(cx, "manager-again");
    assert!(cx.debug_bounds("manager-with-claude").is_some());
    view.update(cx, |w, cx| {
        let mut next = managed(ProcessState::Running, None, false);
        next.terminals.last_mut().unwrap().id = "replacement".into();
        next.tabs.last_mut().unwrap().layout = Some(Layout::Leaf("replacement".into()));
        w.apply_workspace(next, cx);
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |w, _| w.talk_terminal().map(str::to_owned))
            .as_deref(),
        Some("replacement")
    );
    assert!(cx.debug_bounds("manager-with-claude").is_none());
    click(cx, "manager-again");
    assert!(cx.debug_bounds("manager-with-claude").is_some());
}

fn linked_window(
    cx: &mut TestAppContext,
    workspace: Workspace,
) -> (Entity<Workbench>, Entity<Workbench>, &mut VisualTestContext) {
    let (view, cx) = window(cx, stepped(1));
    let duty = view.update_in(cx, |w, window, cx| {
        w.leave_overview(cx);
        let duty = cx.new(|cx| {
            let (tx, _) = futures::channel::mpsc::unbounded();
            let socket = std::env::temp_dir().join(format!("duty-{}.sock", id()));
            let store = Store::new(socket, tx);
            let host = crate::attach::Host::of(store.socket());
            let search = Search::new(window, cx);
            let mut duty = Workbench::initial(host, store, workspace, Nav::default(), search, cx);
            duty.hosts.embedded = true;
            duty
        });
        w.subscribe_host(&duty, window, cx);
        w.hosts.views.push(("local:manager".into(), duty.clone()));
        duty
    });
    cx.run_until_parked();
    (view, duty, cx)
}

#[gpui::test]
fn linked_manager_reuses_the_running_conversation_in_the_same_window(cx: &mut TestAppContext) {
    let (view, duty, cx) = linked_window(cx, managed(ProcessState::Running, None, true));
    for _ in 0..2 {
        click(cx, "manager");
        assert_eq!(
            view.read_with(cx, |w, _| w.hosted_view()),
            Some(duty.clone())
        );
        assert!(duty.read_with(cx, |w, _| w.manager_open()
            && w.talk_terminal() == Some("m")));
        assert!(cx.debug_bounds("manager-talk").is_some());
        assert!(cx.debug_bounds("manager-step-a-部署").is_some());
        assert!(cx.debug_bounds("manager-again").is_none());
        assert!(!starting(&duty, cx));
        click(cx, "manager");
        assert!(view.read_with(cx, |w, _| w.hosted_view().is_none() && !w.manager_open()));
    }
}

#[cfg(unix)]
#[gpui::test]
fn unavailable_link_does_not_offer_to_start_another_manager(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, stepped(1));
    let dir = std::env::temp_dir().join(format!("fibo-offline-{}", id()));
    std::fs::create_dir(&dir).unwrap();
    let link = dir.join("manager-host");
    std::os::unix::fs::symlink("manager-on-offline", &link).unwrap();
    view.update(cx, |w, cx| {
        w.leave_overview(cx);
        let (tx, _) = futures::channel::mpsc::unbounded();
        w.store = Store::new(dir.join("workbench.sock"), tx);
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "manager");
    assert!(view.read_with(cx, |w, _| w.error.is_some()
        && !w.manager_open()
        && w.hosted_view().is_none()));
    assert!(cx.debug_bounds("manager-start").is_none());
    assert!(!starting(&view, cx));
    std::fs::remove_file(link).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

fn waiting_for_me() -> Workspace {
    let mut w = managed(ProcessState::Running, None, true);
    let mut ask = step(
        "定负责人",
        &[],
        StepMark::Asks("请负责人先检查日志可以吗？".into()),
    );
    ask.from = Some("ms".into());
    w.task_steps.as_mut().unwrap().insert(
        "a".into(),
        vec![
            ask,
            step("查看日志", &[("a", "定负责人")], StepMark::Open),
            step("回复工单", &[("a", "查看日志")], StepMark::Open),
        ],
    );
    w
}
#[gpui::test]
fn linked_progress_uses_the_width_left_after_the_sidebar(cx: &mut TestAppContext) {
    let (_view, _duty, cx) = linked_window(cx, waiting_for_me());
    click(cx, "manager");
    let node = cx.debug_bounds("manager-step-a-定负责人").unwrap();
    assert!(
        node.size.width >= px(grid::COLUMN_MIN),
        "visible step width = {:?}",
        node.size.width
    );
    click(cx, "manager-step-a-定负责人");
    assert!(cx.debug_bounds("manager-detail").is_some());
    click(cx, "manager-question-a-定负责人");
    assert!(cx.debug_bounds("manager-detail").is_none());
}
#[gpui::test]
fn linked_answer_names_the_question_and_focuses_the_same_manager(cx: &mut TestAppContext) {
    let (_view, duty, cx) = linked_window(cx, waiting_for_me());
    click(cx, "manager");
    click(cx, "manager-answer-a-定负责人");
    assert!(duty.read_with(cx, |w, _| w.manager_open()
        && w.talk_terminal() == Some("m")));
    assert!(cx.debug_bounds("manager-reply-context").is_some());
    assert!(typing(&duty, cx));
    assert!(!starting(&duty, cx));
    click(cx, "manager-hide");
    click(cx, "manager-answer-a-定负责人");
    assert!(cx.debug_bounds("manager-reply-context").is_some());
    assert!(typing(&duty, cx));
}

#[gpui::test]
fn remote_space_opens_the_same_duty_manager(cx: &mut TestAppContext) {
    let (view, duty, cx) = linked_window(cx, waiting_for_me());
    let remote = view.update_in(cx, |w, window, cx| {
        let remote = cx.new(|cx| {
            let (tx, _) = futures::channel::mpsc::unbounded();
            let socket = std::env::temp_dir().join(format!("remote-{}/workbench.sock", id()));
            let store = Store::new(socket, tx);
            let path = store.socket();
            let host = crate::attach::as_far(path, || crate::attach::Host::of(path));
            assert!(host.attached());
            let search = Search::new(window, cx);
            let mut space = fixture();
            space.spaces[0].name = "Project".into();
            let mut child = Workbench::initial(host, store, space, Nav::default(), search, cx);
            child.hosts.embedded = true;
            child
        });
        w.subscribe_host(&remote, window, cx);
        w.hosts.views.push(("studio".into(), remote.clone()));
        w.draw_host("studio".into(), cx);
        cx.notify();
        remote
    });
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.hosted_view() == Some(remote.clone())));
    click(cx, "manager");
    assert!(view.read_with(cx, |w, _| w.hosted_view() == Some(duty.clone())));
    assert!(duty.read_with(cx, |w, _| w.manager_open()
        && w.talk_terminal() == Some("m")));
    assert!(cx.debug_bounds("manager-step-a-定负责人").is_some());
    assert!(cx.debug_bounds("manager-again").is_none());
    assert!(!starting(&remote, cx) && !starting(&duty, cx));
}
