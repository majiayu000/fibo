//! A pane split into a to-do's tab is not the to-do's unless started for it.
use super::*;
use crate::agent::Agent;

fn terminal(id: &str) -> Terminal {
    Terminal {
        id: id.into(),
        space: "s".into(),
        argv: vec!["/bin/sh".into()],
        cwd: "/tmp/s".into(),
        pid: Some(42),
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    }
}

fn agent(id: &str, terminal: &str) -> AgentSession {
    AgentSession {
        id: id.into(),
        runtime: Agent::Codex,
        cli_session_id: id.into(),
        terminal: Some(terminal.into()),
        current: true,
        task: None,
        outcome: Outcome::Open,
        updated: 1,
        cwd: "/tmp/s".into(),
        transcript: format!("/logs/{id}.jsonl"),
        binding: None,
        name: String::new(),
    }
}

fn split(w: &mut Workspace, terminal: &str) {
    w.edit(Edit::SplitPane {
        target: "first".into(),
        terminal: terminal.into(),
        axis: crate::layout::Axis::Right,
        before: false,
        share: 5000,
        forced: true,
    })
    .unwrap();
}

fn todo_tab() -> Workspace {
    let mut w = Workspace::default();
    w.spaces.push(Space {
        id: "s".into(),
        name: "s".into(),
        cwd: "/tmp/s".into(),
    });
    w.tasks.push(Task {
        id: "t".into(),
        space: "s".into(),
        title: "搜索工具".into(),
        description: String::new(),
        acceptance: vec![],
        agent: Agent::Codex,
    });
    w.tasks.push(Task {
        id: "b".into(),
        title: "second".into(),
        ..w.tasks[0].clone()
    });
    for id in ["first", "other", "again", "relaunch"] {
        w.terminals.push(terminal(id));
    }
    w.edit(Edit::CreateTab {
        tab: Tab {
            id: "tab".into(),
            space: "s".into(),
            default_task: Some("t".into()),
            title: String::new(),
            layout: Some(crate::layout::Layout::Leaf("first".into())),
        },
    })
    .unwrap();
    w
}

fn pending(w: &mut Workspace, terminal: &str, task: Option<&str>) {
    w.edit(Edit::SetPendingTask {
        terminal: terminal.into(),
        task: task.map(str::to_owned),
    })
    .unwrap();
}

/// Conversations about a test-environment issue and a gateway error, split into the
/// 「搜索工具」 tab, were counted as that to-do's and named by it.
#[test]
fn a_split_takes_the_tabs_todo_only_when_started_for_it() {
    let mut w = todo_tab();
    // The pane the tab was opened with is the to-do's.
    w.observe_agent(agent("in-first", "first")).unwrap();
    // A split is other work.
    split(&mut w, "other");
    w.observe_agent(agent("in-other", "other")).unwrap();
    // 「再开一个」 for the to-do says so before the pane is placed.
    pending(&mut w, "again", Some("t"));
    split(&mut w, "again");
    w.observe_agent(agent("in-again", "again")).unwrap();
    let task = |id: &str| {
        (w.agent_sessions.iter())
            .find(|s| s.id == id)
            .and_then(|s| s.task.clone())
    };
    assert_eq!(task("in-first").as_deref(), Some("t"));
    assert_eq!(task("in-other"), None);
    assert_eq!(task("in-again").as_deref(), Some("t"));
    // A split into a tab of no to-do leaves nothing behind.
    w.tabs[0].default_task = None;
    split(&mut w, "relaunch");
    assert!(!w.pending_tasks.contains_key("relaunch"));
}

#[test]
fn either_lookup_follows_the_explicit_todo_until_first_binding() {
    let mut w = todo_tab();
    pending(&mut w, "first", Some("b"));
    assert_eq!(w.terminal_task("first").unwrap().id, "b");
    assert!(w.task_terminal("t").is_none());
    assert_eq!(w.task_terminal("b").unwrap().id, "first");

    w.observe_agent(agent("one", "first")).unwrap();
    pending(&mut w, "first", Some("t"));
    assert_eq!(w.terminal_task("first").unwrap().id, "b");
    assert!(w.task_terminal("t").is_none());
    assert_eq!(w.task_terminal("b").unwrap().id, "first");

    w.observe_agent(agent("two", "first")).unwrap();
    assert_eq!(w.terminal_task("first").unwrap().id, "t");
    assert!(w.task_terminal("b").is_none());
    assert_eq!(w.task_terminal("t").unwrap().id, "first");
    let previous = &w.agent_sessions[0];
    assert_eq!(w.pane_task("first", Some(previous)).unwrap().id, "b");
}

#[test]
fn an_unlinked_conversation_does_not_borrow_the_next_todo() {
    let mut w = todo_tab();
    pending(&mut w, "first", None);
    assert!(w.terminal_task("first").is_none());
    assert!(w.task_terminal("t").is_none());
    w.observe_agent(agent("one", "first")).unwrap();
    pending(&mut w, "first", Some("t"));
    assert!(w.terminal_task("first").is_none());
    assert!(w.task_terminal("t").is_none());
    w.observe_agent(agent("two", "first")).unwrap();
    assert_eq!(w.task_terminal("t").unwrap().id, "first");
    assert!(w.pane_task("first", Some(&w.agent_sessions[0])).is_none());
}

#[test]
fn a_closed_override_does_not_restore_the_default() {
    let mut w = todo_tab();
    pending(&mut w, "first", Some("b"));
    w.edit(Edit::SetTaskOutcome {
        id: "b".into(),
        outcome: Outcome::Completed,
        seen: None,
    })
    .unwrap();
    assert!(w.terminal_task("first").is_none());
    assert!(w.task_terminal("b").is_none());
    assert!(w.task_terminal("t").is_none());
    w.observe_agent(agent("one", "first")).unwrap();
    assert!(w.current_agent("first").unwrap().task.is_none());
}

#[test]
fn closed_todos_have_no_new_terminal_but_keep_their_own_conversations() {
    for outcome in [Outcome::Completed, Outcome::Abandoned] {
        let mut w = todo_tab();
        w.observe_agent(agent("old", "first")).unwrap();
        w.edit(Edit::SetTaskOutcome {
            id: "t".into(),
            outcome,
            seen: None,
        })
        .unwrap();
        assert_eq!(w.terminal_task("first").unwrap().id, "t");
        assert_eq!(w.task_terminal("t").unwrap().id, "first");
        w.observe_agent(agent("unrelated", "first")).unwrap();
        assert!(w.terminal_task("first").is_none());
        pending(&mut w, "other", Some("t"));
        assert!(w.terminal_task("other").is_none());
        assert!(w.task_terminal("t").is_none());
        w.observe_agent(agent("new", "other")).unwrap();
        assert!(w.current_agent("other").unwrap().task.is_none());
        pending(&mut w, "other", None);
        w.observe_agent(agent("old", "other")).unwrap();
        assert_eq!(w.task_terminal("t").unwrap().id, "other");
    }
}

#[test]
fn task_reuse_prefers_a_running_conversation_then_the_first_candidate() {
    let mut w = todo_tab();
    for id in ["other", "again"] {
        pending(&mut w, id, Some("t"));
        split(&mut w, id);
        w.observe_agent(agent(id, id)).unwrap();
    }
    assert_eq!(w.task_terminal("t").unwrap().id, "other");
    w.terminals[1].state = ProcessState::Exited;
    assert_eq!(w.task_terminal("t").unwrap().id, "again");
    w.terminals[2].state = ProcessState::Draining;
    assert_eq!(w.task_terminal("t").unwrap().id, "first");
    w.terminals[0].state = ProcessState::Starting;
    assert!(w.task_terminal("t").is_none());
}
