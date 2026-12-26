//! The desktop saves the to-do first, then submits its original pane targets.
use super::*;
use crate::review_complete::{fixture, report};

fn linked() -> Host {
    let h = fixture();
    edit_task(&h, "task");
    let session = h.workspace().current_agent("first").unwrap().id.clone();
    h.call(Request::Edit {
        request: None,
        edit: Edit::AssignTask {
            id: session,
            task: Some("task".into()),
        },
    })
    .unwrap();
    h
}

fn complete(h: &Host) -> (Request, Request) {
    let w = h.workspace();
    let run = w.agent_run("first").unwrap();
    let save = Request::DecideOutcome {
        request: Some(RequestId::fresh()),
        version: w.task_outcome_version("task").unwrap(),
        edit: Edit::SetTaskOutcome {
            id: "task".into(),
            seen: Some(Outcome::Open),
            outcome: Outcome::Completed,
        },
    };
    let Reply::OutcomeApplied {
        version: Some(version),
        current: Some(Outcome::Completed),
    } = h.call(save.clone()).unwrap()
    else {
        panic!("the to-do decision must own a current completion")
    };
    let close = Request::Edit {
        request: Some(RequestId::fresh()),
        edit: Edit::CloseTaskPane {
            task: "task".into(),
            task_version: version,
            version: w.session_outcome_version(&run.session).unwrap(),
            turn: w.current_turn(&run.session).unwrap().into(),
            input: w.review_input(&run.session).unwrap(),
            failed_at: None,
            run,
        },
    };
    (save, close)
}

#[test]
fn only_the_current_todo_completion_can_close_the_linked_pane() {
    let h = linked();
    let (save, close) = complete(&h);
    assert!(h.workspace().terminal_tab("first").is_some());
    h.call(Request::Edit {
        request: None,
        edit: Edit::SetTaskOutcome {
            id: "task".into(),
            seen: Some(Outcome::Completed),
            outcome: Outcome::Open,
        },
    })
    .unwrap();
    let (_, latest) = complete(&h);
    assert!(matches!(
        h.call(save).unwrap(),
        Reply::OutcomeApplied { current: None, .. }
    ));
    assert!(h.call(close).is_err());
    assert!(h.workspace().terminal_tab("first").is_some());
    h.call(latest.clone()).unwrap();
    h.call(latest).unwrap();
    assert!(h.workspace().terminal_tab("first").is_none());
}

#[test]
fn new_input_after_todo_completion_keeps_the_original_pane_and_task_decision() {
    let h = linked();
    let (_, close) = complete(&h);
    report(&h, "slow");
    assert_eq!(wait_file(&h.root.join("started")).trim(), "ready");
    assert!(h.call(close).is_err());
    let w = h.workspace();
    assert!(w.terminal_tab("first").is_some());
    let s = w.current_agent("first").unwrap();
    assert_eq!(w.current_turn(&s.id), Some("one"));
    assert_eq!(s.outcome, Outcome::Open);
    assert_eq!(w.task_outcomes["task"], Outcome::Completed);
}
