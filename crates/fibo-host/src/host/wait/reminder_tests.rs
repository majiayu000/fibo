use super::*;

#[test]
fn codex_queued_question_is_actionable_while_the_program_keeps_working() {
    use crate::program_status::Said;
    use fibo_core::content::Turn;
    let (mut host, root) = crate::host::tests::fixture();
    host.workspace = fibo_core::sample::every_state();
    let id = "pty-running";
    host.bind_process(std::process::id(), id, "running");
    let log = Arc::make_mut(host.workspace.content.get_mut("running").unwrap());
    log.turn = Turn::Waiting;
    log.waiting = "2) Which phone-walk shape?（Circle / Star / Triangle）".into();
    log.choices = vec!["Circle".into(), "Star".into(), "Triangle".into()];
    let show = |host: &mut Host, text: &str| {
        let seen = crate::screen_rules::explain(crate::screen_rules::bundled(Agent::Codex), text);
        assert!(seen.waiting(), "{text}");
        host.set_screen_wait(id, Some(seen)).unwrap();
        host.program_said(
            id,
            Some(Said {
                child_pending: false,
                state: "working".into(),
                kind: None,
                progress: None,
                app: "codex".into(),
                title: String::new(),
                msg: String::new(),
            }),
        )
        .unwrap();
        fibo_core::remote_cards::cards(
            &host.snapshot(),
            &host.recognition,
            fibo_core::content::now(),
        )
        .into_iter()
        .find(|c| c.id == id)
        .unwrap()
    };
    let queued = concat!(
        "• Queued follow-up inputs\n  ? 1 question\n    ⇧← to answer\n\n",
        "› Ask Codex to do anything\n\n  GPT-6"
    );
    let folded = show(&mut host, queued);
    assert!(folded.wait_instance.is_some());
    assert_eq!(
        serde_json::to_value(folded.wait_kind).unwrap(),
        "queued_question"
    );
    for countdown in [" · 9s", " · 8s", ""] {
        let ticking = queued.replace("? 1 question", &format!("? 1 question{countdown}"));
        let card = show(&mut host, &ticking);
        assert_eq!(card.wait_instance, folded.wait_instance);
        assert_eq!(serde_json::to_value(card.phase).unwrap(), "waiting");
    }
    let open = concat!(
        "• Queued follow-up inputs\n\n  2. Which phone-walk\n     shape?\n\n",
        "  › 1. Circle\n    2. Star\n    3. Triangle\n    4. Other\n\n",
        "  enter submit\n  ⌃] skip\n  ⇧→ main prompt"
    );
    let card = show(&mut host, open);
    assert_ne!(folded.wait_instance, card.wait_instance);
    assert!(card.wait_instance.is_some());
    assert_eq!(serde_json::to_value(card.phase).unwrap(), "waiting");
    assert_eq!(
        card.waiting.unwrap(),
        "2) Which phone-walk shape?\n1. Circle\n2. Star\n3. Triangle"
    );
    let next = show(&mut host, &open.replace("Star", "Moon"));
    assert_ne!(card.wait_instance, next.wait_instance);
    assert!(next.waiting.unwrap().contains("2. Moon"));
    for incomplete in [
        open.replace("2. Which phone-walk\n     shape?", ""),
        open.replace("    2. Star\n", ""),
    ] {
        let card = show(&mut host, &incomplete);
        assert!(card.wait_instance.is_none(), "{incomplete}");
    }
    drop(host);
    fs::remove_dir_all(root).unwrap();
}

/// Claim the exact desktop event a viewer of this snapshot would receive.
fn claim(host: &Host, id: &str) -> bool {
    let w = host.snapshot();
    let s = w.current_agent(id).unwrap();
    let (key, state, _) = w.desktop_event(s, fibo_core::content::now()).unwrap();
    assert_eq!(state, fibo_core::status::Status::Waiting);
    host.store.claim_notification(&s.id, &key).unwrap()
}

#[test]
fn opening_and_folding_one_codex_question_only_rings_once() {
    let (mut host, root) = crate::host::tests::fixture();
    host.workspace = fibo_core::sample::every_state();
    let id = "pty-split-two";
    host.bind_process(std::process::id(), id, "split-two");
    let folded =
        "• Queued follow-up inputs\n  ? 1 question\n    ⇧← to answer\n\n› Ask Codex to do anything";
    let open = "• Queued follow-up inputs\n\n  Shape?\n\n  › 1. Circle\n    2. Star\n    3. Other\n\n  enter submit   ⌃] skip   ⇧→ main prompt";
    let show = |host: &mut Host, text: &str| {
        let seen = crate::screen_rules::explain(crate::screen_rules::bundled(Agent::Codex), text);
        assert!(seen.waiting());
        host.set_screen_wait(id, Some(seen)).unwrap();
        (host.wait_instance(id).unwrap(), claim(host, id))
    };
    let (first, a) = show(&mut host, folded);
    host.dismiss_wait(id).unwrap();
    let (expanded, b) = show(&mut host, open);
    let (again, c) = show(&mut host, folded);
    host.dismiss_wait(id).unwrap();
    let (_, d) = show(&mut host, open);
    let (_, e) = show(&mut host, folded);
    let (_, f) = show(&mut host, &open.replace("Shape?", "Color?"));
    let (_, g) = show(&mut host, open);
    drop(host);
    fs::remove_dir_all(root).unwrap();
    assert_ne!(first, expanded);
    assert_ne!(expanded, again);
    assert_eq!(
        [a, b, c, d, e, f, g],
        [true, false, false, false, false, true, true]
    );
}

#[test]
fn consecutive_claude_commands_with_the_same_prompt_each_ring_once() {
    let (mut host, root) = crate::host::tests::fixture();
    host.workspace = fibo_core::sample::every_state();
    let id = "pty-running";
    host.bind_process(std::process::id(), id, "running");
    let text = include_str!("../../../tests/fixtures/screens/claude/approval-bash.txt");
    let show = |host: &mut Host, body: &str| {
        let mut seen = crate::screen_rules::explain(crate::screen_rules::default_rules(), body);
        let ask = approval::bind_context(&mut seen, body).unwrap().unwrap();
        assert!(!ask.subject.is_empty() && !ask.truncated);
        host.set_screen_wait(id, Some(seen)).unwrap();
        (host.wait_instance(id).unwrap(), claim(host, id))
    };
    let (first, a) = show(&mut host, text);
    let (_, b) = show(
        &mut host,
        &text.replace("git push commands", "git push operations"),
    );
    host.dismiss_wait(id).unwrap();
    let (_, c) = show(
        &mut host,
        &text.replace("❯ 1.", "  1.").replace("  2.", "❯ 2."),
    );
    let (second, d) = show(&mut host, &text.replace("feat/x", "feat/y"));
    host.dismiss_wait(id).unwrap();
    let (_, e) = show(&mut host, &text.replace("feat/x", "feat/z"));
    drop(host);
    fs::remove_dir_all(root).unwrap();
    assert_ne!(first, second);
    assert_eq!([a, b, c, d, e], [true, false, false, true, true]);
}

#[test]
fn a_redraw_around_an_unread_approval_only_invalidates_the_action() {
    let (mut host, root) = crate::host::tests::fixture();
    host.workspace = fibo_core::sample::every_state();
    let id = "pty-running";
    host.bind_process(std::process::id(), id, "running");
    let mut show = |line: &str| {
        let text = format!("{line}\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n");
        let mut seen = crate::screen_rules::explain(crate::screen_rules::default_rules(), &text);
        let ask = approval::bind_context(&mut seen, &text).unwrap().unwrap();
        assert!(ask.subject.is_empty());
        host.set_screen_wait(id, Some(seen)).unwrap();
        (host.wait_instance(id).unwrap(), claim(&host, id))
    };
    let (first, a) = show("Working 1s");
    let (second, b) = show("Working 2s");
    drop(host);
    fs::remove_dir_all(root).unwrap();
    assert_ne!(first, second);
    assert_eq!([a, b], [true, false]);
}

#[test]
fn a_different_argument_rings_but_wrapping_the_command_does_not() {
    let (mut host, root) = crate::host::tests::fixture();
    host.workspace = fibo_core::sample::every_state();
    let id = "pty-running";
    let mut show = |command: &str| {
        let body =
            format!("Bash command\n  {command}\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n");
        let mut seen = crate::screen_rules::explain(crate::screen_rules::default_rules(), &body);
        approval::bind_context(&mut seen, &body).unwrap();
        host.set_screen_wait(id, Some(seen)).unwrap();
        claim(&host, id)
    };
    let claims = [
        show("git add a b"),
        show("git add ab"),
        show("git add a\n  b"),
        show("git add ab"),
    ];
    drop(host);
    fs::remove_dir_all(root).unwrap();
    assert_eq!(claims, [true, true, false, false]);
}
