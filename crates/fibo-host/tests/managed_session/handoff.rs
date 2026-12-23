use super::*;

#[test]
fn the_candidate_checks_the_selected_instance_before_requesting_handoff() {
    use fibo_platform::local;
    let h = Host::start();
    h.setup();
    // The window selected A. While the candidate was preparing, B acquired
    // the same socket path. Observe Handoff without transferring any PTYs.
    let original = h.root.join("previous.sock");
    fs::rename(h.socket(), &original).unwrap();
    let listener = local::Listener::bind(h.socket()).unwrap();
    let (sent, observed) = std::sync::mpsc::channel();
    let observer = std::thread::spawn(move || {
        for _ in 0..3 {
            let mut stream = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            assert!(matches!(
                receive::<Request>(&mut stream).unwrap(),
                Request::Hello { major: MAJOR }
            ));
            send(
                &mut stream,
                CONTROL,
                &Reply::Hello {
                    major: MAJOR,
                    instance: "B".into(),
                    build: Default::default(),
                },
            )
            .unwrap();
            let handoff = match receive::<Request>(&mut stream) {
                Ok(Request::Handoff) => true,
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => false,
                other => panic!("unexpected handoff request: {other:?}"),
            };
            sent.send(handoff).unwrap();
        }
    });
    let home = h.root.join("candidate-home");
    fs::create_dir(&home).unwrap();
    let received = ["--takeover=A", "--takeover=B", "--takeover"].map(|mode| {
        let output = Command::new(env!("CARGO_BIN_EXE_fibo"))
            .env_clear()
            .env("HOME", &home)
            .env("PATH", "/usr/bin:/bin")
            .env("MOORING_NO_CLI_SETUP", "1")
            .env("MOORING_NO_SHELL_INTEGRATION", "1")
            .current_dir(&home)
            .args(["serve", "--runtime"])
            .arg(&h.root)
            .arg(mode)
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "stub must not complete the handoff"
        );
        observed
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| panic!("{mode}: {}", String::from_utf8_lossy(&output.stderr)))
    });
    observer.join().unwrap();
    fs::remove_file(h.socket()).unwrap();
    fs::rename(original, h.socket()).unwrap();
    assert_eq!(received, [false, true, true]);
    assert!(matches!(
        h.call(Request::Workspace),
        Ok(Reply::Workspace(_))
    ));
}

/// The candidate has staged a startup revision when it discovers cards the database will
/// not give it. One card that does not parse would only be passed over.
#[test]
fn a_takeover_rejected_after_staging_startup_leaves_database_and_pty_intact() {
    let mut h = Host::start();
    h.setup();
    h.call(h.launch("live", "exec cat")).unwrap();
    let db = rusqlite::Connection::open(h.root.join("workbench.sqlite")).unwrap();
    db.execute_batch(
        "INSERT INTO terminals VALUES ('not-handed','s','[]','/tmp',NULL,'Running',NULL,NULL);
         INSERT INTO agent_sessions VALUES ('bad-card','codex','bad','not-handed',1,NULL,
           'Open',NULL,NULL,0,'/tmp','/test-bad-card.jsonl');
         INSERT INTO log_files VALUES ('/test-bad-card.jsonl','codex',1,1,0,x'',0,'bad','/tmp',0);
         INSERT INTO session_content VALUES ('/test-bad-card.jsonl','','',0,'{}','{}');
         ALTER TABLE session_content RENAME COLUMN projection TO lost;
         DROP TABLE log_generations;",
    )
    .unwrap();
    let readback = || -> (i64, String, i64, i64, i64) {
        db.query_row(
            "SELECT revision,
                    (SELECT process_state FROM terminals WHERE id='not-handed'),
                    (SELECT is_current FROM agent_sessions WHERE id='bad-card'),
                    (SELECT count(*) FROM lost_agents WHERE terminal_id='not-handed'),
                    (SELECT count(*) FROM sqlite_master WHERE name='log_generations')
             FROM meta",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap()
    };
    let before = readback();
    let output = fixture_command(&h.root)
        .env("MOORING_FIXTURE_TAKEOVER", "1")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("no such column"), "{error}");
    assert!(h.child.try_wait().unwrap().is_none(), "the old host exited");
    let after = readback();
    eprintln!("startup database before: {before:?}, after: {after:?}");
    assert_eq!(after, before);

    h.call(Request::SendText {
        id: "live".into(),
        text: "still-serving-after-bad-card".into(),
        submit: true,
        session: None,
    })
    .unwrap();
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        let reply = h
            .call(Request::ReadScreen {
                id: "live".into(),
                rows: 24,
            })
            .unwrap();
        if matches!(reply, Reply::Text(text) if text.contains("still-serving-after-bad-card")) {
            break;
        }
        assert!(
            Instant::now() < until,
            "the original PTY stopped reading output"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn output_emitted_after_the_handoff_snapshot_stays_on_the_transferred_pty() {
    use fibo_platform::{local, shell::quote_posix, terminal};
    let mut h = Host::start();
    h.setup();
    let trigger = h.root.join("emit");
    let printed = h.root.join("printed");
    h.call(h.launch(
        "live",
        &format!(
            "printf 'before-snapshot\\n'; \
             while [ ! -f {} ]; do sleep 0.02; done; \
             printf 'after-snapshot\\n'; : > {}; exec cat",
            quote_posix(&trigger.to_string_lossy()),
            quote_posix(&printed.to_string_lossy())
        ),
    ))
    .unwrap();
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        let reply = h
            .call(Request::ReadScreen {
                id: "live".into(),
                rows: 24,
            })
            .unwrap();
        if matches!(reply, Reply::Text(text) if text.contains("before-snapshot")) {
            break;
        }
        assert!(Instant::now() < until, "the PTY pump never started");
        std::thread::sleep(Duration::from_millis(20));
    }

    let mut handoff = local::Stream::connect(h.socket()).unwrap();
    handoff
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    send(&mut handoff, CONTROL, &Request::Hello { major: MAJOR }).unwrap();
    assert!(matches!(
        receive::<Reply>(&mut handoff).unwrap(),
        Reply::Hello { .. }
    ));
    send(&mut handoff, CONTROL, &Request::Handoff).unwrap();
    let Reply::Handoff { terminals, .. } = receive::<Reply>(&mut handoff).unwrap() else {
        panic!("the old host did not start the handoff");
    };
    assert_eq!(terminals.len(), 1);
    loop {
        let (kind, _) = read_frame(&mut handoff).unwrap();
        if kind == READY {
            break;
        }
        assert_eq!(kind, SNAPSHOT);
    }
    let mut masters = terminal::receive_masters(&handoff, terminals.len()).unwrap();
    let master = masters.pop().unwrap();
    fs::write(trigger, "").unwrap();
    let until = Instant::now() + Duration::from_secs(3);
    while !printed.exists() {
        assert!(Instant::now() < until, "the child did not write the marker");
        std::thread::sleep(Duration::from_millis(20));
    }
    // Allow the old pump to wake up while the injected receiver still withholds ACK.
    std::thread::sleep(Duration::from_millis(350));
    write_frame(&mut handoff, ACK, b"taken").unwrap();
    assert!(h.child.wait().unwrap().success());

    let mut reader = master.reader().unwrap();
    let mut buf = [0; 1024];
    let result = reader.next(&mut buf, Some(Duration::from_secs(1))).unwrap();
    eprintln!("transferred PTY read after ACK: {result:?}");
    let terminal::Read::Data(n) = result else {
        panic!("the old host consumed the bytes after its last snapshot");
    };
    assert!(String::from_utf8_lossy(&buf[..n]).contains("after-snapshot"));
}

#[test]
fn takeover_finishes_the_grace_period_of_a_closed_pty() {
    use fibo_core::layout::Layout;
    use fibo_platform::{inspect, process, shell::quote_posix, terminal};
    if !terminal::CAN_HAND_OVER {
        return;
    }
    let mut h = Host::measured();
    h.setup();
    let shell_ready = h.root.join("shell-ready");
    let child_ready = h.root.join("child-ready");
    let child_command = format!(
        "trap '' HUP; printf '%s' \"$$\" > {}; exec sleep 60",
        quote_posix(&child_ready.to_string_lossy())
    );
    for (id, command) in [
        (
            "closing",
            format!(
                "trap '' HUP; printf ready > {}; exec sleep 60",
                quote_posix(&shell_ready.to_string_lossy())
            ),
        ),
        (
            "closing-with-child",
            format!(
                "trap 'exit 0' HUP; /bin/sh -c {} </dev/null >/dev/null 2>&1 & wait",
                quote_posix(&child_command)
            ),
        ),
    ] {
        h.call(h.launch(id, &command)).unwrap();
        h.call(Request::Edit {
            request: None,
            edit: Edit::CreateTab {
                tab: Tab {
                    id: format!("{id}-tab"),
                    space: "s".into(),
                    title: String::new(),
                    default_task: None,
                    layout: Some(Layout::Leaf(id.into())),
                },
            },
        })
        .unwrap();
    }
    assert_eq!(wait_file(&shell_ready), "ready");
    let child: u32 = wait_file(&child_ready).parse().unwrap();
    let child_birth = inspect::started_micros(child).unwrap();
    let current = h.workspace();
    let pid = |id| {
        current
            .terminals
            .iter()
            .find(|t| t.id == id)
            .unwrap()
            .pid
            .unwrap()
    };
    let live_shell = pid("closing");
    let exiting_shell = pid("closing-with-child");
    assert!(process::group_members(exiting_shell as i32).contains(&child));
    let began = Instant::now();
    for id in ["closing", "closing-with-child"] {
        h.call(Request::Edit {
            request: (id == "closing").then(|| RequestId {
                client: "handoff-fixture".into(),
                id: id.into(),
            }),
            edit: Edit::ClosePane {
                terminal: id.into(),
            },
        })
        .unwrap();
    }
    // The unnamed edit has its own local receipt too, without changing its native reply.
    let db = rusqlite::Connection::open(h.root.join("workbench.sqlite")).unwrap();
    let durable: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM close_requests WHERE json_array_length(targets,'$.plans')=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(durable, 2);
    drop(db);
    while process::exists(exiting_shell as i32) {
        assert!(
            began.elapsed() < Duration::from_secs(3),
            "shell did not handle HUP"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let _next = super::restart_binding::take_over(&mut h);
    assert!(
        began.elapsed() < Duration::from_secs(5)
            && process::exists(live_shell as i32)
            && process::exists(child as i32),
        "the host must have taken over during its grace period"
    );
    let until = began + Duration::from_secs(11);
    while process::exists(live_shell as i32) || process::exists(child as i32) {
        if Instant::now() >= until {
            if inspect::started_micros(child) == Some(child_birth) {
                process::kill(child as i32);
            }
            panic!("the next host left a closed process running");
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(h.workspace().tabs.is_empty());
}

#[test]
fn takeover_keeps_program_reports_for_the_original_pty() {
    if !fibo_platform::terminal::CAN_HAND_OVER {
        return;
    }
    let mut h = Host::start();
    h.setup();
    h.call(h.launch(
        "live",
        r#"printf '\033]7501;id=build:state=working:progress=30\007\033]7501;id=approval:state=blocked:kind=question\007'
          read -r choice
          printf '\033]7501;id=approval:state=clear\007receipt:%s\n' "$choice"
          exec cat"#,
    ))
    .unwrap();
    let report_until = |h: &Host, state: &str| {
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let report = recognition(h).terminal_reports.remove("live");
            if let Some(report) = report.filter(|report| report.state == state) {
                break report;
            }
            assert!(Instant::now() < deadline, "missing {state} report");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let before = report_until(&h, "blocked");
    let previous_pid = h.workspace().terminals[0].pid.unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert!(fibo_core::content::now() > before.since);

    let _next = super::restart_binding::take_over(&mut h);
    assert_eq!(h.workspace().terminals[0].pid, Some(previous_pid));
    assert_eq!(
        recognition(&h).terminal_reports.get("live"),
        Some(&before),
        "the program is still blocked and should keep its original since time"
    );
    h.call(Request::SendText {
        id: "live".into(),
        text: "fixture-choice".into(),
        submit: true,
        session: None,
    })
    .unwrap();
    let revealed = report_until(&h, "working");
    assert_eq!(revealed.progress, Some(30));
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let reply = h
            .call(Request::ReadScreen {
                id: "live".into(),
                rows: 24,
            })
            .unwrap();
        if matches!(reply, Reply::Text(text) if text.contains("receipt:fixture-choice")) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the original PTY never received input"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_takeover_rediscovers_quiet_startup_prompts_but_refuses_the_old_buttons() {
    let mut host = Host::start();
    host.setup();
    for (id, screen) in [
        (
            "trust",
            include_str!("../fixtures/screens/claude/trust-real.txt"),
        ),
        (
            "update",
            include_str!("../fixtures/screens/codex/update-real.txt"),
        ),
    ] {
        let page = host.root.join(id);
        fs::write(&page, screen).unwrap();
        let cmd = format!(
            "cat {}; read -r answer",
            shell_quote(&page.to_string_lossy())
        );
        let mut launch = host.launch(id, &cmd);
        if let Request::Launch { cols, rows, .. } = &mut launch {
            *cols = 100;
            *rows = 30;
        }
        host.call(launch).unwrap();
    }

    let prompts = |host: &Host| {
        wait_for(host, "one of the silent screens wasn't checked", |_| {
            let seen = recognition(host);
            seen.terminal_trust.contains_key("trust") && seen.terminal_update.contains_key("update")
        });
        let w = host.workspace();
        let cards =
            fibo_core::remote_cards::cards(&w, &recognition(host), fibo_core::content::now());
        ["trust", "update"].map(|id| {
            let card = cards.iter().find(|c| c.id == id).unwrap();
            assert_eq!(card.status.as_deref(), Some("waiting"));
            assert!(card.needs_you && card.session.is_none());
            let pid = w
                .terminals
                .iter()
                .find(|t| t.id == id)
                .unwrap()
                .pid
                .unwrap();
            (pid, card.clone())
        })
    };
    let before = prompts(&host);
    host.child = super::restart_binding::take_over(&mut host);
    for ((pid, old), (current, new)) in before.into_iter().zip(prompts(&host)) {
        assert_eq!(pid, current);
        assert_eq!(old.trust, new.trust);
        assert_eq!(old.update, new.update);
        assert!(old.wait_instance.is_some() && new.wait_instance.is_some());
        assert_ne!(old.wait_instance, new.wait_instance);
        let answer = match old.trust {
            Some(t) => FirstAnswer::Trust {
                folder: t.folder,
                trust: false,
            },
            None => {
                assert!(old.update.is_some());
                FirstAnswer::Update { update: false }
            }
        };
        assert!(host
            .call(Request::AnswerFirst {
                id: old.id,
                instance: old.wait_instance,
                answer,
            })
            .is_err());
    }
}
