//! The conversation in the middle: every state it can be in, and every way in and out.
use super::*;
use fibo_core::content::{Content, Quote};
use fibo_core::layout::Layout;
use fibo_core::model::MANAGER_SPACE;

const FOLDER: &str = "/r/manager";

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
        (s.cwd, s.task, s.runtime) = (FOLDER.into(), None, Agent::Claude);
        s.outcome = Default::default();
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
/// The keyboard is in the box.
pub(super) fn typing(view: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    view.update_in(cx, |w, window, cx| {
        let field = w.overview.manager.compose.field.as_ref();
        field.is_some_and(|(f, _)| f.focus_handle(cx).is_focused(window))
    })
}
fn in_terminal(view: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    view.update_in(cx, |w, window, cx| {
        (w.layout.panes.get("m")).is_some_and(|p| p.focus_handle(cx).is_focused(window))
    })
}
fn bubbles(view: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<(String, chat::Going)> {
    view.read_with(cx, |w, cx| {
        let chat = w.overview.manager.chat();
        (chat.iter())
            .flat_map(|c| c.read(cx).outgoing().iter())
            .map(|o| (o.text.clone(), o.state.clone()))
            .collect()
    })
}

#[gpui::test]
fn the_box_takes_the_keyboard_and_its_key_leads_in_and_out(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, managed(ProcessState::Running, None, true));
    let toggle = |cx: &mut VisualTestContext| {
        view.update_in(cx, |w, window, cx| w.toggle_manager(window, cx));
        cx.run_until_parked();
    };
    assert!(typing(&view, cx), "opened, it is there to be written to");
    view.update_in(cx, |w, window, cx| window.focus(&w.overview.focus, cx));
    toggle(cx);
    assert!(typing(&view, cx), "from the page to its box");
    // What is typed there is no key of the page: `n` would open a new todo.
    cx.simulate_input("n");
    assert!(view.read_with(cx, |w, _| w.tasks.board_quick.is_none() && w.manager_open()));
    toggle(cx);
    assert!(view.read_with(cx, |w, _| !w.nav.overview() && !w.manager_open()));
    // What was written is there the next time.
    toggle(cx);
    assert!(typing(&view, cx));
    view.read_with(cx, |w, cx| {
        let (field, _) = w.overview.manager.compose.field.as_ref().unwrap();
        assert_eq!(field.read(cx).text, "n");
    });
}

#[gpui::test]
fn its_terminal_is_held_only_while_it_is_shown(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, managed(ProcessState::Running, None, true));
    let held =
        |cx: &mut VisualTestContext| view.read_with(cx, |w, _| w.layout.panes.contains_key("m"));
    // Its notifications come while nobody looks at the terminal.
    assert!(!held(cx));
    click(cx, "manager-more");
    click(cx, "manager-terminal");
    assert!(held(cx) && in_terminal(&view, cx) && seen(cx, "manager-pane"));
    assert!(
        !seen(cx, "manager-box"),
        "its own box is the one to write in"
    );
    // What stands over the box brings the conversation back with it.
    click(cx, "manager-todo-a");
    assert!(!held(cx) && seen(cx, "manager-item") && seen(cx, "manager-box"));
    click(cx, "manager-item-close");
    click(cx, "manager-more");
    click(cx, "manager-terminal");
    click(cx, "manager-more");
    click(cx, "manager-terminal");
    assert!(!held(cx) && typing(&view, cx));
}

#[gpui::test]
fn a_menu_closes_on_a_press_beside_it_and_on_escape(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, managed(ProcessState::Running, None, true));
    click(cx, "manager-who");
    assert!(seen(cx, "manager-with-claude"));
    click(cx, "manager-chat");
    assert!(!seen(cx, "manager-with-claude"));
    click(cx, "manager-more");
    assert!(seen(cx, "manager-again"));
    cx.simulate_keystrokes("escape");
    assert!(!seen(cx, "manager-again") && view.read_with(cx, |w, _| w.manager_open()));
}

#[gpui::test]
fn a_new_conversation_is_asked_for_twice(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, managed(ProcessState::Running, None, true));
    let ask = |cx: &mut VisualTestContext| {
        click(cx, "manager-more");
        click(cx, "manager-again");
        assert!(seen(cx, "manager-confirm"));
    };
    ask(cx);
    assert!(!starting(&view, cx));
    click(cx, "manager-again-no");
    assert!(!seen(cx, "manager-confirm"));
    ask(cx);
    cx.simulate_keystrokes("escape");
    assert!(!seen(cx, "manager-confirm") && view.read_with(cx, |w, _| w.manager_open()));
    ask(cx);
    click(cx, "manager-again-yes");
    // No host answers here: it says so, and the one that runs is still there.
    view.read_with(cx, |w, _| {
        let talk = &w.overview.manager.talk;
        assert!(talk.note.is_some() && talk.starting.is_none() && talk.again.is_none());
        assert!(
            matches!(w.workspace.manager(), Manager::Up { terminal, .. } if terminal.id == "m")
        );
    });
    assert!(seen(cx, "manager-retry"));
}

/// Another one answers from here on: the conversation is another one, so it is asked first.
#[gpui::test]
fn picking_who_answers_asks_first_while_one_is_there(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, managed(ProcessState::Running, None, true));
    view.update(cx, |w, _| {
        w.tasks.found = Some(["claude", "codex"].map(String::from).into());
    });
    click(cx, "manager-who");
    click(cx, "manager-with-codex");
    view.read_with(cx, |w, _| {
        let again = w.overview.manager.talk.again.as_ref().unwrap();
        assert_eq!((again.terminal.as_str(), again.agent), ("m", Agent::Codex));
    });
    assert!(seen(cx, "manager-confirm") && !starting(&view, cx));
    // The one that answers already: nothing to ask.
    click(cx, "manager-again-no");
    click(cx, "manager-who");
    click(cx, "manager-with-claude");
    assert!(!seen(cx, "manager-confirm"));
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
        assert!(
            matches!(w.workspace.manager(), Manager::Up { terminal, .. } if terminal.id == "m")
        );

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
fn never_started_it_says_what_it_is_for_and_starts_with_the_first_words(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, stepped(1));
    assert!(!starting(&view, cx), "who it is to be is the user's to say");
    assert!(seen(cx, "manager-first") && seen(cx, "manager-box"));
    assert!(!seen(cx, "manager-resume") && !seen(cx, "manager-chat"));

    // The Agent of choice is not on this computer: one that is takes its place.
    let found = |names: &[&str], cx: &mut VisualTestContext| {
        view.update(cx, |w, cx| {
            w.tasks.found = Some(names.iter().map(|n| n.to_string()).collect());
            cx.notify();
        });
        cx.run_until_parked();
        view.read_with(cx, |w, _| w.answering_agent())
    };
    assert_eq!(found(&["claude"], cx), Agent::Claude);
    assert_eq!(found(&["codex"], cx), Agent::Codex);
    found(&["claude", "codex"], cx);
    click(cx, "manager-pick-claude");
    assert_eq!(
        view.read_with(cx, |w, _| w.picked_agent()),
        Some(Agent::Claude)
    );
    assert!(!starting(&view, cx));

    // The first words start it. No host answers here: they stay, with why, and can go again.
    view.update_in(cx, |w, window, cx| {
        assert!(w.focus_manager(window, cx));
    });
    cx.simulate_input("派个活");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let [(text, state)] = &bubbles(&view, cx)[..] else {
        panic!("one thing was said");
    };
    assert_eq!(text, "派个活");
    assert!(!matches!(state, chat::Going::Sent { .. }), "{state:?}");
    assert!(seen(cx, "manager-chat") && seen(cx, "manager-retry"));
}

/// An input method left its word unfinished, and the button did nothing.
#[gpui::test]
fn the_button_sends_what_the_box_shows(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, managed(ProcessState::Running, None, true));
    view.update_in(cx, |w, window, cx| {
        assert!(w.focus_manager(window, cx));
        let (field, _) = w.overview.manager.compose.field.as_ref().unwrap();
        field.update(cx, |f, cx| {
            gpui::EntityInputHandler::replace_and_mark_text_in_range(
                f,
                None,
                "派个活",
                None,
                window,
                cx,
            );
            assert!(f.composing());
        });
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "manager-send");
    assert_eq!(bubbles(&view, cx)[0].0, "派个活");
    view.read_with(cx, |w, cx| {
        let (field, _) = w.overview.manager.compose.field.as_ref().unwrap();
        assert!(field.read(cx).text.is_empty() && !field.read(cx).composing());
    });
    // The keyboard is still in the box.
    cx.simulate_input("再来一个");
    view.read_with(cx, |w, cx| {
        let (field, _) = w.overview.manager.compose.field.as_ref().unwrap();
        assert_eq!(field.read(cx).text, "再来一个");
    });
}

/// Said, and the page left before it was up to hear it.
#[gpui::test]
fn what_was_said_goes_once_it_is_there_wherever_the_user_is(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, stepped(1));
    view.update(cx, |w, cx| {
        w.manager_chat(cx)
            .update(cx, |chat, cx| chat.send("派个活".into(), now(), cx));
        w.overview.manager.talk.starting = Some("m".into());
        w.overview.manager.compose.pick = Some(Agent::Codex);
        w.flush_said(cx);
        w.leave_overview(cx);
    });
    assert!(matches!(bubbles(&view, cx)[0].1, chat::Going::Waiting));
    view.update(cx, |w, cx| {
        w.apply_workspace(managed(ProcessState::Running, None, true), cx);
        assert!(!w.manager_open());
    });
    cx.run_until_parked();
    assert!(!matches!(bubbles(&view, cx)[0].1, chat::Going::Waiting));
    // Who was picked is there now: the next time it just goes on.
    view.read_with(cx, |w, _| {
        assert!(w.overview.manager.compose.pick.is_none())
    });
}

#[gpui::test]
fn it_goes_on_by_itself_when_opened_or_lost_but_not_after_it_was_ended(cx: &mut TestAppContext) {
    // Ended with the page in front, by `/exit`: starting it again at once would undo that.
    let (view, cx) = window(cx, managed(ProcessState::Exited, Some(0), true));
    view.update(cx, |w, cx| w.sync_panes(cx));
    view.read_with(cx, |w, _| assert!(w.overview.manager.talk.note.is_none()));
    assert!(seen(cx, "manager-down") && seen(cx, "manager-resume"));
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
    assert!(!seen(cx, "manager-box") && !seen(cx, "manager-list"));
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
    click(cx, "manager-more");
    click(cx, "manager-again");
    assert!(seen(cx, "manager-confirm"));
    view.update(cx, |w, cx| {
        let mut next = managed(ProcessState::Running, None, false);
        next.terminals.last_mut().unwrap().id = "replacement".into();
        next.tabs.last_mut().unwrap().layout = Some(Layout::Leaf("replacement".into()));
        w.apply_workspace(next, cx);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(!seen(cx, "manager-confirm"));
}

/// A turn that ended on a used-up limit: who else can answer, and going on once it renews.
#[gpui::test]
fn a_used_up_limit_says_when_and_offers_another_one(cx: &mut TestAppContext) {
    let mut w = managed(ProcessState::Running, None, true);
    let content = std::sync::Arc::make_mut(w.content.get_mut("ms").unwrap());
    content.error = "You've hit your session limit · resets 11:59pm".into();
    content.turn = fibo_core::content::Turn::Error;
    (content.turn_started, content.signal_at) = (now() - 60, now());
    let (view, cx) = window(cx, w);
    view.update(cx, |w, cx| {
        w.tasks.found = Some(["claude", "codex"].map(String::from).into());
        cx.notify();
    });
    cx.run_until_parked();
    assert!(seen(cx, "manager-stopped") && seen(cx, "manager-look"));
    assert!(seen(cx, "manager-swap") && !seen(cx, "manager-go-on"));
    // Nothing runs that it would cut off: it is not asked twice.
    click(cx, "manager-swap");
    view.read_with(cx, |w, _| {
        let talk = &w.overview.manager.talk;
        assert!(talk.again.is_none() && talk.note.is_some());
    });
}

#[gpui::test]
fn another_prompt_than_the_one_shown_is_not_answered(cx: &mut TestAppContext) {
    let asking = |instance: &str| {
        let mut w = managed(ProcessState::Running, None, true);
        let content = std::sync::Arc::make_mut(w.content.get_mut("ms").unwrap());
        content.turn = fibo_core::content::Turn::Waiting;
        content.approval = "Do you want to proceed?".into();
        content.wait_instance = Some(instance.into());
        w
    };
    let (view, cx) = window(cx, asking("one"));
    assert!(seen(cx, "manager-approval"));
    // What it is about could not be read here: saying yes is left to its terminal.
    assert!(!seen(cx, "manager-allow") && seen(cx, "manager-deny") && seen(cx, "manager-look"));
    let details = fibo_remote::protocol::Ask {
        question: "Do you want to proceed?".into(),
        subject: "git push".into(),
        ..Default::default()
    };
    view.update(cx, |w, cx| {
        let approvals = &mut w.overview.manager.approvals;
        approvals.get_mut("m").unwrap().about = Some(details.clone());
        cx.notify();
    });
    cx.run_until_parked();
    assert!(seen(cx, "manager-allow"));
    // The next one came: the words of the one before are not its own, nor is a yes to them.
    view.update(cx, |w, cx| {
        w.apply_workspace(asking("two"), cx);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(seen(cx, "manager-approval") && !seen(cx, "manager-allow"));
}

pub(super) fn linked_window(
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
        assert!(duty.read_with(cx, |w, _| w.manager_open()));
        assert!(seen(cx, "manager-talk") && seen(cx, "manager-todo-a"));
        // Its own computer starts and ends it.
        click(cx, "manager-more");
        assert!(seen(cx, "manager-terminal") && !seen(cx, "manager-again"));
        click(cx, "manager-more");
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
    assert!(!seen(cx, "manager-first") && !starting(&view, cx));
    std::fs::remove_file(link).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[gpui::test]
fn remote_space_opens_the_same_duty_manager(cx: &mut TestAppContext) {
    let (view, duty, cx) = linked_window(cx, managed(ProcessState::Running, None, true));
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
    assert!(duty.read_with(cx, |w, _| w.manager_open()));
    assert!(seen(cx, "manager-todo-a"));
    assert!(!starting(&remote, cx) && !starting(&duty, cx));
}

/// A conversation of 待办 a at work, in a tab with nothing to start again as it shows:
/// there is no host to ask.
fn at_work() -> Workspace {
    let mut w = super::ask_tests::prompting("", None);
    let content = std::sync::Arc::make_mut(w.content.get_mut("ws").unwrap());
    content.turn = fibo_core::content::Turn::Running;
    (w.terminals.iter_mut()).for_each(|t| t.state = ProcessState::Running);
    w
}
fn open_its_conversation(view: &Entity<Workbench>, cx: &mut VisualTestContext) {
    for at in ["manager-todo-a", "manager-step-a-测", "manager-step-who"] {
        click(cx, at);
    }
    assert!(view.read_with(cx, |w, _| {
        !w.manager_open() && w.nav.focused.as_deref() == Some("t0")
    }));
    assert!(seen(cx, "back-to-manager"));
}

/// A conversation opened from the page said nothing of how to get back to it.
#[gpui::test]
fn a_conversation_opened_from_here_leads_back(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, at_work());
    let leads_back = |view: &Entity<Workbench>, cx: &mut VisualTestContext, id: &str| {
        view.update(cx, |w, cx| {
            let sessions = &w.workspace.agent_sessions;
            let s = sessions.iter().find(|s| s.id == id).unwrap().clone();
            w.back_to_manager(Some(&s), cx).is_some()
        })
    };
    // Opened from elsewhere, it has nothing to lead back to.
    assert!(!leads_back(&view, cx, "ws"));
    open_its_conversation(&view, cx);
    assert!(leads_back(&view, cx, "ws") && !leads_back(&view, cx, "history"));
    click(cx, "back-to-manager");
    // The todo it was opened from is open again, with the words of the step, and the box is
    // there to be written to.
    assert!(view.read_with(cx, |w, _| w.manager_open()));
    assert_eq!(open(&view, cx), (Some("a".into()), Some("测".into())));
    assert!(seen(cx, "manager-item") && seen(cx, "manager-step-who") && typing(&view, cx));
    assert!(!leads_back(&view, cx, "ws"));
    // Put away by the user, it stays so the next time.
    click(cx, "manager-step-a-测");
    assert_eq!(open(&view, cx), (Some("a".into()), None));
}
/// Marked done from the conversation, the todo is on the list no more: nothing of it is
/// left open to stand where a question goes.
#[gpui::test]
fn a_todo_finished_meanwhile_is_not_open_on_the_way_back(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, at_work());
    open_its_conversation(&view, cx);
    view.update(cx, |w, cx| {
        let done = fibo_core::model::Outcome::Completed;
        w.workspace.task_outcomes.insert("a".into(), done);
        cx.notify();
    });
    click(cx, "back-to-manager");
    assert!(view.read_with(cx, |w, _| w.manager_open()));
    assert_eq!(open(&view, cx), (None, None));
    assert!(typing(&view, cx));
}

/// Its key left the other computer altogether, not only the conversation.
#[gpui::test]
fn the_key_leads_back_from_a_conversation_on_the_managers_computer(cx: &mut TestAppContext) {
    let (view, duty, cx) = linked_window(cx, at_work());
    click(cx, "manager");
    open_its_conversation(&duty, cx);
    duty.update_in(cx, |w, window, cx| w.toggle_manager(window, cx));
    cx.run_until_parked();
    assert!(duty.read_with(cx, |w, _| w.manager_open()));
    assert_eq!(open(&duty, cx).0.as_deref(), Some("a"));
    assert!(view.read_with(cx, |w, _| w.hosted_view() == Some(duty.clone())));
    // On the page, it leads out.
    duty.update_in(cx, |w, window, cx| w.toggle_manager(window, cx));
    cx.run_until_parked();
    assert!(view.read_with(cx, |w, _| w.hosted_view().is_none()));
}
