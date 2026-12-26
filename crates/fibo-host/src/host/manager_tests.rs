use super::*;
use crate::host::scheduled::tests::{gone, stopped, terminal_row};

/// A host with one space of the user's, and what `f` puts in its workspace.
fn host(f: impl FnOnce(&mut Workspace)) -> (Shared, std::path::PathBuf) {
    let (shared, root) = stopped(&[]);
    let mut h = lock(&shared).unwrap();
    let mut next = h.workspace.clone();
    f(&mut next);
    h.commit(next).unwrap();
    drop(h);
    (shared, root)
}
/// 总管's space and one terminal of it, as an earlier start left them.
fn left(w: &mut Workspace, root: &std::path::Path, state: ProcessState) {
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
    let (script, start) = argv(launch(&w, Some(claude), "t".into(), folder.clone()).unwrap());
    assert!(
        !script.contains("exec "),
        "no shell is left after it: {script}"
    );
    assert_eq!((start.agent, start.resume), (claude, None));

    let none = launch(&w, None, "t".into(), folder.clone()).unwrap_err();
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
    let (script, start) = argv(launch(&w, None, "t".into(), folder.clone()).unwrap());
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
        let Reply::Workspace(w) = start(&shared, agent, terminal.into()).unwrap() else {
            panic!("a workspace");
        };
        let Manager::Up { terminal, .. } = w.manager() else {
            panic!("{:?}", w.manager());
        };
        assert_eq!((terminal.id.as_str(), w.terminals.len()), ("old", 1));
    }
    gone(shared, root);
}
