//! The phone's 待办 tab through `fibo remote --stdio`: every todo you have not closed with
//! its state, your words and the progress so far; noting one down, closing and reopening it;
//! and starting its Agent in its space.
#[path = "remote_v2/common.rs"]
mod common;
use common::*;
use fibo_core::{agent::Agent, model::*, protocol::*};
use serde_json::json;

fn task(id: &str, space: &str, title: &str) -> Task {
    Task {
        id: id.into(),
        space: space.into(),
        title: title.into(),
        description: String::new(),
        acceptance: vec![],
        agent: Agent::Codex,
    }
}
fn edit(h: &Host, edit: Edit) {
    h.call(Request::Edit {
        request: None,
        edit,
    })
    .unwrap();
}

/// Not only those nobody started: the tab is every todo you have not closed. An older phone
/// reads the first four fields as before.
#[test]
fn list_carries_every_unfinished_todo_with_its_state_words_and_progress() {
    let h = Host::start();
    let mut first = task("t1", "s", "写周报");
    first.description = "  这周的，发群里  ".into();
    first.acceptance = vec![AcceptanceCriterion {
        id: "c".into(),
        description: "群里有人回".into(),
        evidence: vec![],
    }];
    for t in [first, task("t2", "s", "已经放弃的")] {
        edit(&h, Edit::AddTask(t));
    }
    edit(
        &h,
        Edit::AddTaskNote {
            task: "t1".into(),
            session: None,
            text: "初稿写好了".into(),
            done: false,
        },
    );
    edit(
        &h,
        Edit::SetTaskOutcome {
            id: "t2".into(),
            outcome: Outcome::Abandoned,
            seen: None,
        },
    );
    let mut view = Remote::open(&h, Some("view"), &[]);
    let list = view.ok(json!({ "op": "list" }));
    let todos = list["todos"].as_array().unwrap();
    assert_eq!(todos.len(), 1, "{list}");
    let t = &todos[0];
    assert_eq!(
        (&t["id"], &t["space"], &t["title"], &t["agent"]),
        (&json!("t1"), &json!("s"), &json!("写周报"), &json!("codex"))
    );
    // No session runs it but it has progress: 有进展, not 未开始.
    assert_eq!(t["state"], "noted");
    assert!(t.get("outcome_seen").is_none());
    assert!(t.get("outcome_version").is_none());
    for role in ["view", "answer"] {
        let mut lesser = Remote::open(&h, Some(role), &[]);
        let cards = lesser.ok(json!({ "op": "cards" }));
        assert!(cards["todos"][0].get("outcome_seen").is_none());
        assert!(cards["todos"][0].get("outcome_version").is_none());
    }
    assert_eq!(
        t["state_label"],
        fibo_core::status::TaskState::Noted.label()
    );
    assert_eq!(t["said"], "这周的，发群里");
    assert_eq!(t["acceptance"], json!(["群里有人回"]));
    assert_eq!(t["notes"][0]["text"], "初稿写好了");
    assert!(t["terminal"].is_null());
}

/// Closing is yours, and a phone is your hand: done takes it off the tab, open brings it
/// back (the undo). A phone that only watches may not.
#[test]
fn a_phone_notes_closes_and_reopens_a_todo_and_only_with_full_control() {
    let h = Host::start();
    let dir = scratch(&h, "proj");
    edit(
        &h,
        Edit::AddSpace(Space {
            id: "p".into(),
            name: "proj".into(),
            cwd: dir.to_string_lossy().into_owned(),
        }),
    );
    let mut view = Remote::open(&h, Some("view"), &[]);
    assert!(!view.ops().iter().any(|o| o.starts_with("todo")));
    view.error(json!({ "op": "todoadd", "title": "x", "space": "p" }));

    let mut r = Remote::open(&h, None, &[]);
    assert!(r.ops().contains(&"todoadd".to_owned()) && r.ops().contains(&"todooutcome".to_owned()));
    r.error(json!({ "op": "todoadd", "title": "  ", "space": "p" }));
    r.error(json!({ "op": "todoadd", "title": "x", "space": "nowhere" }));
    let add = json!({ "op": "todoadd", "title": " 修键盘 ", "said": "输入法挡住了", "space": "p", "request": "a1" });
    r.ok(add.clone());
    let mut other = add.clone();
    other["said"] = json!("另一条说明");
    assert!(r.error(other).contains("请求号"));
    r.ok(add);
    let w = h.workspace();
    assert_eq!(w.tasks.len(), 1, "a resend adds it once");
    let id = w.tasks[0].id.clone();
    assert_eq!(
        (
            w.tasks[0].title.as_str(),
            w.tasks[0].description.as_str(),
            w.tasks[0].space.as_str()
        ),
        ("修键盘", "输入法挡住了", "p")
    );

    let listed = |r: &mut Remote| r.ok(json!({ "op": "list" }))["todos"].clone();
    assert_eq!(listed(&mut r).as_array().unwrap().len(), 1);
    let row = &listed(&mut r)[0];
    let version = row["outcome_version"].clone();
    assert!(version.is_string());
    assert_eq!(row["outcome_seen"], "Open");
    let set = |seen: serde_json::Value,
               outcome: serde_json::Value,
               version: &serde_json::Value,
               request: &str| {
        json!({ "op": "todooutcome", "task": id, "next_outcome": outcome, "seen": seen, "version": version, "request": request })
    };
    let open = json!("Open");
    let done = json!("Completed");
    let close = set(open.clone(), done.clone(), &version, "done");
    let desktop = |outcome| {
        edit(
            &h,
            Edit::SetTaskOutcome {
                id: id.clone(),
                outcome,
                seen: None,
            },
        )
    };
    let current = || {
        h.workspace()
            .task_outcomes
            .get(&id)
            .cloned()
            .unwrap_or_default()
    };
    let current_version = || json!(h.workspace().task_outcome_version(&id).unwrap());

    let legacy = json!({ "op": "todooutcome", "task": id, "outcome": "Completed", "seen": "Open", "request": "old-phone" });
    assert!(r.error(legacy).contains("协议不一致"));
    assert_eq!(
        current(),
        Outcome::Open,
        "a phone without a decision proof cannot close a todo"
    );
    let receipt = r.ok(close.clone());
    assert!(r
        .error(set(open.clone(), json!("Abandoned"), &version, "done"))
        .contains("请求号"));
    let mut another = close.clone();
    another["version"] = json!("another");
    assert!(r.error(another).contains("请求号"));
    assert!(receipt["version"].is_string());
    assert_eq!(current(), Outcome::Completed);
    assert_eq!(listed(&mut r), json!([]));

    desktop(Outcome::Open);
    desktop(Outcome::Completed);
    assert_eq!(r.ok(close.clone()), receipt);
    assert_ne!(current_version(), receipt["version"]);
    let old_undo = set(
        done.clone(),
        open.clone(),
        &receipt["version"],
        "undo-first-done",
    );
    assert!(r.error(old_undo).contains("结局已变"));
    assert_eq!(
        current(),
        Outcome::Completed,
        "the newer desktop decision remains"
    );
    assert!(r.ok(set(
        done.clone(),
        done.clone(),
        &current_version(),
        "same-value"
    ))["version"]
        .is_null());

    desktop(Outcome::Open);
    let close_again = set(open.clone(), done.clone(), &current_version(), "done-again");
    let receipt_again = r.ok(close_again);
    edit(
        &h,
        Edit::AddTaskNote {
            task: id.clone(),
            session: None,
            text: "New note in the same todo".into(),
            done: false,
        },
    );
    let undo = set(
        done.clone(),
        open.clone(),
        &receipt_again["version"],
        "undo",
    );
    let reopened = r.ok(undo.clone());
    assert_eq!(current(), Outcome::Open);
    assert_eq!(r.ok(close), receipt);
    assert_eq!(
        current(),
        Outcome::Open,
        "a retried completion does not undo the reopen"
    );

    desktop(Outcome::Abandoned);
    assert_eq!(r.ok(undo), reopened);
    assert_eq!(
        current(),
        Outcome::Abandoned,
        "a retried undo preserves the desktop decision"
    );
    assert!(r
        .error(set(
            open.clone(),
            done.clone(),
            &reopened["version"],
            "stale"
        ))
        .contains("结局已变"));
    assert_eq!(current(), Outcome::Abandoned);
    let reminder = Outcome::Deferred {
        reason: "check later".into(),
        until: fibo_core::time::now() + 3600,
    };
    desktop(reminder.clone());
    assert_eq!(
        listed(&mut r),
        json!([]),
        "a sleeping todo is absent from the board"
    );
    let exact = json!(reminder);
    let receipt = r.ok(set(
        exact.clone(),
        done.clone(),
        &current_version(),
        "done-deferred",
    ));
    r.ok(set(done, exact, &receipt["version"], "undo-deferred"));
    assert_eq!(current(), reminder, "undo restores a deferred todo exactly");
    r.error(json!({ "op": "todooutcome", "task": "gone", "next_outcome": "Completed", "seen": "Open", "version": version }));
}

#[test]
fn a_created_todo_replays_its_receipt_after_its_space_is_removed() {
    let h = Host::start();
    let dir = scratch(&h, "removed-space");
    edit(
        &h,
        Edit::AddSpace(Space {
            id: "removed".into(),
            name: "Completed project".into(),
            cwd: dir.to_string_lossy().into_owned(),
        }),
    );
    let mut first = Remote::open(&h, None, &[]);
    let add = json!({
        "op": "todoadd",
        "title": "Check the result",
        "space": "removed",
        "request": "record-before-removal",
    });
    let receipt = first.ok(add.clone());
    let task = h.workspace().tasks[0].id.clone();
    drop(first);

    edit(
        &h,
        Edit::SetTaskOutcome {
            id: task,
            outcome: Outcome::Completed,
            seen: None,
        },
    );
    edit(
        &h,
        Edit::RemoveSpace {
            id: "removed".into(),
        },
    );
    let removed = h.workspace();
    assert!(!removed.spaces.iter().any(|s| s.id == "removed"));

    let mut reconnected = Remote::open(&h, None, &[]);
    assert_eq!(reconnected.ok(add.clone()), receipt);
    let mut fresh = add;
    fresh["request"] = json!("record-after-removal");
    reconnected.error(fresh);

    let after = h.workspace();
    assert!(!after.spaces.iter().any(|s| s.id == "removed"));
    let ids = |w: &Workspace| {
        w.tasks
            .iter()
            .map(|task| task.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&after), ids(&removed));
    assert_eq!(after.task_outcomes, removed.task_outcomes);
}

/// 接着做 with nothing working on it: its Agent in a new tab of its space, the tab working
/// for the todo so the conversation that starts there counts for it.
#[test]
fn open_with_a_todo_starts_it_in_its_space_for_that_todo() {
    let h = Host::start();
    let first = scratch(&h, "first");
    let dir = scratch(&h, "proj");
    for (id, cwd) in [("a-first", &first), ("p", &dir)] {
        edit(
            &h,
            Edit::AddSpace(Space {
                id: id.into(),
                name: id.into(),
                cwd: cwd.to_string_lossy().into_owned(),
            }),
        );
    }
    edit(&h, Edit::AddTask(task("t1", "p", "修键盘")));
    let mut r = Remote::open(&h, None, &[]);
    r.error(json!({ "op": "open", "task": "gone", "request": "o0" }));
    let opened = r.ok(json!({ "op": "open", "task": "t1", "request": "o1" }));
    let terminal = opened["terminal"].as_str().unwrap();
    let w = h.workspace();
    assert_eq!(w.terminal_home(terminal), Some("p"));
    assert_eq!(
        w.terminal_tab(terminal)
            .and_then(|t| t.default_task.as_deref()),
        Some("t1")
    );
    // Separate to-dos for placement: overlapping starts for one to-do are refused.
    edit(&h, Edit::AddTask(task("t2", "p", "第二个待办")));
    edit(&h, Edit::AddTask(task("t3", "p", "第三个待办")));
    // A folder from elsewhere does not move it out of its space; a space picked by hand does.
    let elsewhere = r
        .ok(json!({ "op": "open", "task": "t2", "cwd": first.to_string_lossy(), "request": "o2" }));
    let elsewhere = elsewhere["terminal"].as_str().unwrap();
    assert_eq!(h.workspace().terminal_home(elsewhere), Some("p"));
    let picked = r.ok(json!({ "op": "open", "task": "t3", "space": "a-first", "request": "o3" }));
    let picked = picked["terminal"].as_str().unwrap();
    assert_eq!(h.workspace().terminal_home(picked), Some("a-first"));
}
