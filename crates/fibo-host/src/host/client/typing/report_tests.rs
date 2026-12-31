use super::*;
use crate::host::tests::{fixture, session};
use std::sync::mpsc::channel;

/// The shell reads one line. Any stray paste or early Enter changes it.
fn check_writer(write: impl FnOnce(Shared, LiveTerminal, &'static str)) {
    let (mut host, root) = fixture();
    let id = "report-writer";
    let (child, master) = pty::spawn(
        &[
            "/bin/sh".into(),
            "-c".into(),
            "stty -echo; printf 'ready\\n'; IFS= read -r line; printf 'read:%s\\n' \"$line\""
                .into(),
        ],
        &root,
        80,
        24,
        id,
        "15;0",
    )
    .unwrap();
    struct Child(term::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let child = Child(child);
    let mut reader = master.reader().unwrap();
    let input = Input::start(&master, id).unwrap();
    let terminal = Arc::new(Mutex::new(Live {
        vt: Vt::new(80, 24).unwrap(),
        input,
        master,
        cols: 80,
        rows: 24,
        pid: child.0.id(),
        owner: None,
        subscribers: Default::default(),
        watchers: Default::default(),
        exited: false,
        drained: false,
        status: None,
        exit_code: None,
        hung_up: false,
        title: String::new(),
        cell: CellPixels::default(),
        input_at: None,
        marks: Default::default(),
        reports: Default::default(),
        pwd: String::new(),
    }));
    let mut output = Vec::new();
    let mut read_through = |marker: &[u8]| {
        let until = Instant::now() + Duration::from_secs(5);
        while !output.windows(marker.len()).any(|chunk| chunk == marker) && Instant::now() < until {
            let mut bytes = [0; 512];
            if let term::Read::Data(n) = reader
                .next(&mut bytes, Some(Duration::from_millis(100)))
                .unwrap()
            {
                output.extend_from_slice(&bytes[..n]);
            }
        }
        String::from_utf8_lossy(&output).into_owned()
    };
    assert!(read_through(b"ready").contains("ready"));
    host.terminals.insert(id.into(), terminal.clone());
    let now = fibo_core::content::now();
    host.workspace
        .agent_sessions
        .push(session("old", now, Some(id), true).into());
    let shared = Arc::new(Mutex::new(host));
    write(shared.clone(), terminal.clone(), id);
    let typed = read_through(b"read:current");
    assert!(
        typed.contains("read:current") && !typed.contains("stale"),
        "{typed}"
    );
    drop((child, shared, terminal));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_delayed_report_never_writes_into_the_next_conversation() {
    check_writer(delayed_report);
}

fn delayed_report(shared: Shared, terminal: LiveTerminal, id: &'static str) {
    let input = lock(&terminal).unwrap().input.clone();
    let now = fibo_core::content::now();
    let (stalled, reached) = channel();
    let (release, continue_writing) = channel();
    let blocker = thread::spawn(move || {
        input.write_checked(Vec::<u8>::new(), move || {
            stalled.send(()).unwrap();
            let _ = continue_writing.recv();
            Ok(())
        })
    });
    reached.recv_timeout(Duration::from_secs(5)).unwrap();
    let stale = {
        let terminal = terminal.clone();
        let shared = shared.clone();
        thread::spawn(move || {
            write_report(
                &shared,
                &terminal,
                id,
                &ControlTarget {
                    session: "old".into(),
                    turn: String::new(),
                },
                b"stale\n".to_vec(),
                true,
            )
        })
    };
    lock(&shared).unwrap().workspace.agent_sessions[0] =
        session("replacement", now, Some(id), true).into();
    release.send(()).unwrap();
    blocker.join().unwrap().unwrap();
    let refused = stale.join().unwrap().unwrap_err();
    assert!(not_typed_error(&refused));
    write_report(
        &shared,
        &terminal,
        id,
        &ControlTarget {
            session: "replacement".into(),
            turn: String::new(),
        },
        b"current\n".to_vec(),
        true,
    )
    .unwrap();
}

#[test]
fn a_join_rechecks_the_full_draft_and_run_when_the_pty_writer_is_ready() {
    check_writer(|shared, terminal, id| {
        let pid = lock(&terminal).unwrap().pid;
        lock(&shared).unwrap().bind_process(pid, id, "old");
        let draw = |last: &str| {
            let screen = format!("\x1b[2J\x1b[H› {0}\r\n  {0}\r\n  {0}{last}", "x".repeat(70));
            lock(&terminal).unwrap().vt.feed(screen.as_bytes());
        };
        draw("first");
        let message = Request::SendText {
            id: id.into(),
            session: Some("old".into()),
            text: "stale".into(),
            submit: true,
        };
        let held = |reply| match reply {
            Reply::DraftHeld { words, instance } => (words, instance),
            other => panic!("expected a held draft, got {other:?}"),
        };
        let (preview, original) =
            held(draft::send(&shared, message.clone(), draft::Check::Ask).unwrap());

        // Hold the writer until the initial check has passed. The tail changes
        // without any input: neither the preview nor the input count can tell.
        let input = lock(&terminal).unwrap().input.clone();
        let (stalled, reached) = channel();
        let (release, resume) = channel();
        let blocker = thread::spawn(move || {
            input.write_checked(vec![], move || {
                stalled.send(()).unwrap();
                let _ = resume.recv();
                Ok(())
            })
        });
        reached.recv_timeout(Duration::from_secs(5)).unwrap();
        let sending = {
            let shared = shared.clone();
            let message = message.clone();
            let check = draft::Check::Join(original.clone());
            thread::spawn(move || draft::send(&shared, message, check))
        };
        let until = Instant::now() + Duration::from_secs(5);
        while lock(&terminal).unwrap().input_at.is_none() {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(5));
        }
        draw("other");
        release.send(()).unwrap();
        blocker.join().unwrap().unwrap();
        let (same_preview, changed) = held(sending.join().unwrap().unwrap());
        assert_eq!(same_preview, preview);
        assert_ne!(changed, original);

        lock(&shared).unwrap().agent_pids.clear();
        let join = || {
            draft::send(
                &shared,
                message.clone(),
                draft::Check::Join(changed.clone()),
            )
        };
        assert!(not_typed_error(&join().unwrap_err()));
        lock(&shared).unwrap().bind_process(pid, id, "old");
        assert_ne!(held(join().unwrap()).1, changed);
        send_text(&shared, id, "current", true, Some("old")).unwrap();
    });
}

#[test]
fn a_review_reply_withholds_enter_if_someone_typed_after_the_paste() {
    check_writer(|shared, terminal, id| {
        let input = lock(&terminal).unwrap().input.clone();
        let pid = lock(&terminal).unwrap().pid;
        let target = {
            let mut host = lock(&shared).unwrap();
            host.bind_process(pid, id, "old");
            host.workspace.terminals.push(fibo_core::model::Terminal {
                id: id.into(),
                space: String::new(),
                argv: vec![],
                cwd: "/tmp".into(),
                pid: Some(pid),
                state: ProcessState::Running,
                exit_code: None,
                error: None,
            });
            let content = fibo_core::content::Content {
                turn: fibo_core::content::Turn::Completed,
                ..Default::default()
            };
            host.workspace.content.insert("old".into(), content.into());
            let seen = ControlTarget {
                session: "old".into(),
                turn: String::new(),
            };
            let mut target = pictures::Target::of(&host, id, &seen).unwrap();
            target.review = Some(host.snapshot().review_input("old").unwrap());
            target
        };
        target.write(&shared, id, b"cur".to_vec(), true).unwrap();
        input.write(b"rent".to_vec()).unwrap();
        let refused = target
            .write(&shared, id, b"\r".to_vec(), false)
            .unwrap_err();
        assert!(!not_typed_error(&refused), "the paste has already happened");
        input.write(b"\r".to_vec()).unwrap();
    });
}

/// What the user ticked to go out later meets the terminal as it is then: a half-typed line
/// is not sent along, and an empty box takes it.
#[test]
fn a_scheduled_line_never_sends_a_draft_along() {
    check_writer(|shared, terminal, id| {
        let draw = |input: &str| {
            let mut live = lock(&terminal).unwrap();
            live.vt.feed(
                format!("\x1b[2J\x1b[H■ You've hit your usage limit.\r\n\r\n› {input}").as_bytes(),
            );
        };
        let target = ControlTarget {
            session: "old".into(),
            turn: String::new(),
        };
        for waiting in ["half a sentence", "1. Stop and wait", "\r\n  second line"] {
            draw(waiting);
            let refused = send_scheduled(&shared, id, "stale", &target).unwrap_err();
            assert!(not_typed_error(&refused), "{refused}");
        }
        // The cursor moved back above a blank line. Only the last block is the footer.
        let with_footer = |input: &str| {
            draw(&format!(
                "\x1b7{input}\r\n\r\n  GPT-6 · /work\r\n  ? for shortcuts\x1b8"
            ));
        };
        with_footer("\r\n\r\n  third line");
        let refused = send_scheduled(&shared, id, "stale", &target).unwrap_err();
        assert!(not_typed_error(&refused), "{refused}");
        // Another turn began: refused before anything is typed.
        draw("\x1b[2mAsk Codex to do anything\x1b[22m");
        let next = ControlTarget {
            turn: "later".into(),
            ..target.clone()
        };
        assert!(not_typed_error(
            &send_scheduled(&shared, id, "stale", &next).unwrap_err()
        ));
        // An approval came up, or it went back to work, since the scheduler last looked.
        draw("ls\r\n\r\n Do you want to proceed?\r\n ❯ 1. Yes\r\n   2. No\r\n\r\n Esc to cancel");
        let refused = send_scheduled(&shared, id, "stale", &target).unwrap_err();
        assert!(not_typed_error(&refused), "{refused}");
        draw("\x1b[2mAsk Codex to do anything\x1b[22m");
        let working = |turn| {
            let content = fibo_core::content::Content {
                turn,
                ..Default::default()
            };
            let mut host = lock(&shared).unwrap();
            host.workspace.content.insert("old".into(), content.into());
        };
        working(fibo_core::content::Turn::Running);
        let refused = send_scheduled(&shared, id, "stale", &target).unwrap_err();
        assert!(not_typed_error(&refused), "{refused}");
        working(fibo_core::content::Turn::Error);
        with_footer("");
        send_scheduled(&shared, id, "current", &target).unwrap();
    });
}

#[test]
fn a_chat_message_never_answers_a_choice_or_plan_menu() {
    const CHOICE: &str =
        include_str!("../../../../tests/fixtures/screens/claude/choice-deploy.txt");
    const PLAN: &str = include_str!("../../../../tests/fixtures/screens/claude/plan-wide-real.txt");
    const OLD_PLAN: &str =
        include_str!("../../../../tests/fixtures/screens/claude/plan-keep-planning-2.0.txt");
    const GROK_LIMIT: &str =
        include_str!("../../../../tests/fixtures/menu-screens/grok-limit-real.txt");
    check_writer(|shared, terminal, id| {
        let draw = |text: &str| {
            let mut live = lock(&terminal).unwrap();
            live.vt.feed(b"\x1b[2J\x1b[H");
            live.vt
                .feed(text.trim_end().replace('\n', "\r\n").as_bytes());
        };
        for (agent, menu) in [
            (Agent::Codex, CHOICE),
            (Agent::Codex, "2. Which shape?\n› 1. Circle\n  2. Star\n  3. Triangle\n  4. Other\n\n  enter submit   ⌃] skip   ⇧→ main prompt"),
            (Agent::Codex, "› 1. Circle\n  2. Star\n\n  enter submit\n  ⌃] skip\n  ⇧→ main prompt"),
            // Enter there would pick 「Upgrade tier」, a digit 「Buy more credits」.
            (Agent::Grok, GROK_LIMIT),
            (Agent::Claude, CHOICE),
            (Agent::Claude, PLAN),
            (Agent::Claude, OLD_PLAN),
        ] {
            lock(&shared).unwrap().workspace.agent_sessions[0].runtime = agent;
            draw(menu);
            let error = send_text(&shared, id, "stale", true, Some("old")).unwrap_err();
            assert!(not_typed_error(&error), "{agent:?}: {error}");
        }

        // A menu may open after the paste. The missing Enter must not make
        // the caller treat a partial send as safe to replay.
        draw("Type your answer:");
        send_text(&shared, id, "cur", false, Some("old")).unwrap();
        draw(CHOICE);
        let error =
            write_message_checked(&shared, &terminal, id, vec![b'\r'], false, |_, _| Ok(()))
                .unwrap_err();
        assert!(!not_typed_error(&error));
        draw(include_str!(
            "../../../../tests/fixtures/screens/claude/neg-choice-answered.txt"
        ));
        send_text(&shared, id, "rent", true, Some("old")).unwrap();
    });
}
