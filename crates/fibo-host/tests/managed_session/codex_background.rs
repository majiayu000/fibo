use super::*;
use fibo_core::status::{self, Status};

/// A Codex whose turn ended, its footer saying a command was left running, and that command
/// as its child with stdin closed. A rollout may or may not name the resolved command.
fn codex_left_running(h: &Host, pane: &str, command: &str, log_command: bool) {
    codex_background(h, pane, command, log_command, || "started".into());
}

fn codex_background(
    h: &Host,
    pane: &str,
    command: &str,
    log_command: bool,
    reply: impl FnOnce() -> String,
) {
    let logs = h.root.join("logs/codex");
    fs::create_dir_all(&logs).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let log = logs.join(format!("{id}.jsonl"));
    let cli = h.root.join("codex");
    if !cli.exists() {
        std::os::unix::fs::symlink("/bin/sh", &cli).unwrap();
    }
    let pid_file = h.root.join(format!("{pane}-codex-pid"));
    let bound = h.root.join(format!("{pane}-codex-bound"));
    let script = format!(
        "echo $$ > {}; CODEX_THREAD_ID={id} /bin/sh -c {} </dev/null & while [ ! -e {} ]; do /bin/sleep 0.1; done; printf '  1 background terminal running \\302\\267 /ps to view \\302\\267 /stop to close\\n'; read -r line",
        shell_quote(&pid_file.to_string_lossy()),
        shell_quote(command),
        shell_quote(&bound.to_string_lossy()),
    );
    h.call(h.launch(
        pane,
        &format!(
            "exec {} -c {}",
            shell_quote(&cli.to_string_lossy()),
            shell_quote(&script)
        ),
    ))
    .unwrap();
    let pid: u32 = wait_file(&pid_file).trim().parse().unwrap();
    // A real preview's URL is only known after its server has bound to port zero.
    let rows = [
        serde_json::json!({"type":"session_meta","payload":{"id":id,"cwd":"/tmp"}}),
        serde_json::json!({"type":"event_msg","timestamp":"2026-11-06T10:00:00Z","payload":{"type":"task_started","turn_id":"t1"}}),
        serde_json::json!({"type":"event_msg","timestamp":"2026-11-06T10:00:01Z","payload":{"type":"user_message","message":"start it"}}),
        serde_json::json!({"type":"response_item","timestamp":"2026-11-06T10:00:02Z","payload":{"type":"custom_tool_call","call_id":"c1","name":"exec","input":format!("text(await tools.exec_command({{cmd:{}}}));",serde_json::json!(command))}}),
        serde_json::json!({"type":"event_msg","timestamp":"2026-11-06T10:00:03Z","payload":{"type":"task_complete","last_agent_message":reply()}}),
    ];
    let transcript: String = rows
        .into_iter()
        .filter(|r| log_command || r["type"] != "response_item")
        .map(|r| format!("{r}\n"))
        .collect();
    fs::write(&log, transcript).unwrap();
    h.call(Request::Hook {
        runtime: Agent::Codex,
        pid,
        cli_session_id: id,
        transcript: log.to_string_lossy().into_owned(),
        ended: false,
        event: None,
        facts: Default::default(),
        terminal: Some(pane.into()),
        token: None,
        cwd: "/tmp".into(),
    })
    .unwrap();
    fs::write(&bound, "").unwrap();
}

/// #828: a live high port handed to the user, including after a host takeover.
#[test]
fn codex_handed_out_preview_is_reviewable_with_its_port() {
    check_preview("");
}

#[test]
fn codex_preview_at_the_end_of_a_long_reply_survives_takeover() {
    check_preview(&"长回复".repeat(600));
}

fn check_preview(prefix: &str) {
    let mut h = Host::start();
    h.setup();
    let output = h.root.join("preview-output");
    let web = h.root.join("www");
    fs::create_dir(&web).unwrap();
    let command = format!(
        "cd {} && exec python3 -u -m http.server 0 --bind 127.0.0.1 > {}",
        shell_quote(&web.to_string_lossy()),
        shell_quote(&output.to_string_lossy()),
    );
    let mut port = 0u16;
    codex_background(&h, "preview", &command, true, || {
        let banner = wait_file(&output);
        port = banner
            .split_once(" port ")
            .unwrap()
            .1
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        format!("{prefix}[打开网页](http://127.0.0.1:{port}/)")
    });
    let check = |h: &Host| {
        wait_for(h, "the preview's real process", |w| {
            w.current_agent("preview").is_some_and(|s| {
                w.content[&s.id]
                    .shells
                    .iter()
                    .any(|t| t.id.parse::<u32>().is_ok())
            })
        });
        let w = h.workspace();
        let s = w.current_agent("preview").unwrap();
        let now = fibo_core::content::now();
        assert_eq!(
            status::of(&w, s, now),
            Status::Review,
            "{:?}",
            w.content[&s.id].shells
        );
        assert_eq!(status::left_behind_detail(&w, s).unwrap().ports, [port]);
        assert!(!status::can_complete_review(&w, s, now));
        std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    };
    check(&h);
    let _next = take_over(&mut h);
    check(&h);
}

/// Two terminals of a shared daemon run the same command. A log hit alone would
/// give both processes to each session. Use a real interpreter whose env is readable.
#[test]
fn codex_background_commands_stay_with_their_thread() {
    let h = Host::start();
    h.setup();
    let command = "exec python3 -c 'import time; time.sleep(180) # same-828'";
    for pane in ["first", "second"] {
        codex_left_running(&h, pane, command, true);
    }
    wait_for(&h, "both commands to be found", |w| {
        ["first", "second"].iter().all(|pane| {
            w.current_agent(pane)
                .and_then(|s| w.content.get(&s.id))
                .is_some_and(|c| c.shells.iter().any(|t| t.job))
        })
    });
    let w = h.workspace();
    for pane in ["first", "second"] {
        let s = w.current_agent(pane).unwrap();
        let shells = &w.content[&s.id].shells;
        assert_eq!(shells.len(), 1, "{pane}: {shells:?}");
        let pid = shells[0].id.parse().unwrap();
        assert_eq!(
            fibo_platform::inspect::env_var(pid, "CODEX_THREAD_ID").as_ref(),
            Some(&s.cli_session_id)
        );
    }
}
fn shows(h: &Host, pane: &str) -> Option<Status> {
    let w = h.workspace();
    let s = w.current_agent(pane)?;
    Some(status::of(&w, s, fibo_core::content::now()))
}
fn wait_shows(h: &Host, pane: &str, want: Status) {
    let until = Instant::now() + Duration::from_secs(40);
    while shows(h, pane) != Some(want) {
        if Instant::now() >= until {
            let w = h.workspace();
            let c = w.current_agent(pane).and_then(|s| w.content.get(&s.id));
            panic!(
                "still {:?}, wanted {want:?}: {:?} {:?} {:?} {}",
                shows(h, pane),
                c.map(|c| c.turn),
                c.and_then(|c| c.background),
                c.map(|c| c.shells.clone()),
                c.map_or(String::new(), |c| c.signal_detail.clone()),
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}
fn take_over(h: &mut Host) -> tied::Tied {
    let next = fixture_command(&h.root)
        .env("MOORING_FIXTURE_TAKEOVER", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn_tied()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    while h.child.try_wait().unwrap().is_none() || h.call(Request::Workspace).is_err() {
        assert!(Instant::now() < until, "the takeover never finished");
        std::thread::sleep(Duration::from_millis(50));
    }
    next
}

/// Nothing tells a new host about a command Codex left running: its report is gone with the
/// old host, and a quiet screen stays quiet. Undoing `read_screens` fails the last wait.
#[test]
fn a_codex_command_left_running_stays_running_across_a_new_host() {
    let mut h = Host::start();
    h.setup();
    codex_left_running(&h, "job", "sleep 300; echo codex-job-7c1e", true);
    wait_shows(&h, "job", Status::Running);
    let _next = take_over(&mut h);
    wait_shows(&h, "job", Status::Running);
    let after = Instant::now() + Duration::from_secs(8);
    while Instant::now() < after {
        assert_eq!(shows(&h, "job"), Some(Status::Running));
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// A shared scan must give each session only the commands its own log started.
#[test]
fn a_codex_job_and_a_server_in_different_sessions_keep_their_own_status() {
    let h = Host::start();
    h.setup();
    // Below where any system starts handing out ports.
    let port = 22000 + (std::process::id() % 900) as u16;
    // `exec`: a fake CLI is a shell, so a shell left waiting on the server would be one more.
    let server = format!("exec python3 -m http.server {port} --bind 127.0.0.1");
    codex_left_running(&h, "srv", &server, true);
    codex_left_running(&h, "job", "sleep 300; echo codex-batched-job-c042", true);
    // Before the screen is read the turn already reads as over, so wait for the note too.
    let want = format!("后台留着 1 个服务 · 端口 {port}");
    let until = Instant::now() + Duration::from_secs(40);
    loop {
        let w = h.workspace();
        let left = (w.current_agent("srv")).and_then(|s| status::left_behind(&w, s));
        let job = w
            .current_agent("job")
            .and_then(|s| w.content.get(&s.id))
            .map(|c| c.shells.as_slice());
        // Wait for the host to classify both processes.
        if left.as_deref() == Some(want.as_str())
            && matches!(job, Some([task]) if task.job && task.port.is_none() && task.id.parse::<u32>().is_ok())
        {
            break;
        }
        assert!(Instant::now() < until, "server {left:?}, job {job:?}");
        std::thread::sleep(Duration::from_millis(200));
    }
    wait_shows(&h, "srv", Status::Review);
    wait_shows(&h, "job", Status::Running);
}

/// A preview missing from Codex's transcript is still a live process, but its footer
/// alone does not establish a job. A new host has only that same evidence.
#[test]
fn an_unmatched_codex_preview_does_not_keep_the_turn_running() {
    let mut h = Host::start();
    h.setup();
    let port = 23000 + (std::process::id() % 900) as u16;
    let server = format!("exec python3 -m http.server {port} --bind 127.0.0.1");
    codex_left_running(&h, "preview", &server, false);
    let check = |h: &Host| {
        wait_for(h, "a live preview and its recognized footer", |w| {
            std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).is_ok()
                && (w
                    .current_agent("preview")
                    .and_then(|s| w.content.get(&s.id)))
                .is_some_and(|c| c.shells.iter().any(|task| task.id == "screen"))
        });
        let w = h.workspace();
        let session = w.current_agent("preview").unwrap();
        assert_eq!(
            status::of(&w, session, fibo_core::content::now()),
            Status::Review
        );
        assert!(status::left_behind(&w, session).is_some());
    };
    check(&h);
    let _next = take_over(&mut h);
    check(&h);
}
