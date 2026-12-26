//! A real isolated PTY. The todo's completion owns no more than the original
//! idle pane, and it does not complete the conversation on its own behalf.
use super::*;

fn setup() -> (Host, Edit, i32) {
    let h = review_complete::fixture();
    let id = h.workspace().current_agent("first").unwrap().id.clone();
    h.call(Request::Edit {
        request: Some(RequestId::fresh()),
        edit: Edit::SaveSessionTask {
            session: id.clone(),
            task: Task {
                id: "work".into(),
                space: "s".into(),
                title: "Work".into(),
                description: String::new(),
                acceptance: vec![],
                agent: Agent::Codex,
            },
        },
    })
    .unwrap();
    let w = h.workspace();
    let pid = wait_file(&h.root.join("first.pid")).trim().parse().unwrap();
    let finish = Request::DecideOutcome {
        request: Some(RequestId::fresh()),
        version: w.task_outcome_version("work").unwrap(),
        edit: Edit::CompleteLinkedTodo {
            id: "work".into(),
            session: id.clone(),
            seen: Outcome::Open,
        },
    };
    let Reply::OutcomeApplied {
        version: Some(task_version),
        current: Some(Outcome::Completed),
    } = h.call(finish).unwrap()
    else {
        panic!("missing completion receipt")
    };
    assert!(running::running(pid));
    let close = Edit::CloseTaskPane {
        task: "work".into(),
        task_version,
        run: w.agent_run("first").unwrap(),
        input: w.review_input(&id).unwrap(),
        turn: w.current_turn(&id).unwrap().to_owned(),
        failed_at: None,
        version: w.session_outcome_version(&id).unwrap(),
    };
    (h, close, pid)
}

#[test]
fn todo_receipt_closes_the_original_pty_only_once() {
    let (h, close, pid) = setup();
    let close = Request::Edit {
        request: Some(RequestId::fresh()),
        edit: close,
    };
    h.call(close.clone()).unwrap();
    h.call(close).unwrap();
    assert!(h.workspace().terminal_tab("first").is_none());
    assert!(!running::running(pid));
}

#[test]
fn reopening_the_todo_keeps_the_original_process() {
    let (h, close, pid) = setup();
    for outcome in [Outcome::Open, Outcome::Completed] {
        h.call(Request::Edit {
            request: Some(RequestId::fresh()),
            edit: Edit::SetTaskOutcome {
                id: "work".into(),
                outcome,
                seen: None,
            },
        })
        .unwrap();
        assert!(h
            .call(Request::Edit {
                request: Some(RequestId::fresh()),
                edit: close.clone(),
            })
            .is_err());
        let w = h.workspace();
        assert!(w.terminal_tab("first").is_some());
        assert_eq!(w.current_agent("first").unwrap().outcome, Outcome::Open);
        assert!(running::running(pid));
    }
}
