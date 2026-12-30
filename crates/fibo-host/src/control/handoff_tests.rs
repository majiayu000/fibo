use super::*;
use fibo_core::layout::Layout;

fn changing() -> Workspace {
    let mut w = fibo_core::sample::every_state();
    w.spaces.push(Space {
        id: MANAGER_SPACE.into(),
        name: "总管".into(),
        cwd: "/r/manager".into(),
    });
    for id in ["old", "new"] {
        w.tabs.push(Tab {
            id: format!("tab-{id}"),
            space: MANAGER_SPACE.into(),
            default_task: None,
            title: String::new(),
            layout: Some(Layout::Leaf(id.into())),
        });
    }
    w.manager_desk = Some(ManagerDesk {
        handover: Some(Handover {
            id: "3f2a9c".into(),
            from: "old".into(),
            to: "new".into(),
            agent: fibo_core::agent::Agent::Codex,
            at: 1,
            until: 2,
            left_out: vec![],
            tries: 0,
        }),
        ..Default::default()
    });
    w
}

#[test]
fn one_that_takes_over_looks_and_changes_nothing() {
    let w = changing();
    let refused = not_yet(&w, Some("new")).unwrap_err().to_string();
    assert!(refused.contains("fibo handoff accept 3f2a9c"), "{refused}");
    assert!(not_yet(&w, Some("old")).is_ok() && not_yet(&w, None).is_ok());
    for (name, first) in [
        ("run", Some("codex")),
        ("prompt", Some("t")),
        ("send", Some("t")),
        ("key", Some("t")),
        ("close", Some("t")),
        ("split", Some("t")),
        ("step", Some("set")),
        ("step", Some("remove")),
        ("todo", Some("add")),
        ("todo", Some("note")),
    ] {
        assert!(acts(name, first), "{name} {first:?}");
    }
    for (name, first) in [
        ("step", Some("list")),
        ("todo", Some("list")),
        ("list", None),
        ("read", Some("t")),
        ("spaces", None),
        ("handoff", Some("accept")),
    ] {
        assert!(!acts(name, first), "{name} {first:?}");
    }
    // A command added later is looked at here, one way or the other.
    let known = [
        "list", "read", "send", "prompt", "key", "wait", "explain", "events", "split", "run",
        "close", "spaces", "todo", "step", "handoff", "backup",
    ];
    assert_eq!(DRIVES, known);
}
