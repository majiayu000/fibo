use super::*;

/// The candidate has staged a startup revision when it discovers the unreadable card.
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
         INSERT INTO session_content VALUES ('/test-bad-card.jsonl','','',0,'{','{}');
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
    assert!(error.contains("EOF while parsing"), "{error}");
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
    let Reply::Handoff { terminals } = receive::<Reply>(&mut handoff).unwrap() else {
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
    use fibo_platform::{process, shell::quote_posix, terminal};
    if !terminal::CAN_HAND_OVER {
        return;
    }
    let mut h = Host::measured();
    h.setup();
    let id = "closing";
    let marker = h.root.join("ignore-hangup");
    h.call(h.launch(
        id,
        &format!(
            "trap '' HUP; printf ready > {}; exec sleep 60",
            quote_posix(&marker.to_string_lossy())
        ),
    ))
    .unwrap();
    assert_eq!(wait_file(&marker), "ready");
    let pid = h.workspace().terminals[0].pid.unwrap();
    h.call(Request::Edit {
        request: None,
        edit: Edit::CreateTab {
            tab: Tab {
                id: "closing-tab".into(),
                space: "s".into(),
                title: String::new(),
                default_task: None,
                layout: Some(Layout::Leaf(id.into())),
            },
        },
    })
    .unwrap();
    let began = Instant::now();
    h.call(Request::Edit {
        request: Some(RequestId {
            client: "handoff-fixture".into(),
            id: "close-once".into(),
        }),
        edit: Edit::ClosePane {
            terminal: id.into(),
        },
    })
    .unwrap();
    assert!(process::exists(pid as i32), "close is asynchronous");
    let _next = super::restart_binding::take_over(&mut h);
    assert!(
        began.elapsed() < Duration::from_secs(5) && process::exists(pid as i32),
        "the PTY must have been handed over during its grace period"
    );
    let until = began + Duration::from_secs(11);
    while process::exists(pid as i32) {
        assert!(
            Instant::now() < until,
            "the next host left the closed PTY running"
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(h.workspace().terminal_tab(id).is_none());
}
