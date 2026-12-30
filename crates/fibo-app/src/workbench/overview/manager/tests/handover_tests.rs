//! 换人 in a real window with a host that answers: the sheet comes first, and every way out of
//! a change that does not go through leads back to the one that was there.
use super::talk_tests::{managed, typing};
use super::*;
use fibo_core::content::Turn;
use fibo_core::handover::DeskAsk;
use fibo_core::layout::Layout;
use fibo_core::model::{AnswerAsk, Handover, MANAGER_SPACE, ManagerDesk};
use fibo_core::protocol::{CONTROL, MAJOR, receive, send};
use std::os::unix::net::UnixListener;
use std::sync::{Arc, Mutex};

const SHEET: &str = "<fibo handover=\"x\">\n手上有 2 件\n</fibo>";

/// A host that does what is asked of the desk and nothing else.
#[derive(Default)]
struct Fake {
    asked: Mutex<Vec<DeskAsk>>,
    workspace: Mutex<Workspace>,
    refuse: Mutex<Option<String>>,
}
impl Fake {
    fn answer(&self, request: Request) -> Reply {
        let mut w = self.workspace.lock().unwrap();
        let Request::ManagerDesk(ask) = request else {
            return match request {
                Request::Workspace => Reply::Workspace(w.clone()),
                _ => Reply::Ok,
            };
        };
        self.asked.lock().unwrap().push(ask.clone());
        if let Some(why) = self.refuse.lock().unwrap().clone() {
            return Reply::Error(why);
        }
        w.revision += 1;
        match ask {
            DeskAsk::Read { .. } => return Reply::Text(SHEET.into()),
            DeskAsk::Start {
                id,
                from,
                agent,
                terminal,
                ..
            } => {
                add(&mut w, &terminal);
                let handover = from.map(|from| Handover {
                    id,
                    from,
                    to: terminal,
                    agent,
                    at: now(),
                    until: now() + 120,
                    left_out: vec![],
                    tries: 0,
                });
                w.manager_desk.as_mut().unwrap().handover = handover;
            }
            DeskAsk::Cancel { .. } => {
                let ended = w.manager_desk.as_mut().unwrap().handover.take().unwrap();
                drop_terminal(&mut w, &ended.to);
            }
            DeskAsk::Force { .. } => {
                let ended = w.manager_desk.as_mut().unwrap().handover.take().unwrap();
                drop_terminal(&mut w, &ended.from);
            }
            DeskAsk::Wait { .. } => {
                let desk = w.manager_desk.as_mut().unwrap();
                desk.handover.as_mut().unwrap().until = now() + 120;
            }
            DeskAsk::Answer { .. } => w.manager_desk.as_mut().unwrap().answers.clear(),
            other => panic!("not the window's to ask: {other:?}"),
        }
        Reply::Workspace(w.clone())
    }
    fn asked(&self) -> Vec<DeskAsk> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}
fn add(w: &mut Workspace, id: &str) {
    let mut terminal = (w.terminals.iter()).find(|t| t.id == "m").unwrap().clone();
    (terminal.id, terminal.state) = (id.into(), ProcessState::Running);
    w.terminals.push(terminal);
    w.tabs.push(Tab {
        id: format!("tab-{id}"),
        space: MANAGER_SPACE.into(),
        default_task: None,
        title: String::new(),
        layout: Some(Layout::Leaf(id.into())),
    });
}
fn drop_terminal(w: &mut Workspace, id: &str) {
    w.tabs.retain(|t| t.id != format!("tab-{id}"));
    w.terminals.retain(|t| t.id != id);
}

fn hosted(
    cx: &mut TestAppContext,
    mut workspace: Workspace,
) -> (Entity<Workbench>, Arc<Fake>, &mut VisualTestContext) {
    workspace.manager_desk.get_or_insert_default();
    let fake = Arc::new(Fake {
        workspace: Mutex::new(workspace.clone()),
        ..Default::default()
    });
    let (view, cx) = window(cx, workspace);
    let dir = std::env::temp_dir().join(format!("desk-{}", id()));
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("w.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let host = Arc::clone(&fake);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let host = Arc::clone(&host);
            std::thread::spawn(move || {
                let Ok(_) = receive::<Request>(&mut stream) else {
                    return;
                };
                let hello = Reply::Hello {
                    major: MAJOR,
                    instance: "here".into(),
                    build: Default::default(),
                };
                let _ = send(&mut stream, CONTROL, &hello);
                while let Ok(request) = receive(&mut stream) {
                    let _ = send(&mut stream, CONTROL, &host.answer(request));
                }
            });
        }
    });
    view.update(cx, |w, _| {
        let (tx, _) = futures::channel::mpsc::unbounded();
        let mut store = Store::new(socket, tx);
        store.observe_instance("here");
        assert!(store.accept_workspace(Some("here"), 0, 0));
        w.store = store;
    });
    (view, fake, cx)
}
/// What the host has now, as its next status would bring it.
fn host_says(
    view: &Entity<Workbench>,
    fake: &Fake,
    cx: &mut VisualTestContext,
    change: impl FnOnce(&mut Workspace),
) {
    let next = {
        let mut w = fake.workspace.lock().unwrap();
        change(&mut w);
        w.revision += 1;
        w.clone()
    };
    view.update(cx, |w, cx| {
        w.apply_workspace(next, cx);
        w.sync_panes(cx);
        cx.notify();
    });
    cx.run_until_parked();
}
fn turn(w: &mut Workspace, turn: Turn, waiting: &str) {
    let content = Arc::make_mut(w.content.get_mut("ms").unwrap());
    (content.turn, content.waiting) = (turn, waiting.into());
}
fn talking(state: Turn) -> Workspace {
    let mut w = managed(ProcessState::Running, None, true);
    turn(&mut w, state, "");
    w
}
fn front(view: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |w, _| w.talk_terminal().map(str::to_owned))
}
fn shows(cx: &mut VisualTestContext, places: &[&'static str]) {
    for place in places {
        assert!(cx.debug_bounds(place).is_some(), "{place} is not there");
    }
}
fn hides(cx: &mut VisualTestContext, places: &[&'static str]) {
    for place in places {
        assert!(cx.debug_bounds(place).is_none(), "{place} is still there");
    }
}
/// Codex picked and started; its terminal.
fn started(view: &Entity<Workbench>, fake: &Fake, cx: &mut VisualTestContext) -> String {
    click(cx, "manager-again");
    click(cx, "manager-with-codex");
    click(cx, "manager-change-go");
    fake.asked();
    view.read_with(cx, |w, _| w.workspace.handover().unwrap().to.clone())
}

#[gpui::test]
fn the_user_reads_the_sheet_before_anything_starts(cx: &mut TestAppContext) {
    let (view, fake, cx) = hosted(cx, talking(Turn::Completed));
    click(cx, "manager-again");
    click(cx, "manager-with-codex");
    let asked = fake.asked();
    let [DeskAsk::Read { id, from, agent }] = &asked[..] else {
        panic!("{asked:?}")
    };
    assert_eq!((from.as_deref(), *agent), (Some("m"), Agent::Codex));
    shows(
        cx,
        &["manager-sheet", "manager-change-copy", "manager-change-no"],
    );
    // Every button is inside the column, under the sheet.
    let talk = cx.debug_bounds("manager-talk").unwrap();
    for place in ["manager-sheet", "manager-change-go", "manager-change-no"] {
        let at = cx.debug_bounds(place).unwrap();
        assert!(
            at.left() >= talk.left() && at.right() <= talk.right(),
            "{place}"
        );
        assert!(at.bottom() <= talk.bottom(), "{place}");
    }
    click(cx, "manager-change-no");
    hides(cx, &["manager-sheet"]);
    assert!(fake.asked().is_empty(), "nothing started");
    assert_eq!(front(&view, cx).as_deref(), Some("m"));

    click(cx, "manager-again");
    click(cx, "manager-with-codex");
    click(cx, "manager-change-go");
    let asked = fake.asked();
    let [
        DeskAsk::Read { id: second, .. },
        DeskAsk::Start {
            id: started,
            from,
            text,
            terminal,
            ..
        },
    ] = &asked[..]
    else {
        panic!("{asked:?}")
    };
    assert!(
        second == started && second != id,
        "each change has its own id"
    );
    assert_eq!(
        (from.as_deref(), &**text),
        (Some("m"), SHEET),
        "what was read is what is given"
    );
    // The new one's terminal is in front, and takes the keyboard: it may have to be logged in.
    assert_eq!(front(&view, cx).as_ref(), Some(terminal));
    hides(cx, &["manager-again", "manager-sheet"]);
    click(cx, "manager-change-side");
    assert_eq!(front(&view, cx).as_deref(), Some("m"));
    assert!(typing(&view, cx));
    click(cx, "manager-change-side");
    assert_eq!(front(&view, cx).as_ref(), Some(terminal));
}

#[gpui::test]
fn one_at_work_is_waited_for_or_cut_off_as_the_user_says(cx: &mut TestAppContext) {
    let (view, fake, cx) = hosted(cx, talking(Turn::Running));
    let pick = |cx: &mut VisualTestContext| {
        click(cx, "manager-again");
        click(cx, "manager-with-codex");
    };
    pick(cx);
    assert!(fake.asked().is_empty(), "asked first");
    hides(cx, &["manager-change-look"]);
    click(cx, "manager-change-wait");
    assert!(fake.asked().is_empty());
    // Something else moved; its turn goes on.
    host_says(&view, &fake, cx, |_| ());
    assert!(fake.asked().is_empty());
    host_says(&view, &fake, cx, |w| turn(w, Turn::Completed, ""));
    assert!(matches!(&fake.asked()[..], [DeskAsk::Read { .. }]));
    shows(cx, &["manager-sheet"]);
    click(cx, "manager-change-no");

    host_says(&view, &fake, cx, |w| turn(w, Turn::Running, ""));
    pick(cx);
    click(cx, "manager-change-now");
    assert!(matches!(&fake.asked()[..], [DeskAsk::Read { .. }]));
    click(cx, "manager-change-no");

    // It asks something: that goes with it, so it is offered to be answered first.
    host_says(&view, &fake, cx, |w| turn(w, Turn::Waiting, "覆盖吗？"));
    pick(cx);
    hides(cx, &["manager-change-wait"]);
    click(cx, "manager-change-look");
    hides(cx, &["manager-change-look", "manager-change-now"]);
    assert!(typing(&view, cx) && fake.asked().is_empty());
}

#[gpui::test]
fn every_way_a_change_can_stop_has_a_way_on(cx: &mut TestAppContext) {
    let (view, fake, cx) = hosted(cx, talking(Turn::Completed));
    let to = started(&view, &fake, cx);
    let mark = |cx: &mut VisualTestContext| view.read_with(cx, |w, _| w.desk_needs_you());
    let stuck = ["manager-change-force", "manager-change-longer"];
    let handover = |w: &mut Workspace, change: fn(&mut Handover)| {
        change(w.manager_desk.as_mut().unwrap().handover.as_mut().unwrap())
    };
    shows(cx, &["manager-change-side", "manager-change-cancel"]);
    hides(cx, &stuck);
    // Sent back once: it looks again by itself.
    host_says(&view, &fake, cx, |w| {
        handover(w, |h| (h.tries, h.left_out) = (1, vec!["a".into()]))
    });
    hides(cx, &stuck);
    assert!(!mark(cx));
    host_says(&view, &fake, cx, |w| handover(w, |h| h.until = now() - 1));
    shows(cx, &stuck);
    assert!(mark(cx), "its button says it waits for you");
    click(cx, "manager-change-longer");
    assert!(matches!(&fake.asked()[..], [DeskAsk::Wait { .. }]));
    hides(cx, &stuck);
    // Wrong twice: only the user can say.
    host_says(&view, &fake, cx, |w| handover(w, |h| h.tries = 2));
    shows(cx, &["manager-change-force", "manager-change-cancel"]);
    hides(cx, &["manager-change-longer"]);
    click(cx, "manager-change-cancel");
    assert!(matches!(&fake.asked()[..], [DeskAsk::Cancel { .. }]));
    assert_eq!(front(&view, cx).as_deref(), Some("m"));
    shows(cx, &["manager-again"]);

    // It is gone: the same one again, or another, each with a new sheet.
    let end = |view: &Entity<Workbench>, cx: &mut VisualTestContext| {
        host_says(view, &fake, cx, |w| {
            let to = w.handover().unwrap().to.clone();
            for t in w.terminals.iter_mut().filter(|t| t.id == to) {
                (t.state, t.exit_code) = (ProcessState::Exited, Some(127));
            }
        });
    };
    assert_ne!(started(&view, &fake, cx), to);
    end(&view, cx);
    assert_eq!(
        front(&view, cx).as_deref(),
        Some("m"),
        "nothing to see there"
    );
    hides(cx, &["manager-change-side", "manager-change-force"]);
    click(cx, "manager-change-retry");
    let asked = fake.asked();
    assert!(
        matches!(
            &asked[..],
            [
                DeskAsk::Cancel { .. },
                DeskAsk::Read {
                    agent: Agent::Codex,
                    ..
                }
            ]
        ),
        "{asked:?}"
    );
    click(cx, "manager-change-go");
    end(&view, cx);
    fake.asked();
    click(cx, "manager-change-other");
    assert!(matches!(&fake.asked()[..], [DeskAsk::Cancel { .. }]));
    shows(cx, &["manager-with-claude", "manager-with-codex"]);
    click(cx, "manager-again");

    let to = started(&view, &fake, cx);
    host_says(&view, &fake, cx, |w| handover(w, |h| h.tries = 2));
    click(cx, "manager-change-force");
    assert!(matches!(&fake.asked()[..], [DeskAsk::Force { .. }]));
    assert_eq!(front(&view, cx), Some(to));
    hides(cx, &["manager-change-force", "manager-change-side"]);
}

#[gpui::test]
fn a_refusal_is_said_and_the_old_one_is_still_there(cx: &mut TestAppContext) {
    let (view, fake, cx) = hosted(cx, talking(Turn::Completed));
    let refuse = |why: Option<&str>| *fake.refuse.lock().unwrap() = why.map(str::to_owned);
    refuse(Some("Kimi 启动时收不了交接单"));
    click(cx, "manager-again");
    click(cx, "manager-with-codex");
    hides(cx, &["manager-sheet", "manager-change-go"]);
    refuse(None);
    click(cx, "manager-change-now");
    shows(cx, &["manager-sheet"]);
    // It could not be started: the sheet stays, to try again or not.
    refuse(Some("no such command"));
    click(cx, "manager-change-go");
    shows(cx, &["manager-sheet", "manager-change-go"]);
    let note = |cx: &mut VisualTestContext| {
        view.read_with(cx, |w, _| w.overview.manager.talk.note.clone())
    };
    assert!(note(cx).is_some_and(|n| n.contains("no such command")));
    assert_eq!(front(&view, cx).as_deref(), Some("m"));
    // Another window ended this one meanwhile: what was read is about one that is gone.
    refuse(None);
    host_says(&view, &fake, cx, |w| {
        drop_terminal(w, "m");
        let mut next = managed(ProcessState::Running, None, true);
        for t in next.terminals.iter_mut().filter(|t| t.id == "m") {
            t.id = "other".into();
        }
        let tab = next.tabs.last_mut().unwrap();
        (tab.id, tab.layout) = ("tab-other".into(), Some(Layout::Leaf("other".into())));
        w.terminals.push(next.terminals.pop().unwrap());
        w.tabs.push(next.tabs.pop().unwrap());
    });
    hides(cx, &["manager-sheet", "manager-change-go"]);
}

#[gpui::test]
fn with_nothing_to_hand_over_it_is_as_before(cx: &mut TestAppContext) {
    // Nothing was said in it yet.
    let (_, fake, cx) = hosted(cx, managed(ProcessState::Running, None, false));
    click(cx, "manager-again");
    click(cx, "manager-with-codex");
    hides(cx, &["manager-sheet", "manager-change-now"]);
    assert!(fake.asked().is_empty());
}

/// It ended, and another goes on: the sheet all the same, and nobody to wait for.
#[gpui::test]
fn after_it_ended_another_one_gets_the_sheet_too(cx: &mut TestAppContext) {
    let (view, fake, cx) = hosted(cx, managed(ProcessState::Exited, Some(0), true));
    click(cx, "manager-with-codex");
    assert!(matches!(
        &fake.asked()[..],
        [DeskAsk::Read { from: None, .. }]
    ));
    shows(cx, &["manager-sheet"]);
    click(cx, "manager-change-go");
    assert!(matches!(
        &fake.asked()[..],
        [DeskAsk::Start { from: None, .. }]
    ));
    hides(cx, &["manager-sheet", "manager-change-cancel"]);
    assert!(front(&view, cx).is_some());
}

/// It says nothing more until its limit renews: another one can go on meanwhile.
#[gpui::test]
fn out_of_quota_it_offers_another_one(cx: &mut TestAppContext) {
    let (view, fake, cx) = hosted(cx, talking(Turn::Completed));
    hides(cx, &["manager-limit-change"]);
    host_says(&view, &fake, cx, |w| {
        let content = Arc::make_mut(w.content.get_mut("ms").unwrap());
        content.turn = Turn::Error;
        content.error = "You've hit your session limit · resets 7:30pm (Asia/Shanghai)".into();
        content.signal_at = now();
    });
    click(cx, "manager-limit-change");
    // The same list, and the sheet as ever: its turn is over, so nothing is cut off.
    hides(cx, &["manager-limit-change"]);
    click(cx, "manager-with-codex");
    assert!(matches!(&fake.asked()[..], [DeskAsk::Read { .. }]));
    shows(cx, &["manager-sheet"]);
}

#[gpui::test]
fn an_answer_for_the_user_shows_the_question_until_it_is_settled(cx: &mut TestAppContext) {
    let mut w = talking(Turn::Completed);
    let s = w.agent_sessions.iter().find(|s| s.id != "ms").unwrap();
    let (session, terminal) = (s.id.clone(), "asker".to_owned());
    let mut row = w.terminals[0].clone();
    row.id = terminal.clone();
    w.terminals.push(row);
    for s in w.agent_sessions.iter_mut().filter(|s| s.id == session) {
        (s.terminal, s.current) = (Some(terminal.clone()), true);
    }
    let content = fibo_core::content::Content {
        interactive: true,
        turn: Turn::Waiting,
        waiting: "覆盖 config.toml 吗？".into(),
        ..Default::default()
    };
    let event = content.event_key(fibo_core::hook::Event::Waiting);
    w.content.insert(session.clone(), content.into());
    w.manager_desk = Some(ManagerDesk {
        answers: vec![AnswerAsk {
            id: "q".into(),
            terminal,
            session,
            question: "覆盖 config.toml 吗？".into(),
            event,
            text: "不覆盖".into(),
            option: None,
            at: now(),
        }],
        ..Default::default()
    });
    let (view, fake, cx) = hosted(cx, w);
    shows(
        cx,
        &["manager-answer", "manager-answer-yes", "manager-answer-no"],
    );
    assert!(view.read_with(cx, |w, _| w.desk_needs_you()));
    click(cx, "manager-answer-no");
    let asked = fake.asked();
    assert!(
        matches!(&asked[..], [DeskAsk::Answer { ask, send: false }] if ask == "q"),
        "{asked:?}"
    );
    hides(cx, &["manager-answer"]);
}
