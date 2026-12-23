use super::*;

#[test]
fn webhook_curl_uses_safe_flags_and_ends_leftovers() {
    let hook = Hook {
        id: "post".into(),
        on: vec![Event::Waiting],
        command: None,
        webhook: Some("https://example.invalid/hook?x=[1-3]".into()),
        timeout_ms: 2_500,
        min_ms: 0,
        file: PathBuf::new(),
        skipped: vec![],
    };
    let w = fibo_core::sample::every_state();
    let payload = Hooks::current(&w).into_iter().next().unwrap();
    let run = command_for(&hook, &payload).unwrap();
    let args: Vec<_> = run
        .args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(args.iter().any(|a| a == "--globoff"), "{args:?}");
    let proto_pos = args.iter().position(|a| a == "--proto").expect("--proto");
    assert_eq!(
        args.get(proto_pos + 1).map(String::as_str),
        Some("=http,https")
    );
    let sep_pos = args.iter().position(|a| a == "--").expect("-- separator");
    assert_eq!(
        args.get(sep_pos + 1).map(String::as_str),
        Some("https://example.invalid/hook?x=[1-3]")
    );
    assert_eq!(run.leftovers, Leftovers::End);
}

#[test]
fn slot_guard_releases_scheduler_slot_even_on_panic() {
    let plugin = PathBuf::from(format!("/p/panic-test-{}", uuid::Uuid::new_v4().simple()));
    let hook = Hook {
        id: "h".into(),
        on: vec![Event::Waiting],
        command: Some("true".into()),
        webhook: None,
        timeout_ms: 1_000,
        min_ms: 0,
        file: plugin.join("hooks.json"),
        skipped: vec![],
    };
    let payload = Payload {
        event: Event::Waiting,
        session: "s".into(),
        agent: "Codex".into(),
        title: "t".into(),
        cwd: "/tmp".into(),
        space: None,
        detail: String::new(),
        at: 1,
        terminal: None,
        exit_code: None,
        duration_ms: None,
    };

    // Reserve all MAX_PER_PLUGIN slots for this isolated plugin.
    {
        let mut s = SCHEDULER.lock().unwrap_or_else(|e| e.into_inner());
        for _ in 0..MAX_PER_PLUGIN {
            s.submit(&plugin, (hook.clone(), payload.clone()));
            assert!(s.next().is_some());
        }
        // Submit one more waiting job; because MAX_PER_PLUGIN are running, next() returns None.
        s.submit(&plugin, (hook.clone(), payload.clone()));
        assert!(s.next().is_none());
    }

    // Simulate one worker panicking while holding a SlotGuard (with repump=false to inspect).
    let p_panic = plugin.clone();
    let res = std::thread::spawn(move || {
        let _guard = SlotGuard {
            plugin: p_panic,
            repump: false,
        };
        panic!("simulated hook panic");
    })
    .join();
    assert!(res.is_err());

    // The slot must have been returned by Drop so the queued job can now be dequeued.
    let mut s = SCHEDULER.lock().unwrap_or_else(|e| e.into_inner());
    let next = s.next();
    assert!(next.is_some(), "slot leaked after worker panic");
    // Clean up remaining slots for this test plugin.
    for _ in 0..MAX_PER_PLUGIN {
        s.finished(&plugin);
    }
}

/// The shipped notify-ntfy plugin against a stand-in server on loopback.
#[cfg(unix)]
mod ntfy {
    use super::*;
    use std::io::{Read, Write};

    /// Answers one request with `status`; what came, and every process's arguments then.
    fn server(status: &'static str) -> (String, std::sync::mpsc::Receiver<(String, String)>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (told, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let (mut got, mut buf) = (Vec::new(), [0; 4096]);
            loop {
                let n = s.read(&mut buf).unwrap();
                got.extend(&buf[..n]);
                let text = String::from_utf8_lossy(&got).into_owned();
                let whole = text.split_once("\r\n\r\n").is_some_and(|(head, _)| {
                    let length = head.lines().find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("content-length: ")?
                            .parse()
                            .ok()
                    });
                    got.len() >= head.len() + 4 + length.unwrap_or(0)
                });
                if whole || n == 0 {
                    break;
                }
            }
            let ps = std::process::Command::new("ps")
                .args(["-A", "-ww", "-o", "args="])
                .output()
                .unwrap();
            let _ = write!(
                s,
                "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = told.send((
                String::from_utf8(got).unwrap(),
                String::from_utf8_lossy(&ps.stdout).into_owned(),
            ));
        });
        (base, heard)
    }

    struct Installed(PathBuf);
    impl Drop for Installed {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    impl Installed {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("fibo-n-{}", uuid::Uuid::new_v4().simple()));
            let dir = root.join("plugins/notify-ntfy");
            std::fs::create_dir_all(&dir).unwrap();
            let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/notify-ntfy");
            for f in ["plugin.json", "hooks.json", "notify.sh"] {
                std::fs::copy(shipped.join(f), dir.join(f)).unwrap();
            }
            let p = fibo_core::plugin::check(&dir).unwrap();
            assert!(p.warnings.is_empty(), "{:?}", p.warnings);
            assert_eq!(p.files, [dir.join("notify.sh")]);
            Self(root)
        }
        fn set(&self, key: &str, value: impl Into<serde_json::Value>) {
            let plugins = self.0.join("plugins");
            fibo_core::plugin_context::set(&plugins, "notify-ntfy", key, value.into()).unwrap();
        }
        /// Runs it as the host does. The token goes in by hand: saving it here would write
        /// to the real keychain.
        fn fire(&self, event: Event, token: &str) -> Result<(), String> {
            let file = self.0.join("plugins/notify-ntfy/hooks.json");
            let (loaded, report) = hook::load(vec![file]);
            assert!(report[0].result.is_ok(), "{report:?}");
            let payload = Payload {
                event,
                session: "s".into(),
                agent: "Claude".into(),
                title: "标题 secret-title".into(),
                cwd: "/tmp".into(),
                space: Some("我的 \"空间\" $(id)".into()),
                detail: "secret-question?".into(),
                at: 1,
                terminal: None,
                exit_code: None,
                duration_ms: None,
            };
            let mut spec = command_for(&loaded[0], &payload).unwrap();
            spec.env.retain(|(k, _)| k != "MOORING_OPTION_TOKEN");
            spec.env.push(("MOORING_OPTION_TOKEN".into(), token.into()));
            let done = fibo_core::plugin_command::run(spec).unwrap();
            assert!(done.stdout.is_empty());
            match done.status.success() {
                true => Ok(()),
                false => Err(done.said()),
            }
        }
    }

    #[test]
    fn a_wait_sends_the_space_only_and_keeps_topic_and_token_out_of_sight() {
        let plugin = Installed::new();
        let topic = format!("t-{}", uuid::Uuid::new_v4().simple());
        let token = format!("tk_{}", uuid::Uuid::new_v4().simple());
        let (base, heard) = server("200 OK");
        plugin.set("server", base);
        plugin.set("topic", topic.clone());
        plugin.fire(Event::Waiting, &token).unwrap();
        let (request, ps) = heard.recv_timeout(Duration::from_secs(5)).unwrap();
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        assert!(
            head.starts_with(&format!("POST /{topic} HTTP/1.1")),
            "{head}"
        );
        assert!(
            head.contains(&format!("Authorization: Bearer {token}")),
            "{head}"
        );
        assert_eq!(body, "有会话在等你 · 我的 \"空间\" $(id)");
        assert!(ps.contains("curl"), "looked while it was sending");
        assert!(
            !ps.contains(&topic) && !ps.contains(&token),
            "in a process's arguments"
        );
    }

    #[test]
    fn words_of_the_session_go_only_once_turned_on() {
        let plugin = Installed::new();
        let (base, heard) = server("200 OK");
        plugin.set("server", base);
        plugin.set("topic", "stub");
        plugin.set("show_text", true);
        plugin.fire(Event::Waiting, "").unwrap();
        let (request, _) = heard.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!request.contains("Authorization"), "{request}");
        assert!(
            request.ends_with("\n标题 secret-title\nsecret-question?"),
            "{request}"
        );
    }

    #[test]
    fn errors_and_finished_turns_are_told_only_when_asked_for() {
        let plugin = Installed::new();
        let (base, heard) = server("200 OK");
        plugin.set("server", base);
        plugin.set("topic", "stub");
        plugin.fire(Event::Error, "").unwrap();
        plugin.fire(Event::Done, "").unwrap();
        assert!(
            heard.try_recv().is_err(),
            "told of something nobody asked for"
        );
        plugin.set("on_done", true);
        plugin.fire(Event::Done, "").unwrap();
        let (request, _) = heard.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(request.contains("有会话做完了一轮"), "{request}");
    }

    /// What it says on failure is kept in the plugin's runs: never the topic or the token.
    #[test]
    fn a_refusal_or_a_bad_setting_says_why_without_the_topic_or_token() {
        let plugin = Installed::new();
        assert!(plugin
            .fire(Event::Waiting, "")
            .unwrap_err()
            .contains("还没填主题"));
        let (base, _heard) = server("403 Forbidden");
        plugin.set("server", base);
        plugin.set("topic", "hidden-topic");
        let why = plugin.fire(Event::Waiting, "tk_hidden").unwrap_err();
        assert!(why.contains("403") && !why.contains("hidden"), "{why}");
        // A value that would end curl's quotes and add an option of its own.
        for (topic, token) in [("hidden\"\noutput = \"x", ""), ("hidden", "a\"\nurl = \"x")] {
            plugin.set("topic", topic);
            let why = plugin.fire(Event::Waiting, token).unwrap_err();
            assert!(why.contains('有') || why.contains("只能用"), "{why}");
            assert!(!why.contains("hidden"), "{why}");
        }
    }
}
