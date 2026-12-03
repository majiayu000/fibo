use super::*;
use fibo_core::model::Terminal;

/// Claude Code 2.1.335: `/resume` of a fork the daemon runs leaves the terminal showing that
/// fork, and parks the terminal's own conversation in a copy whose log is never written. Its
/// log says `continued-in` that copy, so the pane stayed on the hidden old session: no row in
/// the sidebar, nothing lit for the focused pane, the fork not shown at all.
#[test]
fn a_pane_that_opened_a_background_session_follows_it_not_the_parked_copy() {
    let mut w = Workspace::default();
    w.terminals.push(Terminal {
        id: "pty".into(),
        space: "s".into(),
        argv: vec!["zsh".into()],
        cwd: "/same".into(),
        pid: Some(100),
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    });
    let log = |id: &str| Transcript {
        runtime: Agent::Claude,
        cli_id: id.into(),
        path: format!("/same/{id}.jsonl"),
        cwd: "/same".into(),
        updated: 1,
    };
    let own = log("05dc6eb9-085c-4f23-a18f-8619833cc378");
    let fork = log("d35ea0f6-ba49-4300-9b01-0c2898a12993");
    let other = log("d35ea0f7-0000-4000-8000-000000000000");
    w.observe_agent(bound(&own, "pty".into(), Binding::Hook))
        .unwrap();
    let first = w.current_agent("pty").unwrap().id.clone();
    w.content.insert(
        first,
        std::sync::Arc::new(fibo_core::content::Content {
            continued_in: "d35ea0f6".into(),
            ..Default::default()
        }),
    );
    let all = [own.clone(), other.clone(), fork.clone()];
    reconcile(&mut w, &all, &[], &HashMap::new()).unwrap();
    let now = w.current_agent("pty").unwrap();
    assert_eq!(now.cli_session_id, fork.cli_id);
    assert_eq!(now.binding, Some(Binding::Continued));
    // The fork's hooks come from the daemon, outside the pane's process tree.
    assert_eq!(
        continued_terminal(&w, Agent::Claude, &fork.cli_id).as_deref(),
        Some("pty")
    );
    assert_eq!(continued_terminal(&w, Agent::Claude, &other.cli_id), None);
}

/// `claude attach <id>` in a pane: its command line ties the pane to the daemon's session.
/// That session's hooks come from the daemon, outside every pane's process tree, and since
/// 12-03 name no terminal (`terminal_env`): they reach the pane showing it and keep its
/// binding; one no pane shows is nobody's.
#[test]
fn a_daemon_sessions_hook_reaches_the_pane_attached_to_it() {
    let mut w = Workspace::default();
    w.terminals.push(Terminal {
        id: "pty".into(),
        space: "s".into(),
        argv: vec!["zsh".into()],
        cwd: "/same".into(),
        pid: Some(100),
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    });
    let log = |id: &str| Transcript {
        runtime: Agent::Claude,
        cli_id: id.into(),
        path: format!("/same/{id}.jsonl"),
        cwd: "/same".into(),
        updated: 1,
    };
    let shown = log("dfcbe7af-1cdd-4011-98f5-0ab47d29c0b1");
    let alone = log("bada319d-a370-4338-9947-c2186e0613b5");
    w.observe_agent(bound(&shown, "pty".into(), Binding::Process))
        .unwrap();
    assert_eq!(
        outside_terminal(&w, Agent::Claude, &shown.cli_id).as_deref(),
        Some("pty")
    );
    // The hook's caller already left, as `( fibo hook … & )` does: no process to trace.
    apply_hook(
        &mut w,
        Agent::Claude,
        1,
        None,
        &shown.cli_id,
        &shown,
        &[],
        false,
        false,
    )
    .unwrap();
    let now = w.current_agent("pty").unwrap();
    assert_eq!(now.cli_session_id, shown.cli_id);
    assert_eq!(now.binding, Some(Binding::Process));
    assert!(apply_hook(
        &mut w,
        Agent::Claude,
        1,
        None,
        &alone.cli_id,
        &alone,
        &[],
        false,
        false
    )
    .is_err());
    assert_eq!(w.current_agent("pty").unwrap().cli_session_id, shown.cli_id);
}
