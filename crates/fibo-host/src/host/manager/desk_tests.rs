use super::super::tests::{host, left, place};
use super::*;
use crate::host::scheduled::tests::gone;
use fibo_core::content::{Content, Turn};
use fibo_core::model::{HandoverStand, StepChange, Task};

/// A host with 总管 in `old`, two todos with a step each, and one taking over in `new`.
fn changing() -> (Shared, std::path::PathBuf) {
    let (shared, root) = running();
    begin(&shared, "new", "h1").unwrap();
    talks(&shared, "new", Agent::Codex);
    (shared, root)
}
fn running() -> (Shared, std::path::PathBuf) {
    let (shared, root) = host(|w| {
        for id in ["aaaa1111", "bbbb2222"] {
            let mut task: Task = fibo_core::sample::every_state().tasks[0].clone();
            (task.id, task.space, task.title) = (id.into(), "s".into(), format!("待办 {id}"));
            w.tasks.push(task);
            w.edit(Edit::SetTaskStep {
                task: id.into(),
                step: "做".into(),
                from: None,
                changes: vec![StepChange::By(None)],
            })
            .unwrap();
        }
    });
    {
        let mut h = lock(&shared).unwrap();
        let mut next = h.workspace.clone();
        left(&mut next, &root, ProcessState::Running);
        h.commit(next).unwrap();
    }
    talks(&shared, "old", Agent::Claude);
    (shared, root)
}
fn talks(shared: &Shared, terminal: &str, agent: Agent) {
    let mut h = lock(shared).unwrap();
    let mut next = h.workspace.clone();
    let id = format!("s-{terminal}");
    let mut s = crate::host::tests::session(&id, 1_000, Some(terminal), true);
    s.runtime = agent;
    s.cwd = next.manager_folder().unwrap().into();
    next.agent_sessions.push(s.into());
    let content = Content {
        turn: Turn::Completed,
        ..Default::default()
    };
    next.content.insert(id, content.into());
    h.commit(next).unwrap();
}
fn begin(shared: &Shared, terminal: &str, id: &str) -> io::Result<Reply> {
    let taking = Taking {
        id: id.into(),
        from: "old".into(),
        agent: Agent::Codex,
        text: "交接单",
        terminal: terminal.into(),
    };
    take(shared, taking, place)
}
fn office(shared: &Shared) -> String {
    match lock(shared).unwrap().workspace.manager() {
        Manager::Up { terminal, .. } => terminal.id.clone(),
        other => panic!("{other:?}"),
    }
}
fn tabs(shared: &Shared) -> Vec<String> {
    let h = lock(shared).unwrap();
    let own = h.workspace.tabs.iter().filter(|t| t.space == MANAGER_SPACE);
    own.map(|t| t.id.clone()).collect()
}
fn receipt(shared: &Shared, tasks: &[&str], by: &str) -> Result<String, String> {
    let tasks: Vec<_> = tasks.iter().map(|t| (*t).to_owned()).collect();
    match accept(shared, "h1", &tasks, Some(by)) {
        Ok(Reply::Text(text)) => Ok(text),
        Ok(other) => panic!("{other:?}"),
        Err(e) => Err(e.to_string()),
    }
}

#[test]
fn the_old_one_stays_until_a_full_receipt_and_then_all_of_it_moves() {
    let (shared, root) = changing();
    assert_eq!(office(&shared), "old");
    assert_eq!(tabs(&shared), ["tab-old", "tab-new"]);
    let folder = lock(&shared)
        .unwrap()
        .workspace
        .manager_folder()
        .unwrap()
        .to_owned();
    {
        let mut h = lock(&shared).unwrap();
        h.report_back.tell_manager("攒下的".into());
        let mut next = h.workspace.clone();
        next.scheduled.get_or_insert_default().insert(
            "s-old".into(),
            serde_json::from_value(serde_json::json!({
                "work": {"Continue": {"session": "s-old", "terminal": "old", "turn": "k"}},
                "armed": 1, "due": 99_999_999_999u64,
                "step": {"Waiting": {"hold": null, "again": 0, "tried": null}},
            }))
            .unwrap(),
        );
        h.commit(next).unwrap();
    }
    let said = receipt(&shared, &["aaaa", "bbbb2222"], "new").unwrap();
    assert!(
        said.contains("你在位了") && said.contains("1 份汇报"),
        "{said}"
    );
    assert_eq!(
        (office(&shared), tabs(&shared)),
        ("new".into(), vec!["tab-new".to_owned()])
    );
    let w = lock(&shared).unwrap().workspace.clone();
    assert!(w.handover().is_none());
    assert!(
        w.scheduled_for("s-old").is_none(),
        "it would go on as a second one"
    );
    assert_eq!(w.manager_folder(), Some(folder.as_str()));
    // The receipt's reply was lost: handing it in again is no new handover.
    assert!(receipt(&shared, &["aaaa"], "new")
        .unwrap()
        .contains("已经在位"));
    gone(shared, root);
}

#[test]
fn a_receipt_that_leaves_some_out_is_sent_back_once_and_then_stops() {
    let (shared, root) = changing();
    // A todo that is not there is a slip of the pen, not a wrong receipt.
    assert!(receipt(&shared, &["cccc"], "new")
        .unwrap_err()
        .contains("cccc"));
    let once = receipt(&shared, &["aaaa1111"], "new").unwrap_err();
    assert!(
        once.contains("待办 bbbb2222（bbbb2222）") && once.contains("再核对一次"),
        "{once}"
    );
    let stand = |shared: &Shared| {
        let h = lock(shared).unwrap();
        h.workspace.handover().unwrap().stand(&h.workspace, now())
    };
    assert_eq!(
        stand(&shared),
        HandoverStand::Again(vec!["bbbb2222".into()])
    );
    let twice = receipt(&shared, &[], "new").unwrap_err();
    assert!(twice.contains("停下来"), "{twice}");
    assert!(matches!(stand(&shared), HandoverStand::Wrong(left) if left.len() == 2));
    assert_eq!(office(&shared), "old");
    // The user told it to look once more, and now it fits.
    receipt(&shared, &["aaaa1111", "bbbb2222"], "new").unwrap();
    assert_eq!(office(&shared), "new");
    gone(shared, root);
}

#[test]
fn only_the_one_taking_over_hands_in_a_receipt_and_only_its_own() {
    let (shared, root) = changing();
    let all = ["aaaa1111", "bbbb2222"];
    assert!(receipt(&shared, &all, "old").is_err());
    assert!(accept(&shared, "h1", &[], None).is_err());
    let other = accept(&shared, "h2", &all.map(String::from), Some("new"));
    assert!(other.unwrap_err().to_string().contains("编号不对"));
    assert_eq!(office(&shared), "old");
    gone(shared, root);
}

#[test]
fn a_second_change_waits_for_the_first_and_a_resend_starts_no_second() {
    let (shared, root) = changing();
    let second = begin(&shared, "third", "h2").unwrap_err().to_string();
    assert!(second.contains("正在换成 Codex"), "{second}");
    begin(&shared, "new", "h1").unwrap();
    // The way an older window replaces it, and the way a page resumes it.
    let first = First {
        agent: Some(Agent::Claude),
        told: None,
    };
    let old_way = start_with(&shared, first, "x".into(), Some("old".into()), place);
    assert!(old_way.is_err());
    assert_eq!(tabs(&shared), ["tab-old", "tab-new"]);
    gone(shared, root);
}

#[test]
fn one_that_cannot_start_leaves_nothing_behind() {
    let (shared, root) = running();
    let taking = |from: &str| Taking {
        id: "h1".into(),
        from: from.into(),
        agent: Agent::Codex,
        text: "交接单",
        terminal: "new".into(),
    };
    let failed = take(&shared, taking("old"), |shared, _| {
        let h = lock(shared).unwrap();
        // No moment in which the newest tab could be taken for 总管.
        assert!(h.workspace.takes_over("new"));
        Err(io::Error::other("no such command"))
    });
    assert!(failed.is_err());
    assert_eq!(lock(&shared).unwrap().workspace.handover(), None);
    assert_eq!((office(&shared), tabs(&shared).len()), ("old".into(), 1));
    // The conversation the user looked at was replaced meanwhile.
    assert!(take(&shared, taking("earlier"), place).is_err());
    gone(shared, root);
}

#[test]
fn not_changing_ends_the_new_one_and_it_is_never_gone_on_with() {
    let (shared, root) = changing();
    cancel(&shared, "another").unwrap();
    assert_eq!(
        tabs(&shared).len(),
        2,
        "an old button does not end this one"
    );
    cancel(&shared, "h1").unwrap();
    assert_eq!((office(&shared), tabs(&shared).len()), ("old".into(), 1));
    let w = lock(&shared).unwrap().workspace.clone();
    assert!(w.handover().is_none());
    assert_eq!(w.manager_desk.unwrap().passed_over, ["s-new"]);
    let late = receipt(&shared, &["aaaa1111", "bbbb2222"], "new").unwrap_err();
    assert!(late.contains("停下来"), "{late}");
    cancel(&shared, "h1").unwrap();
    gone(shared, root);
}

#[test]
fn the_user_can_wait_longer_or_let_it_in_as_it_is() {
    let (shared, root) = running();
    begin(&shared, "new", "h1").unwrap();
    // It sits at its login: nobody would be there to do the work.
    assert!(force(&shared, "h1").is_err());
    assert_eq!(office(&shared), "old");
    talks(&shared, "new", Agent::Codex);
    change(&shared, "h1", |h| h.until = 1).unwrap();
    let until = |shared: &Shared| lock(shared).unwrap().workspace.handover().unwrap().until;
    assert_eq!(until(&shared), 1);
    dispatch(&shared, DeskAsk::Wait { id: "h1".into() }).unwrap();
    assert!(until(&shared) > now());
    receipt(&shared, &["aaaa1111"], "new").unwrap_err();
    force(&shared, "h1").unwrap();
    assert_eq!((office(&shared), tabs(&shared).len()), ("new".into(), 1));
    let told = lock(&shared).unwrap().report_back.for_manager();
    assert_eq!(told, 1, "it hears that it is in office");
    assert!(force(&shared, "h1").is_err());
    gone(shared, root);
}

/// `child` asks something; 总管 in `old` knows what the user decided.
fn asking() -> (Shared, std::path::PathBuf) {
    let (shared, root) = running();
    let mut h = lock(&shared).unwrap();
    let mut next = h.workspace.clone();
    let mut terminal = crate::host::scheduled::tests::terminal_row("child");
    terminal.state = ProcessState::Running;
    next.terminals.push(terminal);
    let s = crate::host::tests::session("s-child", 1_000, Some("child"), true);
    next.agent_sessions.push(s.into());
    let content = Content {
        interactive: true,
        turn: Turn::Waiting,
        waiting: "覆盖 config.toml 吗？".into(),
        waiting_episode: 1,
        ..Default::default()
    };
    next.content.insert("s-child".into(), content.into());
    h.commit(next).unwrap();
    drop(h);
    (shared, root)
}
fn wants(shared: &Shared, by: &str, text: &str) -> io::Result<Reply> {
    ask_answer(shared, by, ("child", "s-child"), text.into(), |_, _, _| {
        Ok(None)
    })
}
fn waiting(shared: &Shared) -> Vec<(String, String)> {
    let h = lock(shared).unwrap();
    let all = h.workspace.manager_answers();
    all.map(|a| (a.id.clone(), a.text.clone())).collect()
}

#[test]
fn an_answer_for_the_user_is_typed_once_and_only_when_they_agree() {
    let (shared, root) = asking();
    wants(&shared, "old", "不覆盖").unwrap();
    wants(&shared, "old", "覆盖").unwrap();
    let asks = waiting(&shared);
    assert_eq!(asks.len(), 1, "one question, asked of the user once");
    assert_eq!(asks[0].1, "覆盖");
    let id = asks[0].0.clone();
    // Its input had half-typed words: nothing went in, so it still waits for the click.
    let busy = answer(&shared, &id, true, |_, _| {
        Err(client::not_typed(io::Error::other("draft")))
    });
    assert!(busy.is_err());
    assert_eq!(waiting(&shared).len(), 1);
    let mut typed = vec![];
    answer(&shared, &id, true, |_, ask| {
        typed.push((ask.terminal.clone(), ask.text.clone()));
        Ok(())
    })
    .unwrap();
    assert_eq!(typed, [("child".to_owned(), "覆盖".to_owned())]);
    let again = answer(&shared, &id, true, |_, _| panic!("twice"));
    assert!(again.is_err());
    assert_eq!(lock(&shared).unwrap().report_back.for_manager(), 1);
    gone(shared, root);
}

/// Claude asks with a menu, which takes no words: 总管's answer was refused twice (2026-12-30).
#[test]
fn an_answer_that_is_an_option_is_picked_not_typed() {
    let (shared, root) = asking();
    let asked = ask_answer(
        &shared,
        "old",
        ("child", "s-child"),
        "1".into(),
        |_, _, said| {
            assert_eq!(said, "1");
            Ok(Some(("1".into(), "向下取整".into())))
        },
    );
    asked.unwrap();
    let (id, text) = waiting(&shared)[0].clone();
    assert_eq!(
        text, "向下取整",
        "the user reads the option, not its number"
    );
    answer(&shared, &id, true, |_, ask| {
        assert_eq!(ask.option.as_deref(), Some("1"));
        Ok(())
    })
    .unwrap();
    gone(shared, root);
}

#[test]
fn a_refused_answer_is_not_typed_and_the_manager_hears_so() {
    let (shared, root) = asking();
    wants(&shared, "old", "覆盖").unwrap();
    let id = waiting(&shared)[0].0.clone();
    answer(&shared, &id, false, |_, _| panic!("typed")).unwrap();
    assert!(waiting(&shared).is_empty());
    assert_eq!(lock(&shared).unwrap().report_back.for_manager(), 1);
    gone(shared, root);
}

#[test]
fn only_the_manager_asks_and_only_about_a_question_that_stands() {
    let (shared, root) = asking();
    assert!(wants(&shared, "child", "覆盖").is_err());
    begin(&shared, "new", "h1").unwrap();
    assert!(wants(&shared, "new", "覆盖").is_err(), "it only reads");
    // An approval on the screen takes no words, and the user is not asked about it.
    let approval = ask_answer(
        &shared,
        "old",
        ("child", "s-child"),
        "是".into(),
        |_, _, _| Err(io::Error::other("approval")),
    );
    assert!(approval.is_err() && waiting(&shared).is_empty());
    wants(&shared, "old", "覆盖").unwrap();
    let id = waiting(&shared)[0].0.clone();
    {
        let mut h = lock(&shared).unwrap();
        let mut next = h.workspace.clone();
        Arc::make_mut(next.content.get_mut("s-child").unwrap()).begin_wait();
        h.commit(next).unwrap();
    }
    let late = answer(&shared, &id, true, |_, _| panic!("the next question"));
    assert!(late.is_err());
    gone(shared, root);
}

#[test]
fn the_sheet_is_read_from_the_one_the_user_sees() {
    let (shared, root) = running();
    let Reply::Text(text) = read(&shared, "h1", Some("old"), Agent::Codex).unwrap() else {
        panic!("text")
    };
    assert!(
        text.contains("用户要换") && text.contains("待办 aaaa1111"),
        "{text}"
    );
    assert!(text.contains("accept h1 --tasks "));
    let Reply::Text(same) = read(&shared, "h1", Some("old"), Agent::Claude).unwrap() else {
        panic!("text")
    };
    assert!(same.contains("用户要开新对话"), "{same}");
    assert!(read(&shared, "h1", None, Agent::Codex).is_err());
    assert!(read(&shared, "h1", Some("other"), Agent::Codex).is_err());
    begin(&shared, "new", "h1").unwrap();
    assert!(read(&shared, "h2", Some("old"), Agent::Codex).is_err());
    gone(shared, root);
}
