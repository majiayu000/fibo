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
