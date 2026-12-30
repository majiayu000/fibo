use super::*;
use crate::content::{Content, Quote, Turn};
use crate::layout::Layout;

const FOLDER: &str = "/r/manager";

/// 总管 in `old`, one taking over in `new`, each with a conversation something was said in.
pub(crate) fn changing() -> Workspace {
    let mut w = crate::sample::every_state();
    w.spaces.push(Space {
        id: MANAGER_SPACE.into(),
        name: "总管".into(),
        cwd: FOLDER.into(),
    });
    for (n, id) in ["old", "new"].into_iter().enumerate() {
        let mut terminal = w.terminals[0].clone();
        (terminal.id, terminal.space) = (id.into(), MANAGER_SPACE.into());
        terminal.state = ProcessState::Running;
        w.terminals.push(terminal);
        w.tabs.push(Tab {
            id: format!("tab-{id}"),
            space: MANAGER_SPACE.into(),
            default_task: None,
            title: String::new(),
            layout: Some(Layout::Leaf(id.into())),
        });
        let mut s = (*w.agent_sessions[0]).clone();
        (s.id, s.cli_session_id) = (format!("s-{id}"), format!("s-{id}"));
        (s.cwd, s.task, s.current) = (FOLDER.into(), None, true);
        (s.terminal, s.updated) = (Some(id.into()), 1_000 + n as u64);
        w.agent_sessions.push(s.into());
        let content = Content {
            turn: Turn::Completed,
            asks: vec![Quote {
                text: "派个活".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        w.content.insert(format!("s-{id}"), content.into());
    }
    w.manager_desk = Some(ManagerDesk {
        handover: Some(Handover {
            id: "3f2a9c".into(),
            from: "old".into(),
            to: "new".into(),
            agent: Agent::Codex,
            at: 100,
            until: 220,
            left_out: vec![],
            tries: 0,
        }),
        ..Default::default()
    });
    w
}
fn in_office(w: &Workspace) -> &str {
    match w.manager() {
        Manager::Up { terminal, .. } => &terminal.id,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_old_one_is_the_manager_until_the_new_one_took_over() {
    let mut w = changing();
    assert_eq!(in_office(&w), "old");
    assert!(w.takes_over("new") && !w.takes_over("old"));
    assert!(w.is_manager_terminal("new"), "in no list all the same");
    // The old one ended by itself meanwhile: still not the new one.
    for t in w.terminals.iter_mut().filter(|t| t.id == "old") {
        t.state = ProcessState::Exited;
    }
    let Manager::Down { last: Some(s), .. } = w.manager() else {
        panic!("{:?}", w.manager());
    };
    assert_eq!(s.id, "s-old", "not the newer one that only looked");
    w.manager_desk.as_mut().unwrap().handover = None;
    assert_eq!(in_office(&w), "new");
}

#[test]
fn one_that_was_not_let_in_is_never_gone_on_with() {
    let mut w = changing();
    let desk = w.manager_desk.as_mut().unwrap();
    desk.handover = None;
    desk.pass_over(Some("s-new".into()));
    desk.pass_over(Some("s-new".into()));
    desk.pass_over(None);
    assert_eq!(desk.passed_over, ["s-new"]);
    w.tabs.retain(|t| t.id != "tab-new");
    for t in w.terminals.iter_mut().filter(|t| t.id == "old") {
        t.state = ProcessState::Interrupted;
    }
    assert!(matches!(w.manager(), Manager::Down { last: Some(s), .. } if s.id == "s-old"));
    let desk = w.manager_desk.as_mut().unwrap();
    for n in 0..80 {
        desk.pass_over(Some(format!("later-{n}")));
    }
    assert_eq!(desk.passed_over.len(), PASSED_OVER);
}

#[test]
fn where_it_stands_is_read_from_its_terminal_its_receipts_and_the_time() {
    let mut w = changing();
    let at = |w: &Workspace, now| w.handover().unwrap().stand(w, now);
    assert_eq!(at(&w, 150), HandoverStand::Checking);
    assert_eq!(at(&w, 221), HandoverStand::Late);
    let h = |w: &mut Workspace, tries| {
        let h = w.manager_desk.as_mut().unwrap().handover.as_mut().unwrap();
        (h.tries, h.left_out) = (tries, vec!["task".into()]);
    };
    h(&mut w, 1);
    let again = at(&w, 150);
    assert_eq!(again, HandoverStand::Again(vec!["task".into()]));
    assert!(!again.needs_you(), "it was told to look again");
    assert_eq!(at(&w, 221), HandoverStand::Late);
    h(&mut w, 2);
    assert_eq!(at(&w, 150), HandoverStand::Wrong(vec!["task".into()]));
    // Whatever its receipts said, one that is gone is gone.
    for t in w.terminals.iter_mut().filter(|t| t.id == "new") {
        (t.state, t.exit_code) = (ProcessState::Exited, Some(127));
    }
    assert_eq!(at(&w, 150), HandoverStand::Ended(Some(127)));
    // Asked for and not there yet, then never.
    w.terminals.retain(|t| t.id != "new");
    h(&mut w, 0);
    assert_eq!(at(&w, 105), HandoverStand::Checking);
    assert_eq!(at(&w, 116), HandoverStand::Ended(None));
}

#[test]
fn an_answer_waits_only_while_its_own_question_does() {
    let mut w = changing();
    let s = w.agent_sessions.iter().find(|s| s.id == "waiting").unwrap();
    let terminal = s.terminal.clone().unwrap();
    let event = w.content["waiting"].event_key(crate::hook::Event::Waiting);
    w.manager_desk.as_mut().unwrap().answers = vec![AnswerAsk {
        id: "a".into(),
        terminal,
        session: "waiting".into(),
        question: "覆盖吗？".into(),
        event,
        text: "覆盖".into(),
        option: None,
        at: 100,
    }];
    assert_eq!(w.manager_answers().count(), 1);
    // The same words asked again are another question.
    std::sync::Arc::make_mut(w.content.get_mut("waiting").unwrap()).begin_wait();
    assert_eq!(w.manager_answers().count(), 0);
}

/// A window or a host from before it: the field is not there, and nothing is taken for it.
#[test]
fn a_host_from_before_it_has_no_desk() {
    let mut json = serde_json::to_value(changing()).unwrap();
    json.as_object_mut().unwrap().remove("manager_desk");
    let w: Workspace = serde_json::from_value(json).unwrap();
    assert!(w.manager_desk.is_none() && w.handover().is_none());
    assert_eq!(in_office(&w), "new", "the newer one counts, as it did");
}
