use super::*;
use rusqlite::Connection;

#[test]
fn a_failed_handoff_keeps_the_previous_hosts_database_state() {
    let mut host = Host::start();
    host.setup();
    host.call(host.launch("live", "exec cat")).unwrap();
    let pid = host.workspace().terminals[0].pid;
    let db = Connection::open(host.root.join("workbench.sqlite")).unwrap();
    let schema = "DROP TABLE requests; DROP TABLE log_backfill;
         DROP TABLE seen_turns; DROP TABLE agent_starts;";
    db.execute_batch(schema).unwrap();
    // The old host has no copy of this terminal. The new host will encounter
    // cards the database will not give it after reading the workspace and before sending ACK.
    db.execute_batch(
        "INSERT INTO terminals VALUES ('unhanded','s','[\"/bin/sh\"]','/tmp',NULL,'Running',NULL,NULL);
         INSERT INTO agent_sessions VALUES ('agent','Codex','cli','unhanded',1,NULL,'Open',NULL,NULL,1,'/tmp','log');
         INSERT INTO log_files VALUES ('log','codex',0,0,0,x'',0,'cli','/tmp',1);
         INSERT INTO session_content VALUES ('log','Probe','Idle',1,'{}','{}');
         ALTER TABLE session_content RENAME COLUMN projection TO lost;",
    )
    .unwrap();
    let database_state = || {
        db.query_row(
            "SELECT meta.revision, terminals.process_state, terminals.error,
                    agent_sessions.is_current, (SELECT count(*) FROM lost_agents)
             FROM meta, terminals JOIN agent_sessions ON terminal_id=terminals.id
             WHERE terminals.id='unhanded'",
            [],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, bool>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            },
        )
        .unwrap()
    };
    let before = database_state();
    let replacement = fixture_command(&host.root)
        .env("MOORING_FIXTURE_TAKEOVER", "1")
        .output()
        .unwrap();
    assert!(!replacement.status.success());
    let stderr = String::from_utf8_lossy(&replacement.stderr);
    assert!(stderr.contains("no such column"), "{stderr}");
    assert!(host.child.try_wait().unwrap().is_none());
    assert_eq!(database_state(), before);
    assert_eq!(extra_tables(&db), 0, "no schema written by the replacement");
    assert_live(&host, "after-failed-handoff", pid);
}

#[test]
fn a_recovery_write_failure_after_ack_does_not_drop_the_pty() {
    let mut host = Host::start();
    host.setup();
    host.call(host.launch("live", "exec cat")).unwrap();
    let pid = host.workspace().terminals[0].pid;
    let db = Connection::open(host.root.join("workbench.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(2)).unwrap();
    db.execute_batch(
        "DROP TABLE requests; DROP TABLE log_backfill;
         DROP TABLE seen_turns; DROP TABLE agent_starts;
         CREATE TRIGGER recovery_blocked BEFORE UPDATE ON meta
         BEGIN SELECT RAISE(ABORT, 'write injection'); END;",
    )
    .unwrap();
    let stderr = host.root.join("replacement.log");
    let mut replacement = fixture_command(&host.root)
        .env("MOORING_FIXTURE_TAKEOVER", "1")
        .stdout(Stdio::null())
        .stderr(fs::File::create(&stderr).unwrap())
        .spawn_tied()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(
            replacement.try_wait().unwrap().is_none(),
            "{}",
            fs::read_to_string(&stderr).unwrap()
        );
        if fs::read_to_string(&stderr)
            .unwrap()
            .contains("persist handoff recovery failed")
        {
            break;
        }
        assert!(Instant::now() < deadline, "replacement did not try to save");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(host.child.wait().unwrap().success());
    host.child = replacement;
    assert_eq!(
        extra_tables(&db),
        0,
        "the failed recovery also rolled back schema"
    );
    db.execute_batch("DROP TRIGGER recovery_blocked").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while host.call(Request::Workspace).is_err() {
        assert!(host.child.try_wait().unwrap().is_none());
        assert!(Instant::now() < deadline, "replacement did not recover");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_live(&host, "after-write-error", pid);
    assert_eq!(extra_tables(&db), 4, "replacement initialized the schema");
}

fn extra_tables(db: &Connection) -> i64 {
    db.query_row(
        "SELECT count(*) FROM sqlite_master
         WHERE type='table' AND name IN ('requests','log_backfill','seen_turns','agent_starts')",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

fn assert_live(host: &Host, text: &str, pid: Option<u32>) {
    let (mut stream, mut vt, writable) = host.attach("live", true);
    assert!(writable);
    send(
        &mut stream,
        CONTROL,
        &Request::Input {
            bytes: format!("{text}\n").into_bytes(),
            lossy: false,
        },
    )
    .unwrap();
    read_until(&mut stream, &mut vt, text);
    assert_eq!(host.workspace().terminals[0].pid, pid);
}
