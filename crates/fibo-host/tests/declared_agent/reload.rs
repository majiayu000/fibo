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

#[test]
fn an_older_reload_cannot_publish_over_a_new_quota_source() {
    use std::{io::Write, os::unix::fs::OpenOptionsExt, sync::mpsc, thread};

    let h = Host::start_bare();
    let before = h.recognition().plugins_revision;
    assert!(matches!(h.call(Request::Quotas).unwrap(), Reply::Quotas(q) if q.is_empty()));
    let plugin = h.root.join("plugins/q");
    fs::create_dir_all(&plugin).unwrap();
    let manifest = plugin.join("plugin.json");
    assert!(Command::new("mkfifo")
        .arg(&manifest)
        .status()
        .unwrap()
        .success());
    let socket = h.root.join("workbench.sock");
    let first = thread::spawn(move || rpc(&socket, &Request::ReloadPlugins));

    // The old manifest is open in the first reader. Hold back EOF while the file
    // at its path is replaced, just as an install can replace a plugin directory.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut old = loop {
        match fs::File::options()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&manifest)
        {
            Ok(writer) => break writer,
            Err(e) if e.raw_os_error() == Some(libc::ENXIO) && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("first reload did not open the manifest: {e}"),
        }
    };
    old.write_all(br#"{"api":1,"id":"q","name":"Q","provides":["agent"]}"#)
        .unwrap();
    fs::remove_file(&manifest).unwrap();
    fs::write(
        &manifest,
        r#"{"api":1,"id":"q","name":"Q","provides":["quota"]}"#,
    )
    .unwrap();
    let reading = h.root.join("reading.json");
    fs::write(&reading, r#"{"used":37}"#).unwrap();
    let source = serde_json::json!({"api":1, "sources":[{
        "agent":"claude", "file":reading, "windows":[{"minutes":300,"used":"/used"}]
    }]});
    fs::write(plugin.join("quota.json"), source.to_string()).unwrap();

    let socket = h.root.join("workbench.sock");
    let (done, finished) = mpsc::channel();
    let second = thread::spawn(move || {
        let result = rpc(&socket, &Request::ReloadPlugins);
        let _ = done.send(());
        result
    });
    // Without serialization the second reply arrives here and the first then
    // overwrites its source. A serialized reader waits, but status must stay live.
    let _ = finished.recv_timeout(Duration::from_millis(400));
    let during = h.recognition().plugins_revision;
    drop(old);
    for request in [first, second] {
        assert!(matches!(request.join().unwrap().unwrap(), Reply::Ok));
    }
    assert_eq!(h.recognition().plugins_revision, before + 2);
    let Reply::Quotas(all) = h.call(Request::Quotas).unwrap() else {
        panic!("not quotas")
    };
    assert!(
        matches!(all.as_slice(), [(Agent::Claude, q)] if q.windows[0].used == 37),
        "{all:?}"
    );
    assert_eq!(during, before);
}

/// This process has no such CLI. Only the target's declaration changes,
/// including the case where the key and executable stay exactly the same.
#[test]
fn desktop_agent_choices_and_commands_follow_the_target_across_reload() {
    let h = Host::start(declaration(true));
    let fake = Agent::from_key("fake");
    assert!(fake.spec().is_none());
    let choices = || {
        let Reply::AgentChoices { agents, .. } = h.call(Request::AgentChoices).unwrap() else {
            panic!("missing target declarations")
        };
        agents.into_iter().find(|a| a.agent == fake)
    };
    assert_eq!(choices().unwrap().name, "Fake CLI");
    let resolve = |id: Option<&str>| {
        h.call(Request::AgentCommand {
            agent: fake,
            resume: id.map(str::to_owned),
        })
    };
    assert!(
        matches!(resolve(None).unwrap(), Reply::AgentCommand {command, ..} if command == "fake-cli")
    );
    assert!(resolve(Some("missing")).is_err());

    let row = serde_json::json!({"sid":"earlier","cwd":"/tmp","role":"user","content":"old ask"});
    fs::write(h.root.join("logs/fake/old.jsonl"), format!("{row}\n")).unwrap();
    h.wait("no conversation to resume", |h| {
        h.workspace()
            .agent_sessions
            .iter()
            .any(|s| s.runtime == fake && s.cli_session_id == "earlier")
    });
    let session = h
        .workspace()
        .agent_sessions
        .into_iter()
        .find(|s| s.runtime == fake && s.cli_session_id == "earlier")
        .unwrap();
    let file = h.root.join("agents/fake.json");
    let mut spec: serde_json::Value = serde_json::from_str(&declaration(true)(&h.root)).unwrap();
    spec["api"] = 2.into();
    spec["name"] = "Updated CLI".into();
    spec["input_hint"] = serde_json::json!(["Ask the target"]);
    spec["start"] = "fake-cli --target {uuid}".into();
    spec["resume"] = "fake-cli --target-resume {id}".into();
    fs::write(&file, spec.to_string()).unwrap();
    assert!(matches!(h.call(Request::ReloadPlugins).unwrap(), Reply::Ok));

    let choice = choices().unwrap();
    assert_eq!(choice.name, "Updated CLI");
    assert_eq!(choice.executable, "fake-cli");
    assert_eq!(choice.input_hint, ["Ask the target"]);
    assert!(!serde_json::to_string(&choice).unwrap().contains("--target"));
    let Reply::AgentCommand { command, argv } = resolve(None).unwrap() else {
        panic!("missing command")
    };
    let uuid = command.strip_prefix("fake-cli --target ").unwrap();
    uuid::Uuid::parse_str(uuid).unwrap();
    assert!(argv.iter().any(|arg| arg.contains(&command)));
    let Reply::AgentCommand { command, argv } = resolve(Some(&session.id)).unwrap() else {
        panic!("missing resume")
    };
    assert_eq!(
        command,
        format!("fake-cli --target-resume {}", shell_quote("earlier"))
    );
    assert!(argv.iter().any(|arg| arg.contains(&command)));

    fs::remove_file(file).unwrap();
    assert!(matches!(h.call(Request::ReloadPlugins).unwrap(), Reply::Ok));
    assert!(choices().is_none());
    assert!(resolve(None).is_err());
    assert!(resolve(Some(&session.id)).is_err());
    assert!(h.workspace().terminals.is_empty());
}
