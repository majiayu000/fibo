use super::*;
#[test]
fn a_broad_space_hands_a_project_folder_to_its_own_space() {
    let space = |id: &str, cwd: &str| Space {
        id: id.into(),
        name: id.into(),
        cwd: cwd.into(),
    };
    let spaces = [
        space("code", "/u/code"),
        space("work", "/u/code/work"),
        space("her", "/u/code/work/infra/her"),
        space("other", "/u/elsewhere"),
        space("folderless", ""),
    ];
    let at = |within, cwd| narrower_space(&spaces, within, cwd).map(|s| s.id.as_str());
    // The deepest space holding the folder wins, from any broader space.
    assert_eq!(at("code", "/u/code/work/infra/her/src"), Some("her"));
    assert_eq!(at("work", "/u/code/work/infra/her"), Some("her"));
    assert_eq!(at("code", "/u/code/work/x"), Some("work"));
    // At the space's own folder, beside it, or outside it nothing moves.
    assert_eq!(at("code", "/u/code"), None);
    assert_eq!(at("her", "/u/code/work/infra/her/src"), None);
    assert_eq!(at("her", "/u/elsewhere/a"), None);
    assert_eq!(at("code", "/u/code-old/her"), None);
    // A space without a folder was picked on purpose.
    assert_eq!(at("folderless", "/u/code/work/infra/her"), None);
    assert_eq!(at("missing", "/u/code/work"), None);
}
#[test]
fn one_cli_identity_cannot_be_current_in_two_terminals() {
    let mut w = Workspace::default();
    for id in ["one", "two"] {
        w.terminals.push(Terminal {
            id: id.into(),
            space: "s".into(),
            argv: vec![],
            cwd: "/tmp".into(),
            pid: Some(1),
            state: ProcessState::Running,
            exit_code: None,
            error: None,
        });
    }
    let mut session = AgentSession {
        id: "a".into(),
        runtime: Agent::Codex,
        cli_session_id: "cli".into(),
        terminal: Some("one".into()),
        current: true,
        task: None,
        outcome: Outcome::Open,
        updated: 1,
        cwd: "/tmp".into(),
        transcript: "/log".into(),
        binding: None,
        name: String::new(),
    };
    w.observe_agent(session.clone()).unwrap();
    session.terminal = Some("two".into());
    session.binding = Some(Binding::Hook);
    assert!(w.observe_agent(session.clone()).is_err());
    let revision = w.revision;
    for binding in [Binding::Process, Binding::OpenFile] {
        w.observe_agent(AgentSession {
            binding: Some(binding),
            ..session.clone()
        })
        .unwrap();
        assert_eq!(w.revision, revision);
        assert_eq!(w.agent_sessions[0].terminal.as_deref(), Some("one"));
        assert!(w.current_agent("two").is_none());
    }
    w.agent_sessions[0].current = false;
    w.observe_agent(session).unwrap();
    assert_eq!(w.agent_sessions.len(), 1);
    assert_eq!(w.agent_sessions[0].terminal.as_deref(), Some("two"));
}
/// 「新恢复的内容怎么在这种莫名其妙的空间」: a conversation still marked current on a
/// terminal that had exited refused the terminal resuming it from ⌘P, which sat under
/// 未关联的终端 for six minutes (host.log, 12-01).
#[test]
fn an_exited_terminal_does_not_keep_its_conversation_from_a_resume() {
    let mut w = Workspace::default();
    for (id, state) in [
        ("old", ProcessState::Exited),
        ("resumed", ProcessState::Running),
    ] {
        w.terminals.push(Terminal {
            id: id.into(),
            space: "s".into(),
            argv: vec![],
            cwd: "/tmp".into(),
            pid: Some(1),
            state,
            exit_code: None,
            error: None,
        });
    }
    let session = AgentSession {
        id: "a".into(),
        runtime: Agent::Codex,
        cli_session_id: "cli".into(),
        terminal: Some("old".into()),
        current: true,
        task: Some("todo".into()),
        outcome: Outcome::Open,
        updated: 1,
        cwd: "/tmp".into(),
        transcript: "/log".into(),
        binding: None,
        name: "检查 Skyfable dev 聊天报错".into(),
    };
    // As left behind: current, on a terminal that is no longer running.
    w.agent_sessions.push(session.clone());
    w.observe_agent(AgentSession {
        terminal: Some("resumed".into()),
        binding: Some(Binding::Process),
        task: None,
        name: String::new(),
        ..session
    })
    .unwrap();
    assert_eq!(w.agent_sessions.len(), 1);
    let s = &w.agent_sessions[0];
    assert_eq!(s.terminal.as_deref(), Some("resumed"));
    assert!(s.current);
    // Still the same conversation: its id, todo and name come along.
    assert_eq!((s.id.as_str(), s.task.as_deref()), ("a", Some("todo")));
    assert_eq!(s.name, "检查 Skyfable dev 聊天报错");
}
#[test]
fn a_session_is_listed_in_the_space_whose_tab_holds_it() {
    // 「mooring 空间下只有 2 个 tab？但是左侧就有 3 个 session」: a split in 工作空间
    // that cd'ed into mooring was listed under mooring, whose tabs did not hold it.
    let mut w = Workspace::default();
    for (id, cwd) in [("home", "/u"), ("mooring", "/u/code/mooring")] {
        w.spaces.push(Space {
            id: id.into(),
            name: id.into(),
            cwd: cwd.into(),
        });
    }
    w.terminals.push(Terminal {
        id: "split".into(),
        space: "home".into(),
        argv: vec![],
        cwd: "/u/code/mooring".into(),
        pid: Some(1),
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    });
    let mut session = AgentSession {
        id: "a".into(),
        runtime: Agent::Claude,
        cli_session_id: "cli".into(),
        terminal: Some("split".into()),
        current: true,
        task: None,
        outcome: Outcome::Open,
        updated: 1,
        cwd: "/u/code/mooring".into(),
        transcript: "/log".into(),
        binding: None,
        name: String::new(),
    };
    assert_eq!(w.session_space(&session), Some("home"));
    // One Fibo did not open still goes by its folder.
    session.terminal = None;
    assert_eq!(w.session_space(&session), Some("mooring"));
}
