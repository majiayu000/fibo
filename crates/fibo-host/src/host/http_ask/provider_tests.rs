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
    if std::env::var_os("FIBO_TEST_ASK_CHILD").is_none() {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env("FIBO_TEST_ASK_CHILD", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&child.stdout);
        assert!(
            child.status.success() && stdout.contains("1 passed"),
            "{stdout} {}",
            String::from_utf8_lossy(&child.stderr)
        );
        return;
    }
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
                    let body = format!(
                        r#"[{{"id":"per_{number}","sessionID":"ses","permission":"bash","metadata":{{"command":"echo same"}}}}]"#
                    );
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
    let menu = "┃  △ Permission required\n┃  $ echo same\n┃   Allow once   Allow always   Reject\n";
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
        assert_eq!(shown.subject, "echo same");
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
    resume.send(()).unwrap();
    assert!(matches!(reply.join().unwrap(), Ok(Reply::Ok)));
    assert!(client::dispatch(&shared, second).is_err());
    assert!(
        !lock(&shared).unwrap().busy_permission_changed("t", menu),
        "a spinning answered menu must not rearm the request"
    );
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
    let prompt = crate::screen_rules::explain(
        crate::screen_rules::rules(agent),
        "┃  △ Permission required\n┃   Allow once   Allow always   Reject\n",
    );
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
