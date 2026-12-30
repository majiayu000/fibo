use super::*;
use crate::host::scheduled::tests::{gone, stopped, terminal_row};

/// A host with one space of the user's, and what `f` puts in its workspace.
pub(super) fn host(f: impl FnOnce(&mut Workspace)) -> (Shared, std::path::PathBuf) {
    let (shared, root) = stopped(&[]);
    let mut h = lock(&shared).unwrap();
    let mut next = h.workspace.clone();
    f(&mut next);
    h.commit(next).unwrap();
    drop(h);
    (shared, root)
}
/// 总管's space and one terminal of it, as an earlier start left them.
pub(super) fn left(w: &mut Workspace, root: &std::path::Path, state: ProcessState) {
    let folder = crate::manager::write_folder(root).unwrap();
    w.spaces.push(Space {
        id: MANAGER_SPACE.into(),
        name: "总管".into(),
        cwd: folder.to_string_lossy().into_owned(),
    });
    let mut terminal = terminal_row("old");
    (terminal.space, terminal.state) = (MANAGER_SPACE.into(), state);
    w.terminals.push(terminal);
    w.tabs.push(Tab {
        id: "tab-old".into(),
        space: MANAGER_SPACE.into(),
        default_task: None,
        title: String::new(),
        layout: Some(Layout::Leaf("old".into())),
    });
}

fn new(agent: Agent) -> First<'static> {
    First {
        agent: Some(agent),
        told: None,
    }
}

#[test]
fn a_new_one_ends_with_its_agent_and_the_last_one_goes_on() {
    let (shared, root) = host(|_| ());
    let mut w = lock(&shared).unwrap().workspace.clone();
    left(&mut w, &root, ProcessState::Interrupted);
    let folder = w.manager_folder().unwrap().to_owned();
    let argv = |request: Request| match request {
        Request::LaunchTab { launch, .. } => match *launch {
            Request::Launch {
                argv, start, cwd, ..
            } => {
                assert_eq!(cwd, folder);
                (argv.last().unwrap().clone(), start.unwrap())
            }
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let claude = Agent::from_key("Claude");
    let (script, start) = argv(launch(&w, new(claude), "t".into(), folder.clone()).unwrap());
    assert!(
        !script.contains("exec "),
        "no shell is left after it: {script}"
    );
    assert_eq!((start.agent, start.resume), (claude, None));
    // What it takes over goes on its command line, and it still ends with its Agent.
    let told = First {
        told: Some("- 交接 $HOME"),
        ..new(claude)
    };
    let request = launch(&w, told, "t".into(), folder.clone()).unwrap();
    let Request::LaunchTab { launch: tab, .. } = &request else {
        panic!("{request:?}")
    };
    let Request::Launch { argv: line, .. } = &**tab else {
        panic!("{tab:?}")
    };
    assert!(line.join(" ").contains("- 交接 $HOME") && !line.join(" ").contains("exec "));
    assert_eq!(argv(request).1.prompt.as_deref(), Some("- 交接 $HOME"));

    let none = launch(&w, First::default(), "t".into(), folder.clone()).unwrap_err();
    assert!(none.to_string().contains("还没有对话"), "{none}");

    let mut s = crate::host::tests::session("s-m", 1_000, None, false);
    s.cwd.clone_from(&folder);
    let cli = s.cli_session_id.clone();
    w.agent_sessions.push(s.into());
    let said = Content {
        asks: vec![fibo_core::content::Quote {
            text: "派个活".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    w.content.insert("s-m".into(), said.into());
    let (script, start) = argv(launch(&w, First::default(), "t".into(), folder.clone()).unwrap());
    assert!(script.contains(&cli), "{script}");
    assert_eq!(start.resume, Some(cli));
    gone(shared, root);
}

#[test]
fn one_that_runs_is_left_alone_and_a_resend_starts_no_second() {
    let (shared, root) = host(|_| ());
    {
        let mut h = lock(&shared).unwrap();
        let mut next = h.workspace.clone();
        left(&mut next, &root, ProcessState::Running);
        h.commit(next).unwrap();
    }
    for (agent, terminal) in [(None, "t"), (Some(Agent::default()), "old")] {
        let Reply::Workspace(w) = start(&shared, agent, terminal.into(), None).unwrap() else {
            panic!("a workspace");
        };
        let Manager::Up { terminal, .. } = w.manager() else {
            panic!("{:?}", w.manager());
        };
        assert_eq!((terminal.id.as_str(), w.terminals.len()), ("old", 1));
    }
    gone(shared, root);
}

/// Exercise the real start lock and tab close, without ever spawning a process.
pub(super) fn place(shared: &Shared, request: Request) -> io::Result<Reply> {
    let Request::LaunchTab { launch, tab, .. } = request else {
        panic!("a tab")
    };
    let Request::Launch {
        id,
        space,
        cwd,
        argv,
        ..
    } = *launch
    else {
        panic!("a terminal")
    };
    let mut h = lock(shared)?;
    let mut next = h.workspace.clone();
    next.terminals.push(Terminal {
        id,
        space,
        cwd,
        argv,
        pid: None,
        ..terminal_row("fixture")
    });
    next.tabs.push(tab);
    h.commit(next)?;
    Ok(Reply::Ok)
}

fn ask(shared: &Shared, id: &str, replace: Option<&str>) -> io::Result<String> {
    let reply = start_with(
        shared,
        new(Agent::default()),
        id.into(),
        replace.map(str::to_owned),
        place,
    )?;
    let Reply::Workspace(w) = reply else {
        panic!("a workspace")
    };
    let Manager::Up { terminal, .. } = w.manager() else {
        panic!("running manager")
    };
    Ok(terminal.id.clone())
}

#[test]
fn simultaneous_first_starts_share_the_one_terminal() {
    let (shared, root) = host(|_| ());
    let ready = std::sync::Barrier::new(2);
    let first = |id| {
        ready.wait();
        ask(&shared, id, None).unwrap()
    };
    let (a, b) = std::thread::scope(|scope| {
        let a = scope.spawn(|| first("a"));
        (first("b"), a.join().unwrap())
    });
    let w = lock(&shared).unwrap().workspace.clone();
    gone(shared, root);
    assert_eq!(a, b);
    assert_eq!(w.terminals.len(), 1);
    assert_eq!(w.tabs.len(), 1);
}

#[test]
fn a_late_confirmation_cannot_replace_the_next_conversation() {
    let (shared, root) = host(|_| ());
    assert_eq!(ask(&shared, "first", None).unwrap(), "first");
    assert_eq!(ask(&shared, "second", Some("first")).unwrap(), "second");
    // A retry with the same launch id gets its receipt before checking its now-stale target.
    assert_eq!(ask(&shared, "second", Some("first")).unwrap(), "second");
    let late = ask(&shared, "late", Some("first"));
    let w = lock(&shared).unwrap().workspace.clone();
    gone(shared, root);
    assert!(late.is_err(), "{late:?}");
    assert!(w.terminal_tab("first").is_none());
    assert!(w.terminal_tab("second").is_some());
    assert!(w.terminal_tab("late").is_none());
    assert_eq!(w.tabs.len(), 1);
}

#[test]
fn a_start_without_a_replacement_field_does_not_own_the_running_manager() {
    let old = r#"{"StartManager":{"agent":"Claude","terminal":"second"}}"#;
    let Request::StartManager {
        agent,
        terminal,
        replace_terminal,
    } = serde_json::from_str(old).unwrap()
    else {
        panic!("a start")
    };
    assert_eq!(replace_terminal, None);
    let (shared, root) = host(|_| ());
    ask(&shared, "first", None).unwrap();
    let first = First { agent, told: None };
    let reply = start_with(&shared, first, terminal, replace_terminal, |_, _| {
        panic!("must join")
    })
    .unwrap();
    gone(shared, root);
    let Reply::Workspace(w) = reply else {
        panic!("a workspace")
    };
    assert!(w.terminal_tab("first").is_some());
    assert!(w.terminal_tab("second").is_none());
}

#[test]
fn a_tab_changed_during_launch_does_not_close_its_new_occupant() {
    let (shared, root) = host(|_| ());
    ask(&shared, "first", None).unwrap();
    let result = start_with(
        &shared,
        new(Agent::default()),
        "second".into(),
        Some("first".into()),
        |shared, request| {
            let reply = place(shared, request)?;
            let mut h = lock(shared)?;
            let mut next = h.workspace.clone();
            let mut other = terminal_row("other");
            other.space = MANAGER_SPACE.into();
            next.terminals.push(other);
            next.tabs[0].layout = Some(Layout::Leaf("other".into()));
            h.commit(next)?;
            Ok(reply)
        },
    );
    let w = lock(&shared).unwrap().workspace.clone();
    gone(shared, root);
    assert!(result.is_err(), "a changed tab must refuse the close");
    assert!(w.terminal_tab("other").is_some());
    assert!(w.terminal_tab("second").is_some());
}
