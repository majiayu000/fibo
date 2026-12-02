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
