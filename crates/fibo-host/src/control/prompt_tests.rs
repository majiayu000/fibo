#![cfg(unix)]

use super::*;
use fibo_core::content::Turn;
use std::os::unix::net::UnixListener;

const ID: &str = "pty-review";

fn with_host<T>(
    mut respond: impl FnMut(Request) -> Reply + Send,
    run: impl FnOnce(&Path) -> T,
) -> T {
    let dir = Path::new("/tmp").join(format!("fibo-prompt-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir(&dir).unwrap();
    let socket = dir.join("workbench.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let output = std::thread::scope(|scope| {
        let (stop, finished) = std::sync::mpsc::channel();
        scope.spawn(move || loop {
            let mut stream = match listener.accept() {
                Ok((stream, _)) => stream,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    match finished.recv_timeout(Duration::from_millis(5)) {
                        Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    }
                }
                Err(error) => panic!("test host accept: {error}"),
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            stream.set_nonblocking(false).unwrap();
            receive::<Request>(&mut stream).unwrap();
            fibo_core::protocol::send(
                &mut stream,
                CONTROL,
                &Reply::Hello {
                    major: MAJOR,
                    instance: "test-host".into(),
                    build: Default::default(),
                },
            )
            .unwrap();
            let reply = respond(receive(&mut stream).unwrap());
            fibo_core::protocol::send(&mut stream, CONTROL, &reply).unwrap();
        });
        let output = run(&dir);
        let _ = stop.send(());
        output
    });
    std::fs::remove_dir_all(&dir).unwrap();
    output
}

fn state(turn: Turn, key: &str, updated: u64) -> Workspace {
    let mut workspace = fibo_core::sample::every_state();
    let mut content = (*workspace.content["review"]).clone();
    content.turn = turn;
    content.turn_key = key.into();
    content.updated = updated;
    workspace.content.insert("review".into(), content.into());
    workspace
}

fn cli(dir: &Path, name: &str, rest: &[&str]) -> io::Result<()> {
    let words = ["--runtime", dir.to_str().unwrap(), ID]
        .into_iter()
        .chain(rest.iter().copied())
        .map(str::to_owned);
    let args = Args::parse(words, command(name).unwrap()).unwrap();
    match name {
        "prompt" => prompt(args),
        "wait" => wait_cmd(args),
        _ => unreachable!(),
    }
}

fn prompt_with_snapshots(snapshots: Vec<Workspace>, options: &[&str]) -> io::Result<()> {
    let mut snapshots = snapshots.into_iter();
    with_host(
        move |request| match request {
            Request::Workspace => Reply::Workspace(snapshots.next().expect("extra poll")),
            Request::ReadScreen { .. } => Reply::Text("Ready".into()),
            Request::SendText { .. } => Reply::Ok,
            request => panic!("unexpected request: {request:?}"),
        },
        |dir| cli(dir, "prompt", options),
    )
}

#[test]
fn prompt_wait_does_not_accept_a_refreshed_old_idle_as_the_new_turn() {
    let old = state(Turn::Completed, "original-turn", 1);
    // A fresh end refresh of the same turn can have a current timestamp, even
    // if the Agent still has not started the submitted prompt.
    let refreshed = state(
        Turn::Completed,
        "original-turn",
        fibo_core::content::now() + 60,
    );
    let error = prompt_with_snapshots(vec![old, refreshed], &["send", "--wait", "--timeout", "0"])
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
}

#[test]
fn prompt_wait_accepts_new_idle_even_when_the_working_snapshot_was_missed() {
    let time = fibo_core::content::now().saturating_sub(60);
    let old = state(Turn::Completed, "original-turn", time);
    let done = state(Turn::Completed, "new-turn", time);
    prompt_with_snapshots(vec![old, done], &["send", "--wait", "--timeout", "0"]).unwrap();
}

#[test]
fn plain_wait_returns_an_already_idle_phase_without_waiting_for_a_turn() {
    let old = state(Turn::Completed, "old-turn", 1);
    with_host(
        move |request| {
            assert!(matches!(request, Request::Workspace));
            Reply::Workspace(old.clone())
        },
        |dir| cli(dir, "wait", &["--until", "idle", "--timeout", "0"]),
    )
    .unwrap();
}

#[test]
fn prompt_sends_the_original_conversation_id_for_the_host_to_validate() {
    let workspace = state(Turn::Completed, "original-turn", 1);
    let error = with_host(
        move |request| match request {
            Request::Workspace => Reply::Workspace(workspace.clone()),
            Request::ReadScreen { .. } => Reply::Text("Ready".into()),
            // The target switches before the host handles SendText. A terminal-only
            // write would type into the replacement. A session-scoped write is refused.
            Request::SendText {
                id,
                session,
                submit,
                ..
            } => {
                assert_eq!(id, ID);
                assert!(submit);
                if session.as_deref() == Some("review") {
                    Reply::Error("The original session left".into())
                } else {
                    Reply::Ok
                }
            }
            request => panic!("unexpected request: {request:?}"),
        },
        |dir| cli(dir, "prompt", &["send"]),
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "The original session left");
}

#[test]
fn prompt_wait_can_see_working_then_finish_without_a_turn_key() {
    let old = state(Turn::Completed, "", 1);
    let working = state(Turn::Running, "", 1);
    let done = state(Turn::Completed, "", 1);
    prompt_with_snapshots(
        vec![old, working, done],
        &["send", "--wait", "--timeout", "2"],
    )
    .unwrap();
}

#[test]
fn prompt_wait_forced_answer_can_end_the_original_waiting_turn() {
    let waiting = state(Turn::Waiting, "asked-turn", 1);
    let done = state(Turn::Completed, "asked-turn", 1);
    prompt_with_snapshots(
        vec![waiting, done],
        &["answer", "--force", "--wait", "--timeout", "0"],
    )
    .unwrap();
}

#[test]
fn prompt_wait_forced_answer_does_not_accept_the_same_unanswered_question() {
    let waiting = state(Turn::Waiting, "asked-turn", 1);
    let error = prompt_with_snapshots(
        vec![waiting.clone(), waiting],
        &["answer", "--force", "--wait", "--timeout", "0"],
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
}

#[test]
fn prompt_wait_rejects_an_idle_replacement_session() {
    let old = state(Turn::Completed, "original-turn", 1);
    let mut replaced = old.clone();
    replaced
        .agent_sessions
        .iter_mut()
        .find(|session| session.id == "review")
        .unwrap()
        .current = false;
    replaced
        .agent_sessions
        .iter_mut()
        .find(|session| session.id == "running")
        .unwrap()
        .terminal = Some(ID.into());
    std::sync::Arc::make_mut(replaced.content.get_mut("running").unwrap()).turn = Turn::Completed;
    let error = prompt_with_snapshots(vec![old, replaced], &["send", "--wait", "--timeout", "0"])
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
}

#[test]
fn prompt_wait_reports_exit_even_if_the_log_still_says_idle() {
    let old = state(Turn::Completed, "original-turn", 1);
    let mut exited = old.clone();
    exited
        .terminals
        .iter_mut()
        .find(|t| t.id == ID)
        .unwrap()
        .state = ProcessState::Exited;
    let error = prompt_with_snapshots(vec![old, exited], &["send", "--wait", "--timeout", "0"])
        .unwrap_err();
    assert_eq!(error.to_string(), t!("终端已退出"));
}

#[test]
fn prompt_wait_observes_a_new_question_when_the_agent_was_busy() {
    let working = state(Turn::Running, "original-turn", 1);
    let waiting = state(Turn::Waiting, "original-turn", 1);
    prompt_with_snapshots(
        vec![working, waiting],
        &["send", "--wait", "--timeout", "0"],
    )
    .unwrap();
}

#[test]
fn prompt_wait_accepts_a_logged_steer_but_not_just_the_old_turn_ending() {
    use fibo_core::content::{Quote, Source};
    let ask = |text: &str, offset, inode| Quote {
        text: text.into(),
        at: 1,
        source: Source {
            path: "test.log".into(),
            inode,
            offset,
        },
    };
    let snapshot = |runtime, turn, asks| {
        let mut w = state(turn, "original-turn", 1);
        w.agent_sessions
            .iter_mut()
            .find(|s| s.id == "review")
            .unwrap()
            .runtime = runtime;
        std::sync::Arc::make_mut(w.content.get_mut("review").unwrap()).asks = asks;
        w
    };
    let wait = |runtime, turn, prior: Vec<Quote>, later: Vec<Quote>| {
        let busy = snapshot(runtime, Turn::Running, prior);
        let done = snapshot(runtime, turn, later);
        prompt_with_snapshots(vec![busy, done], &["send", "--wait", "--timeout", "0"])
    };
    let prior = || vec![ask("before", 20, 7)];
    let later = || vec![ask("before", 20, 7), ask("send", 30, 7)];
    let completed = |asks| wait(Agent::Codex, Turn::Completed, prior(), asks);
    completed(later()).unwrap();
    for result in [
        wait(Agent::Claude, Turn::Completed, prior(), later()),
        wait(Agent::Codex, Turn::Interrupted, prior(), later()),
        completed(prior()),
        completed(vec![ask("before", 20, 7), ask("other", 30, 7)]),
        completed(vec![ask("before", 20, 7), ask("send", 20, 7)]),
        completed(vec![ask("before", 20, 7), ask("send", 30, 8)]),
        // The expected text alone cannot disambiguate replay, missing prior
        // context or a second sender who submitted a different ask in between.
        completed(vec![ask("send", 30, 7)]),
        completed(vec![
            ask("before", 20, 7),
            ask("other", 25, 7),
            ask("send", 30, 7),
        ]),
        wait(
            Agent::Codex,
            Turn::Completed,
            vec![ask("send", 20, 7)],
            vec![ask("send", 20, 7), ask("send", 30, 7)],
        ),
    ] {
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }
}
