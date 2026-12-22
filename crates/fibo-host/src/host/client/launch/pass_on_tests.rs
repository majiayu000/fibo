use super::*;
use crate::host::scheduled::tests::{gone, stopped, terminal_row};
use fibo_core::model::{Edit, Outcome};
use std::path::PathBuf;

/// A Codex conversation stopped by its limit in `folder()`, ticked to go on by itself, with a
/// log on disk.
fn codex() -> (Shared, PathBuf) {
    let (shared, root) = stopped(&["a"]);
    let log = root.join("a.jsonl");
    std::fs::write(&log, "{}\n").unwrap();
    change(&shared, |s| {
        s.runtime = Agent::Codex;
        s.cwd = folder();
        s.transcript = log.to_string_lossy().into_owned();
    });
    (shared, root)
}
/// A real folder on every system: `/tmp` is not one on Windows.
fn folder() -> String {
    std::env::temp_dir().display().to_string()
}
fn change(shared: &Shared, by: impl FnOnce(&mut fibo_core::model::AgentSession)) {
    let mut host = lock(shared).unwrap();
    let mut s = (*host.workspace.agent_sessions[0]).clone();
    by(&mut s);
    host.workspace.agent_sessions[0] = s.into();
}
fn ticked(shared: &Shared) -> bool {
    let host = lock(shared).unwrap();
    host.workspace.scheduled_for("a").is_some()
}
/// As a launch leaves it, with the Agent and the words it was given.
fn launched(said: &mut Vec<String>) -> impl FnOnce(&Shared, Request) -> io::Result<Reply> + '_ {
    |shared, request| {
        let Request::LaunchTab { launch, .. } = request else {
            panic!()
        };
        let Request::Launch {
            id,
            argv,
            cwd,
            start,
            ..
        } = *launch
        else {
            panic!()
        };
        let agent = start.unwrap().agent;
        assert!(argv.iter().any(|a| a.contains("读过的话")), "{argv:?}");
        said.push(format!("{} {cwd}", agent.key()));
        let mut host = lock(shared)?;
        let mut next = host.workspace.clone();
        next.terminals.push(terminal_row(&id));
        host.commit(next)?;
        Ok(Reply::Ok)
    }
}
fn go(
    shared: &Shared,
    turn: &str,
    agent: Agent,
    launch: impl FnOnce(&Shared, Request) -> io::Result<Reply>,
) -> io::Result<Reply> {
    start(shared, ("a", turn), agent, "读过的话", "t2".into(), launch)
}

#[test]
fn one_click_starts_one_and_the_old_one_no_longer_goes_on_by_itself() {
    let (shared, root) = codex();
    let mut said = vec![];
    assert!(ticked(&shared));
    go(&shared, "k1", Agent::Claude, launched(&mut said)).unwrap();
    assert!(!ticked(&shared), "two would do the same work");
    // The reply was lost and the window asked again.
    go(&shared, "k1", Agent::Claude, launched(&mut said)).unwrap();
    assert_eq!(said, [format!("Claude {}", folder())]);
    let host = lock(&shared).unwrap();
    let old = &host.workspace.agent_sessions[0];
    assert_eq!(old.outcome, Outcome::Open, "only the user settles it");
    drop(host);
    gone(shared, root);
}

#[test]
fn a_start_that_failed_leaves_the_tick_as_it_was() {
    let (shared, root) = codex();
    let failed = go(&shared, "k1", Agent::Claude, |shared, _| {
        assert!(!ticked(shared), "not while the other one starts");
        Err(io::Error::other("no pty"))
    });
    assert!(failed.is_err() && ticked(&shared));
    gone(shared, root);
}

#[test]
fn nothing_starts_for_another_turn_the_same_provider_or_a_folder_that_is_gone() {
    let (shared, root) = codex();
    let never = |_: &Shared, _: Request| -> io::Result<Reply> { panic!("started") };
    assert!(go(&shared, "k0", Agent::Claude, never).is_err());
    assert!(go(&shared, "k1", Agent::Codex, never).is_err());
    change(&shared, |s| s.cwd = "/no/such/folder".into());
    assert!(go(&shared, "k1", Agent::Claude, never).is_err());
    assert!(ticked(&shared));
    change(&shared, |s| s.outcome = Outcome::Completed);
    assert!(go(&shared, "k1", Agent::Claude, never).is_err());
    gone(shared, root);
}

#[test]
fn without_the_log_there_is_nothing_to_show() {
    let (shared, root) = codex();
    let read = || {
        dispatch(
            &shared,
            PassOn::Read {
                session: "a".into(),
                turn: "k1".into(),
            },
        )
    };
    let Reply::Text(text) = read().unwrap() else {
        panic!()
    };
    assert!(text.contains("a.jsonl"), "{text}");
    lock(&shared)
        .unwrap()
        .workspace
        .edit(Edit::ContinueAfterQuota {
            session: "a".into(),
            turn: "k1".into(),
            on: false,
        })
        .unwrap();
    std::fs::remove_file(root.join("a.jsonl")).unwrap();
    assert!(read().is_err());
    gone(shared, root);
}
