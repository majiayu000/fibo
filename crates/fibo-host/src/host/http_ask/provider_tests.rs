//! Exercise the real adapter, loopback HTTP and dispatcher. Isolate the global
//! agent registry and process-owned port from all other tests in this binary.
use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;

#[test]
fn only_the_displayed_request_can_receive_one_post() {
    let test = "host::http_ask::provider_tests::only_the_displayed_request_can_receive_one_post";
    let Ok(mode) = std::env::var("FIBO_TEST_ASK_CHILD") else {
        for redraw in [
            "quiet",
            "busy",
            "same",
            "generic",
            "kind",
            "reverse",
            "other",
            "edit",
            "nested-read",
            "nested-edit",
        ] {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test, "--nocapture"])
                .env("FIBO_TEST_ASK_CHILD", redraw)
                .env("OPENCODE_SERVER_PASSWORD", "loopback-test")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&child.stdout);
            assert!(
                child.status.success() && stdout.contains("1 passed"),
                "{redraw}: {stdout} {}",
                String::from_utf8_lossy(&child.stderr)
            );
        }
        return;
    };
    let root = std::env::temp_dir().join(format!("fibo-ask-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("opencode.json"),
        include_str!("../../../../../plugins/opencode/agent.json"),
    )
    .unwrap();
    assert!(fibo_core::agent::install_from(&root, &root));
    let agent = Agent::from_executable("opencode").unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let state = Arc::new(AtomicUsize::new(1));
    let (tx, requests) = mpsc::channel();
    let (resume, rx) = mpsc::channel();
    let (before, after, next_file) = match mode.as_str() {
        "kind" => ("Read", "Edit", "project.txt"),
        "reverse" => ("Edit", "Read", "project.txt"),
        "other" => ("Edit", "Read", "notes.txt"),
        "edit" => ("Edit", "Edit", "notes.txt"),
        "nested-read" => ("Read", "Read", "src/project.txt"),
        "nested-edit" => ("Edit", "Edit", "src/project.txt"),
        _ => ("", "", ""),
    };
    let file_prompt = !before.is_empty();
    let worker = {
        let state = state.clone();
        thread::spawn(move || {
            let respond = |mut stream: std::net::TcpStream, body: &str| {
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            };
            let mut pending = None;
            while state.load(Ordering::SeqCst) != 0 {
                if rx.try_recv().is_ok() {
                    respond(pending.take().unwrap(), "true");
                }
                let (mut stream, _) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(e) => panic!("{e}"),
                };
                // On Windows an accepted stream inherits the listener's nonblocking
                // mode. Accept can finish before the client writes its request.
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut buf = [0; 4096];
                let n = stream.read(&mut buf).unwrap();
                let sent = String::from_utf8_lossy(&buf[..n]);
                let number = state.load(Ordering::SeqCst);
                if sent.starts_with("GET /permission ") {
                    let body = if file_prompt {
                        let (verb, file) = if number == 8 {
                            (after, next_file)
                        } else {
                            (before, "project.txt")
                        };
                        let kind = verb.to_ascii_lowercase();
                        format!(
                            r#"[{{"id":"per_{number}","sessionID":"ses","permission":"{kind}","patterns":["{file}"],"metadata":{{"filePath":"/demo/{file}"}}}}]"#
                        )
                    } else {
                        // The next command is also a suffix of the previous one.
                        let command = if number == 8 { "same" } else { "echo same" };
                        format!(
                            r#"[{{"id":"per_{number}","sessionID":"ses","permission":"bash","metadata":{{"command":"{command}"}}}}]"#
                        )
                    };
                    respond(stream, &body);
                } else {
                    tx.send(sent.lines().next().unwrap().to_owned()).unwrap();
                    assert!(pending.replace(stream).is_none(), "only one POST");
                }
            }
        })
    };
    let (mut host, dir) = crate::host::tests::fixture();
    let mut session = crate::host::tests::session("ses", 1, Some("t"), true);
    session.runtime = agent;
    host.workspace.agent_sessions = vec![session.into()];
    host.workspace
        .content
        .insert("ses".into(), Arc::new(Content::default()));
    host.bind_process(std::process::id(), "t", "ses");
    let file_menu = format!("┃  △ Permission required\n┃  → {before} project.txt\n┃   Allow once   Allow always   Reject\n");
    let menu = if file_prompt {
        file_menu.as_str()
    } else if mode == "generic" {
        "┃  △ Permission required\n┃  Read outside workspace\n┃   Allow once   Always allow   Reject\n"
    } else {
        "┃  △ Permission required\n┃  $ echo same\n┃   Allow once   Allow always   Reject\n"
    };
    let screen = || crate::screen_rules::explain(crate::screen_rules::rules(agent), menu);
    // OpenCode can keep drawing every 80 ms, never reaching the quiet screen check.
    let read_file = "┃  △ Permission required\n┃  → Read notes.txt\n┃   Allow once   Allow always   Reject    ctrl+f fullscreen  ⇆ select  enter confi\n";
    assert!(!host.busy_permission_changed("t", "running"));
    assert!(!host.busy_permission_changed("t", "→ Read notes.txt"));
    assert!(!host.busy_permission_changed("unbound", read_file));
    assert!(
        host.busy_permission_changed("t", read_file),
        "first busy permission"
    );
    host.set_screen_wait("t", Some(screen())).unwrap();
    assert!(
        !host.busy_permission_changed("t", menu),
        "unchanged spinner frame"
    );
    assert!(
        !host.busy_permission_changed("t", "  \n"),
        "partial repaint"
    );
    assert!(
        host.busy_permission_changed("t", read_file),
        "different request"
    );
    assert!(
        host.busy_permission_changed("t", "running"),
        "permission disappeared"
    );
    let shared = Arc::new(Mutex::new(host));
    let read = || {
        Host::read_http_ask(&shared, "t", None).join().unwrap();
        let host = lock(&shared).unwrap();
        let shown = host.http_approval("t").unwrap();
        let expected = if file_prompt {
            "/demo/project.txt"
        } else {
            "echo same"
        };
        assert_eq!(shown.subject, expected);
        let instance = shown.instance.unwrap();
        assert_eq!(
            host.snapshot().content["ses"].wait_instance.as_deref(),
            Some(instance.as_str())
        );
        Request::AnswerInstance {
            instance,
            answer: ApprovalAnswer {
                id: "t".into(),
                target: host.approval_target("t"),
                question: shown.question,
                subject: Some(shown.subject),
                detail: Some(shown.detail),
                allow: true,
                ..Default::default()
            },
        }
    };
    let event = || {
        let host = lock(&shared).unwrap();
        host.snapshot().content["ses"].event_key(fibo_core::hook::Event::Waiting)
    };
    let screen_event = event();
    let commits = lock(&shared).unwrap().store.count_commits();
    let _ = read();
    assert_eq!(event(), screen_event, "the provider confirms the screen");
    {
        let mut host = lock(&shared).unwrap();
        let revision = host.workspace.revision;
        host.http_ask_read(&shared, "t", false).unwrap();
        host.http_ask_read(&shared, "t", false).unwrap();
        assert!(host.http_ask("t").is_none());
        assert_eq!(host.workspace.revision, revision + 1);
        assert_eq!(commits.load(Ordering::SeqCst), 0);
    }
    let first = read();
    assert_eq!(event(), screen_event, "the same question after a re-read");
    if mode == "kind" {
        let mut host = lock(&shared).unwrap();
        let instance = host.http_approval("t").unwrap().instance;
        for suffix in ["    ctrl+f fullscreen", "    ctrl+f", ""] {
            let clipped = format!("{}{suffix}\n", menu.trim_end());
            assert!(!host.busy_permission_changed("t", &clipped));
            let seen = crate::screen_rules::explain(crate::screen_rules::rules(agent), &clipped);
            host.set_screen_wait("t", Some(seen)).unwrap();
            assert_eq!(host.http_approval("t").unwrap().instance, instance);
        }
    }
    state.store(2, Ordering::SeqCst);
    assert!(client::dispatch(&shared, first.clone()).is_err());
    let second = read();
    let second_event = event();
    assert_ne!(second_event, screen_event, "same wording, new provider id");
    assert!(
        matches!((&first,&second),(Request::AnswerInstance{instance:a,..},Request::AnswerInstance{instance:b,..}) if a!=b)
    );
    assert!(client::dispatch(&shared, first).is_err());
    let sender = shared.clone();
    let request = second.clone();
    let reply = thread::spawn(move || client::dispatch(&sender, request));
    assert_eq!(
        requests.recv_timeout(Duration::from_secs(3)).unwrap(),
        "POST /permission/per_2/reply HTTP/1.1"
    );
    assert!(
        client::dispatch(&shared, second.clone()).is_err(),
        "the POST is still pending"
    );
    {
        let mut host = lock(&shared).unwrap();
        let mut next = host.workspace.clone();
        assert!(
            !host.busy_permission_changed("t", read_file),
            "POST in flight"
        );
        Arc::make_mut(next.content.get_mut("ses").unwrap()).turn_key = "learned-later".into();
        assert!(!host.permission_gained_turn("t", &next), "POST in flight");
        host.commit(next).unwrap();
    }
    assert_eq!(
        event(),
        second_event,
        "the turn id arrives after the prompt"
    );
    Host::read_http_ask(&shared, "t", None).join().unwrap();
    assert!(
        lock(&shared).unwrap().http_approval("t").is_none(),
        "the same provider id is still in flight after the turn becomes known"
    );
    if mode == "quiet" {
        {
            let mut host = lock(&shared).unwrap();
            host.set_screen_wait("t", None).unwrap();
            host.http_ask_read(&shared, "t", false).unwrap();
            host.set_screen_wait("t", Some(screen())).unwrap();
        }
        Host::read_http_ask(&shared, "t", None).join().unwrap();
        assert!(
            lock(&shared).unwrap().http_approval("t").is_none(),
            "a redraw cannot rearm a POST"
        );
    }
    let follow = |tail: &str| {
        lock(&shared)
            .unwrap()
            .follow_notification(&shared, "t", tail)
    };
    assert!(follow(menu).is_none(), "a pending POST is not an answer");
    if mode == "busy" {
        // The provider already moved on, but its reply to our POST is still pending.
        state.store(8, Ordering::SeqCst);
        Host::read_http_ask(&shared, "t", None).join().unwrap();
        assert!(
            lock(&shared).unwrap().http_approval("t").is_none(),
            "old menu while the POST is pending"
        );
        assert!(follow(menu).is_none());
    }
    resume.send(()).unwrap();
    assert!(matches!(reply.join().unwrap(), Ok(Reply::Ok)));
    assert!(client::dispatch(&shared, second).is_err());
    assert!(
        !lock(&shared).unwrap().busy_permission_changed("t", menu),
        "a spinning answered menu must not rearm the request"
    );
    // The turn arrived while the provider held the POST. Only a different
    // request from the same provider can become actionable on a busy screen.
    follow(menu)
        .expect("late turn, same session")
        .join()
        .unwrap();
    assert!(lock(&shared).unwrap().http_approval("t").is_none());
    if mode == "busy" || mode == "quiet" || file_prompt {
        let before_change = event();
        state.store(8, Ordering::SeqCst);
        // The API has advanced but the last frame still belongs to the first prompt.
        follow(menu).unwrap().join().unwrap();
        assert!(
            lock(&shared).unwrap().http_approval("t").is_none(),
            "old menu, new request"
        );
        assert_eq!(before_change, event());
        if mode == "quiet" {
            Host::read_http_ask(&shared, "t", None).join().unwrap();
            assert!(
                lock(&shared).unwrap().http_approval("t").is_none(),
                "settled old menu, new request"
            );
        }
        let next = if file_prompt {
            menu.replace(before, after)
                .replace("project.txt", next_file)
        } else {
            menu.replace("echo same", "same")
        };
        follow(&next).unwrap().join().unwrap();
        assert_ne!(second_event, event());
        if mode == "quiet" {
            assert_eq!(
                before_change,
                event(),
                "the redraw already created this wait"
            );
        }
        let host = lock(&shared).unwrap();
        assert_eq!(host.http_ask("t").unwrap().id, "per_8");
        assert!(
            !host.busy_permission_changed("t", &next),
            "the first card already has the next screen"
        );
        assert!(requests.try_recv().is_err());
    } else if mode == "generic" {
        state.store(8, Ordering::SeqCst);
        follow(menu).unwrap().join().unwrap();
        assert_eq!(
            lock(&shared)
                .unwrap()
                .http_ask("t")
                .expect("generic title does not identify the old request")
                .id,
            "per_8"
        );
    } else if mode == "same" {
        state.store(9, Ordering::SeqCst);
        follow(menu).unwrap().join().unwrap();
        assert_eq!(lock(&shared).unwrap().http_ask("t").unwrap().id, "per_9");
        assert_ne!(
            second_event,
            event(),
            "new provider id with the same wording"
        );
    }
    state.store(3, Ordering::SeqCst);
    // A quiet frame retired the previous wait, but not its POST receipt.
    // The next screen can already have notified before its provider replies.
    {
        let mut host = lock(&shared).unwrap();
        host.set_screen_wait("t", None).unwrap();
        host.http_ask_read(&shared, "t", false).unwrap();
        host.set_screen_wait("t", Some(screen())).unwrap();
    }
    let third_event = event();
    assert_ne!(third_event, second_event);
    let third = read();
    assert_eq!(event(), third_event, "one reminder for the next screen");
    {
        let mut host = lock(&shared).unwrap();
        let mut next = host.workspace.clone();
        Arc::make_mut(next.content.get_mut("ses").unwrap()).turn_started = 10;
        host.commit(next).unwrap();
    }
    assert_eq!(
        event(),
        third_event,
        "a late timestamp only refines the turn"
    );
    let _ = read();
    assert_eq!(event(), third_event, "the same request is confirmed again");
    state.store(4, Ordering::SeqCst);
    let fourth = read();
    assert_ne!(
        event(),
        third_event,
        "a new provider id still replaces the old one"
    );
    assert!(client::dispatch(&shared, third).is_err());
    // A new prompt can replace the old one without an intervening quiet frame.
    let fourth_event = event();
    let prompt = crate::screen_rules::explain(crate::screen_rules::rules(agent), read_file);
    assert_ne!(prompt.question(), screen().question());
    lock(&shared)
        .unwrap()
        .set_screen_wait("t", Some(prompt))
        .unwrap();
    let next_screen = event();
    assert_ne!(next_screen, fourth_event);
    assert!(lock(&shared).unwrap().http_approval("t").is_none());
    state.store(5, Ordering::SeqCst);
    let fifth = read();
    assert_eq!(event(), next_screen, "the screen already advanced the wait");
    assert!(client::dispatch(&shared, fourth).is_err());
    // A refreshed screen may still describe the same unconsumed provider ID.
    // Only a fresh read can put that action back on the card.
    lock(&shared)
        .unwrap()
        .set_screen_wait("t", Some(screen()))
        .unwrap();
    let refreshed = event();
    assert!(lock(&shared).unwrap().http_approval("t").is_none());
    let mut latest = read();
    assert_eq!(event(), refreshed);
    assert!(client::dispatch(&shared, fifth).is_err());
    // The log can also get there first, both on a new turn and on another
    // dialog in the same turn. Its event survives the provider confirmation.
    for number in [6, 7] {
        let previous = event();
        {
            let mut host = lock(&shared).unwrap();
            let mut next = host.workspace.clone();
            let c = Arc::make_mut(next.content.get_mut("ses").unwrap());
            c.turn_key = "next-turn".into();
            c.turn = fibo_core::content::Turn::Waiting;
            c.begin_wait();
            host.commit(next).unwrap();
            assert!(!host.http_asks.contains_key("t"));
        }
        let next_event = event();
        assert_ne!(next_event, previous);
        state.store(number, Ordering::SeqCst);
        let request = read();
        assert_eq!(event(), next_event);
        assert!(client::dispatch(&shared, latest).is_err());
        latest = request;
    }
    {
        let mut host = lock(&shared).unwrap();
        let mut next = host.workspace.clone();
        let c = Arc::make_mut(next.content.get_mut("ses").unwrap());
        c.turn = fibo_core::content::Turn::Running;
        c.turn_key.clear();
        host.commit(next).unwrap();
        assert!(!host.waits.contains_key("t"));
        assert!(
            host.http_approval("t").is_none(),
            "the log retired this wait"
        );
        host.set_screen_wait("t", Some(screen())).unwrap();
    }
    let before_turn = read();
    assert!(client::dispatch(&shared, latest).is_err());
    let screen_event = event();
    {
        let mut host = lock(&shared).unwrap();
        let mut next = host.workspace.clone();
        Arc::make_mut(next.content.get_mut("ses").unwrap()).turn_key = "late".into();
        assert!(host.permission_gained_turn("t", &next));
        host.commit(next).unwrap();
        assert!(host.http_approval("t").is_none());
        assert!(!host.permission_gained_turn("t", &host.workspace));
    }
    assert!(client::dispatch(&shared, before_turn).is_err());
    let last = read();
    assert_eq!(event(), screen_event, "one reminder when the turn arrives");
    state.store(0, Ordering::SeqCst);
    worker.join().unwrap();
    let error = client::dispatch(&shared, last).unwrap_err();
    assert_eq!(
        error.to_string(),
        approval::gone().to_string(),
        "a lost endpoint must not fall back to keyboard input"
    );
    assert!(requests.try_recv().is_err());
    drop(shared);
    fs::remove_dir_all(root).unwrap();
    fs::remove_dir_all(dir).unwrap();
}
