use super::*;

#[test]
fn a_reload_keeps_new_log_roots_when_flushing_the_old_watch_fails() {
    let h = Host::start(declaration(true));
    h.wait("the initial watch did not finish", |h| {
        h.recognition().phase == RecognitionPhase::Healthy
    });

    let retained = h.root.join("logs/fake");
    let extra = h.root.join("logs/extra");
    fs::create_dir(&extra).unwrap();
    let plugin = h.root.join("plugins/extra");
    fs::create_dir_all(&plugin).unwrap();
    fs::write(
        plugin.join("plugin.json"),
        r#"{"api":1,"id":"extra","name":"Extra","provides":["agent"]}"#,
    )
    .unwrap();
    let mut spec: serde_json::Value = serde_json::from_str(&declaration(true)(&h.root)).unwrap();
    spec["id"] = "extra".into();
    spec["executable"] = "extra-cli".into();
    spec["transcripts"]["root"] = serde_json::json!(extra);
    fs::write(plugin.join("agent.json"), spec.to_string()).unwrap();

    let put_log = |root: &Path, sid: &str| {
        let row = serde_json::json!({"sid":sid,"cwd":"/tmp","role":"user","content":sid});
        fs::write(root.join(format!("{sid}.jsonl")), format!("{row}\n")).unwrap();
    };
    let mut db = rusqlite::Connection::open(h.root.join("workbench.sqlite")).unwrap();
    let indexed = |sid: &str| {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM log_files WHERE cli_id=?1)",
            [sid],
            |r| r.get::<_, bool>(0),
        )
        .unwrap()
    };
    put_log(&extra, "new-root-before-reload");
    put_log(&retained, "old-root-before-reload");
    h.wait("the live watch never indexed the retained root", |_| {
        indexed("old-root-before-reload")
    });
    assert!(!indexed("new-root-before-reload"));
    // Healthy is published before startup finishes. Let the ordinary live batch and
    // any deferred cursor flush finish so the next write attempt is from the reload.
    std::thread::sleep(Duration::from_millis(1300));

    let mut stream = UnixStream::connect(h.root.join("workbench.sock")).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    send(&mut stream, CONTROL, &Request::Hello { major: MAJOR }).unwrap();
    let _: Reply = receive(&mut stream).unwrap();
    send(&mut stream, CONTROL, &Request::WatchRecognition).unwrap();
    let Reply::Recognition(before) = receive(&mut stream).unwrap() else {
        panic!("expected the prior watch status");
    };

    let lock = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    assert!(matches!(h.call(Request::ReloadPlugins).unwrap(), Reply::Ok));

    // Keep the writer locked until the failure is observed. The flush and the attempt
    // to persist its error can each wait for SQLite's busy timeout.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "the reload did not encounter the write lock"
        );
        stream.set_read_timeout(Some(remaining)).unwrap();
        let Reply::Recognition(status) =
            receive(&mut stream).expect("the reload did not report the SQLite write lock")
        else {
            panic!("expected log recognition status");
        };
        if status.plugins_revision > before.plugins_revision
            && status.phase == RecognitionPhase::Interrupted
            && status.detail.contains("database is locked")
        {
            eprintln!("the reload was interrupted by the SQLite writer");
            break;
        }
    }
    lock.rollback().unwrap();

    let indexed = |sid: &str| {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM log_files WHERE cli_id=?1)",
            [sid],
            |r| r.get::<_, bool>(0),
        )
        .unwrap()
    };
    put_log(&retained, "old-root-after-reload");
    h.wait(
        "the subscription did not resume indexing its old root",
        |h| indexed("old-root-after-reload") && h.recognition().phase == RecognitionPhase::Healthy,
    );
    assert!(
        indexed("new-root-before-reload"),
        "the old root resumed, but the new root from the acknowledged reload was never scanned"
    );
    put_log(&extra, "new-root-after-reload");
    h.wait("the new root was scanned but was not watched", |_| {
        indexed("new-root-after-reload")
    });
}
