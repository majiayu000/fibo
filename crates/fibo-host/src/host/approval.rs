//! Answers the prompt a client saw, with the live key chosen by the terminal writer.
use super::*;
use fibo_remote::protocol::Ask;
mod plan;

pub(super) fn gone() -> io::Error {
    io::Error::other(t!("画面上已经没有这个审批了，可能已经答过"))
}

/// The CLI has accepted the answer. Publishing its display state is a separate write.
pub(super) fn finish_display(host: &mut Host, id: &str, started: Instant) {
    if let Err(error) = host.answer_screen_wait(id, started) {
        log::warn!("approval display: {error}");
    }
}

pub(super) fn verify(answer: &ApprovalAnswer, ask: &Ask) -> io::Result<()> {
    if answer.target.is_some()
        && answer.always
        && (!answer.allow || answer.always_label.as_deref().is_none_or(str::is_empty))
    {
        return Err(gone());
    }
    if ask.question != answer.question {
        return Err(gone());
    }
    if answer.subject.as_ref().is_some_and(|s| s != &ask.subject)
        || answer.detail.as_ref().is_some_and(|d| d != &ask.detail)
    {
        return Err(io::Error::other(t!(
            "画面上的审批已经换了一条，请重新看一眼"
        )));
    }
    if answer
        .always_label
        .as_deref()
        .is_some_and(|label| ask.always.as_deref() != Some(label))
    {
        return Err(io::Error::other(t!("菜单上这一项已经变了，请重新看一眼")));
    }
    Ok(())
}

/// The screen rule sees the menu. A command, edit or plan above the menu
/// can change while its question and all the numbered buttons stay the same.
pub(super) fn bind_context(
    seen: &mut crate::screen_rules::Explained,
    tail: &str,
) -> io::Result<Option<Ask>> {
    use sha2::{Digest, Sha256};
    let ask = seen
        .approval()
        .map(|_| crate::screen_ask::described_approval(seen, tail))
        .transpose()?;
    if crate::screen_plan::is_plan(seen) {
        seen.plan = crate::screen_plan::body(tail);
    }
    let (digest, subject) = match ask.as_ref() {
        Some(ask) if !ask.subject.is_empty() && !ask.truncated => {
            // Only compare intact subjects. A wrap can split a word or separate
            // two arguments. The action still depends on every byte of the ask.
            let subject = (!folded(seen) && !ask.subject.contains('\n'))
                .then(|| Sha256::digest(ask.subject.as_bytes()).into());
            (
                Sha256::digest(serde_json::to_vec(ask).map_err(io::Error::other)?),
                subject,
            )
        }
        _ => (Sha256::digest(tail.as_bytes()), None),
    };
    seen.context = Some((digest.into(), subject));
    Ok(ask)
}

fn screen(
    host: &Host,
    id: &str,
    live: &live::Live,
) -> io::Result<Option<(crate::screen_rules::Explained, Ask)>> {
    let rules = host
        .workspace
        .current_agent(id)
        .map_or_else(crate::screen_rules::default_rules, |s| {
            crate::screen_rules::rules(s.runtime)
        });
    // Choose only from the viewport. Read the full subject above it for the comparison.
    let tail = live.vt.tail_text(usize::from(live.rows))?;
    let mut seen = crate::screen_rules::explain(rules, &tail);
    if seen.approval().is_none() {
        return Ok(None);
    }
    if host.plan_read_as_approval(id, &seen) {
        return Err(plan::refused());
    }
    let tail = live.vt.tail_text(400)?;
    let ask = bind_context(&mut seen, &tail)?.ok_or_else(gone)?;
    Ok(Some((seen, ask)))
}

/// At 25×15 the CLI replaces the actual command with a line-count marker.
/// The missing lines are not in scrollback and the reason is not the command.
pub(super) fn folded(seen: &crate::screen_rules::Explained) -> bool {
    seen.approval().is_some()
        && seen.found.as_ref().is_ok_and(|hit| {
            hit.evidence
                .iter()
                .any(|line| line.contains("[… ") && line.contains("] ⌃a view"))
        })
}

fn key(answer: &ApprovalAnswer, seen: &crate::screen_rules::Explained) -> io::Result<Vec<u8>> {
    if (answer.allow || answer.always) && folded(seen) {
        return Err(io::Error::other(t!("命令已折叠，请在电脑上查看后处理")));
    }
    if answer.always {
        return seen
            .always_key()
            .map(String::into_bytes)
            .ok_or_else(|| io::Error::other(t!("这个审批没有「不再询问」这一项")));
    }
    if let Some(crate::agents::menus::Action::Approval { allow, deny, .. }) = seen.action() {
        return Ok(vec![if answer.allow { *allow } else { *deny }]);
    }
    if answer.allow && !seen.cursor_on_first() {
        return Err(io::Error::other(t!("光标不在第一个选项上，请打开画面回答")));
    }
    Ok(vec![if answer.allow { b'\r' } else { b'\x1b' }])
}

fn check_target(host: &Host, id: &str, target: Option<&ControlTarget>) -> io::Result<()> {
    if let Some(target) = target {
        client::agent_control::session(&host.workspace, id, target)?;
    }
    Ok(())
}

pub(super) fn read(shared: &Shared, id: &str, target: &ControlTarget) -> io::Result<Ask> {
    let host = lock(shared)?;
    client::agent_control::session(&host.workspace, id, target)?;
    if let Some(ask) = host.http_approval(id) {
        return Ok(ask);
    }
    let terminal = host.terminals.get(id).ok_or_else(gone)?;
    let live = lock(terminal)?;
    let (seen, mut ask) = screen(&host, id, &live)?.ok_or_else(gone)?;
    if host.screen_waits.get(id) == Some(&seen) {
        ask.instance = host.wait_instance(id);
    }
    Ok(ask)
}

pub(super) fn answer(shared: &Shared, answer: ApprovalAnswer) -> io::Result<()> {
    if answer.target.is_some() {
        return Err(io::Error::other(t!(
            "手机和电脑的 Fibo 协议不一致，请把两端更新到同一版本"
        )));
    }
    answer_instance(shared, answer, None)
}

pub(super) fn answer_instance(
    shared: &Shared,
    answer: ApprovalAnswer,
    instance: Option<String>,
) -> io::Result<()> {
    if instance.is_some() && answer.target.is_none() {
        return Err(gone());
    }
    if http_ask::answer(shared, &answer, instance.as_deref())? {
        return Ok(());
    }
    let id = answer.id.clone();
    let target = answer.target.clone();
    let terminal = lock(shared)?
        .terminals
        .get(&id)
        .cloned()
        .ok_or_else(|| io::Error::other("terminal not found"))?;
    let input = lock(&terminal)?.input.clone();
    let weak = Arc::downgrade(shared);
    let queued_terminal = terminal.clone();
    let (observed, confirmed) = std::sync::mpsc::channel();
    input.write_from(move || {
        let shared = weak
            .upgrade()
            .ok_or_else(|| io::Error::other("host closed"))?;
        let host = lock(&shared)?;
        check_target(&host, &answer.id, answer.target.as_ref())?;
        if !host
            .terminals
            .get(&answer.id)
            .is_some_and(|current| Arc::ptr_eq(current, &queued_terminal))
        {
            return Err(gone());
        }
        let mut live = lock(&queued_terminal)?;
        if live.exited {
            return Err(io::Error::other("terminal has exited"));
        }
        let (seen, ask) = screen(&host, &answer.id, &live)?.ok_or_else(gone)?;
        if let Some(token) = &instance {
            if host.http_ask(&answer.id).is_some() {
                return Err(gone());
            }
            host.check_screen_action(&answer.id, token, &seen, &live)?;
        }
        // The old unscoped request carries only the title. Different commands
        // can share that title, so it cannot address a native menu.
        if seen.action().is_some() && instance.is_none() {
            return Err(gone());
        }
        verify(&answer, &ask)?;
        let bytes = key(&answer, &seen)?;
        let started = Instant::now();
        live.input_at = Some(started);
        let _ = observed.send((ask, started));
        Ok(bytes)
    })?;
    let (observed, started) = confirmed.recv().map_err(|_| gone())?;
    let mut host = lock(shared)?;
    if check_target(&host, &id, target.as_ref()).is_err()
        || !host
            .terminals
            .get(&id)
            .is_some_and(|current| Arc::ptr_eq(current, &terminal))
    {
        return Ok(());
    }
    // A delivered answer stays successful if its replacement cannot be read.
    let current = lock(&terminal).and_then(|live| screen(&host, &id, &live));
    if current.is_ok_and(|prompt| prompt.is_none_or(|(_, ask)| ask == observed)) {
        finish_display(&mut host, &id, started);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_approvals_use_the_displayed_one_time_and_reject_keys() {
        use fibo_core::model::Agent;
        let screens: &[(Agent, &str, u8, u8)] = &[
            (Agent::Dsh, "Approval requested\nTool: bash (tool-1)\necho example\nAllow once\n› Reject\n↑↓ select · enter confirm · y allow · n/esc reject", b'y', b'n'),
            (Agent::Grok, "Allow command?\n$ echo example\n1 (○) Yes, proceed\n2 (●) No, reject (type to add feedback)\n1/2:select  Tab:next option  Ctrl+C:cancel", b'1', b'2'),
            (Agent::Grok, "┃\n┃  Print the example\n┃  echo example\n┃  ← → narrow scope · e edit pattern\n┃\n┃  1 (●) Yes, proceed\n┃  2 (○) Always allow echo\n┃  3 (○) No, reject (type to add feedback)\n1/3:select  Tab:next option  Ctrl+C:cancel", b'1', b'3'),
            (Agent::Cursor, "$  echo example in /tmp\nRun this command?\nRun (once) (y)\n→ Add Shell(echo) to allowlist? (tab)\nSkip & tell the agent what to do instead (esc or n)", b'y', b'\x03'),
            (Agent::Gemini, "╭──────────────────────╮\n│ echo example         │\n╰──────────────────────╯\nAllow execution of [Shell]?\n● 1. Allow once\n2. Allow for this session\n3. No, suggest changes (esc)", b'1', 27),
            (Agent::Kimi, "▶ Run this command?\n$ echo example\n1. Approve once\n▶ 2. Approve for this session\n3. Reject\n4. Reject with feedback\n↑/↓ select · 1/2/3/4 choose · ↵ confirm", b'1', b'3'),
            (Agent::Hermes, "⚠ approval required · shell\necho example\n1. Allow once\n2. Allow this session\n▸ 3. Always allow\n4. Deny\n5. No, and tell Hermes what to do instead\n↑/↓ select · Enter confirm · 1-5 quick pick · Esc/Ctrl+C deny", b'1', 27),
        ];
        for &(agent, tail, allow, deny) in screens {
            let read = |tail: &str| {
                crate::screen_rules::explain(crate::screen_rules::bundled(agent), tail)
            };
            let seen = read(tail);
            let ask = crate::screen_ask::described_approval(&seen, tail)
                .unwrap_or_else(|_| panic!("{agent:?}"));
            assert!(ask.subject.contains("echo example"), "{agent:?}: {ask:?}");
            assert!(ask.always.is_none());
            assert!(seen.blocks_chat_input());
            let mut answer = ApprovalAnswer {
                allow: true,
                ..Default::default()
            };
            assert_eq!(key(&answer, &seen).unwrap(), [allow]);
            answer.always = true;
            assert!(key(&answer, &seen).is_err());
            answer = ApprovalAnswer::default();
            assert_eq!(key(&answer, &seen).unwrap(), [deny]);
            assert_eq!(read(&format!("Earlier output\n{tail}")), seen);
            assert_ne!(read(&tail.replace("echo example", "echo changed")), seen);
            assert!(!read(&format!("{tail}\nDone")).waiting(), "{agent:?}");
            assert!(read(&tail.replace("echo example", "echo …"))
                .approval()
                .is_none());
            if agent == Agent::Grok {
                assert!(
                    read(&tail.replace("Tab:next option", "Tab/Space:permission"))
                        .approval()
                        .is_none()
                );
                if let Some(cropped) = tail.strip_prefix("┃\n") {
                    assert!(read(cropped).approval().is_none());
                    assert_eq!(ask.subject, "echo example");
                }
            }
            if agent == Agent::Cursor {
                assert!(read(&format!("Approval 1 of 2\n{tail}"))
                    .approval()
                    .is_none());
            }
        }
    }

    #[test]
    fn a_scoped_answer_uses_the_owner_and_turn_of_its_terminal() {
        let (mut host, root) = crate::host::tests::fixture();
        host.workspace.agent_sessions =
            vec![crate::host::tests::session("fixture", 1, Some("t"), true).into()];
        let target = ControlTarget {
            session: "fixture".into(),
            turn: String::new(),
        };
        assert!(check_target(&host, "t", Some(&target)).is_ok());
        assert!(check_target(&host, "other", Some(&target)).is_err());
        let mut target = target;
        target.turn = "a different round".into();
        assert!(check_target(&host, "t", Some(&target)).is_err());
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_delivered_approval_can_keep_its_receipt_when_display_publication_fails() {
        let (mut host, root) = crate::host::tests::fixture();
        let receipt = RequestId {
            client: "approval delivery fixture".into(),
            id: "delivered".into(),
        };
        host.store
            .started(crate::store::NamedWrite::new(&receipt, "allow").unwrap())
            .unwrap();
        let logs = root.join("logs");
        fs::create_dir_all(&logs).unwrap();
        let logs = logs.canonicalize().unwrap();
        let log = logs.join("approval-cli.jsonl");
        let prompt = serde_json::json!({
            "type": "user",
            "sessionId": "approval-cli",
            "cwd": "/tmp",
            "timestamp": fibo_core::content::now(),
            "entrypoint": "cli",
            "userType": "external",
            "message": { "content": "proceed" }
        });
        fs::write(&log, format!("{prompt}\n")).unwrap();
        let mut idx = crate::log_index::Index::open(&root, vec![(Agent::Claude, logs)]).unwrap();
        idx.initialize().unwrap();
        let observed = idx.update(Agent::Claude, &log, true).unwrap().unwrap();
        idx.hook(
            Agent::Claude,
            &observed.cli_id,
            &observed.path,
            "PermissionRequest",
            &HookFacts::default(),
        )
        .unwrap();
        let card = idx
            .card_for(Agent::Claude, &observed.cli_id, &observed.path)
            .unwrap()
            .unwrap();
        assert!(card.waits_for_answer());
        let mut session = crate::host::tests::session("s", 1, Some("t"), true);
        session.runtime = Agent::Claude;
        session.cli_session_id = observed.cli_id;
        session.transcript = observed.path;
        host.index = idx;
        host.workspace.agent_sessions = vec![session.into()];
        host.workspace.content.insert("s".into(), Arc::new(card));
        let screen = crate::screen_rules::explain(
            crate::screen_rules::default_rules(),
            "Do you want to proceed?\n> 1. Yes\n  2. No",
        );
        assert!(screen.approval().is_some());
        host.screen_waits.insert("t".into(), screen);
        let disk = rusqlite::Connection::open(root.join("workbench.sqlite")).unwrap();
        disk.execute_batch(
            "CREATE TRIGGER reject_approval_display BEFORE UPDATE ON meta
             BEGIN SELECT RAISE(ABORT, 'fixture approval display failed'); END;",
        )
        .unwrap();
        finish_display(&mut host, "t", Instant::now());
        assert!(host
            .recognition
            .workspace_write_error
            .as_deref()
            .is_some_and(|error| error.contains("fixture approval display failed")));
        host.store.finished(&receipt, None).unwrap();
        drop(host);
        let (reopened, _) = Store::open_existing_for_handoff(&root, &Default::default()).unwrap();
        assert_eq!(reopened.settled(&receipt).unwrap(), Some(Ok(())));
        drop((reopened, disk));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_codex_approval_with_the_command_folded_cannot_send_yes() {
        let viewport = "Would you like to run\n  the following\n  command?\n\n  Environment: local\n\n  Reason: Allow this\n  one run of touch\n  [… 17 lines] ⌃a view\n› 1. Yes, proceed (y)\n  2. Yes, and don't ask\n     again for commands\n  Press enter to confirm\n  or esc to cancel";
        let seen =
            crate::screen_rules::explain(crate::screen_rules::bundled(Agent::Codex), viewport);
        assert!(seen.approval().is_some());
        let answer = ApprovalAnswer {
            allow: true,
            ..Default::default()
        };
        assert!(key(&answer, &seen).is_err());
        let (mut host, root) = crate::host::tests::fixture();
        host.workspace = fibo_core::sample::every_state();
        let id = "pty-running";
        host.bind_process(std::process::id(), id, "running");
        host.set_screen_wait(id, Some(seen)).unwrap();
        assert!(host.wait_instance(id).is_none());
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_known_approval_compares_the_displayed_details() {
        let ask = Ask {
            question: "Allow this edit?".into(),
            subject: "README".into(),
            detail: "Change one sentence".into(),
            always: Some("Always allow this kind of edit".into()),
            ..Default::default()
        };
        let mut expected = ApprovalAnswer {
            question: ask.question.clone(),
            subject: Some(ask.subject.clone()),
            detail: Some(ask.detail.clone()),
            always_label: ask.always.clone(),
            ..Default::default()
        };
        assert!(verify(&expected, &ask).is_ok());
        expected.detail = Some("Adjust formatting".into());
        assert!(verify(&expected, &ask).is_err());
        expected.detail = Some(ask.detail.clone());
        expected.always_label = Some("Always allow every edit".into());
        assert!(verify(&expected, &ask).is_err());
    }

    pub(super) fn terminal(
        argv: &[String],
        agent: Agent,
        text: &str,
    ) -> (Host, term::Child, std::path::PathBuf) {
        let (mut host, root) = crate::host::tests::fixture();
        let (child, master) = crate::pty::spawn(argv, &root, 120, 24, "t", "15;0").unwrap();
        let input = Input::start(&master, "t").unwrap();
        let mut vt = Vt::new(120, 24).unwrap();
        vt.feed(text.replace('\n', "\r\n").as_bytes());
        let live = Live {
            vt,
            master,
            input,
            cols: 120,
            rows: 24,
            pid: child.id(),
            owner: None,
            subscribers: HashMap::new(),
            watchers: Default::default(),
            exited: false,
            hung_up: false,
            drained: false,
            status: None,
            exit_code: None,
            title: String::new(),
            cell: CellPixels::default(),
            input_at: None,
            marks: Default::default(),
            reports: Default::default(),
            pwd: String::new(),
        };
        host.terminals
            .insert("t".into(), Arc::new(Mutex::new(live)));
        let mut session = crate::host::tests::session("s1", 1, Some("t"), true);
        session.runtime = agent;
        host.workspace.agent_sessions = vec![session.into()];
        host.bind_process(child.id(), "t", "s1");
        (host, child, root)
    }

    const CODEX_PLAN_MENU: &str = concat!(
        "  Implement this plan?\n\n",
        "› 1. Yes, implement this plan          Switch to Default and start coding\n",
        "  2. Yes, clear context and implement  Fresh thread with this plan\n",
        "  3. No, stay in Plan mode             Continue planning with the model\n\n",
        "  enter select · esc back",
    );

    #[test]
    fn codex_implementation_keeps_the_three_original_actions_and_their_plan() {
        let popup = CODEX_PLAN_MENU;
        let rules = crate::screen_rules::bundled(Agent::Codex);
        let read = |tail: &str| crate::screen_rules::explain(rules.clone(), tail);
        let mut first = read(popup);
        assert!(crate::screen_plan::requires_context(&first));
        assert_eq!(
            crate::screen_plan::auto_or_manual(&first),
            fibo_core::content::PlanMenu::None
        );
        assert_eq!(
            wait::numbered_choices(&first),
            [
                "Yes, implement this plan",
                "Yes, clear context and implement",
                "No, stay in Plan mode"
            ]
        );
        let mut next = first.clone();
        bind_context(&mut first, &format!("Plan A\n{popup}")).unwrap();
        bind_context(&mut next, &format!("Plan B\n{popup}")).unwrap();
        assert_ne!(first, next);
        assert!(read(&popup.replace("2. Yes", "– Yes")).display_only());
        assert!(
            read(&popup.replace("Fresh thread with this plan", "No approved plan available"))
                .display_only()
        );
        assert!(!read(&format!("{popup}\nDone")).waiting());
    }

    #[test]
    fn codex_plan_survives_done_until_the_menu_closes() {
        use crate::program_status::Said;
        use fibo_remote::protocol::{Phase, WaitKind};

        let (mut host, root) = crate::host::tests::fixture();
        host.workspace = fibo_core::sample::every_state();
        let id = "pty-review";
        host.workspace
            .agent_sessions
            .iter_mut()
            .find(|s| s.id == "review")
            .unwrap()
            .runtime = Agent::Codex;
        host.bind_process(std::process::id(), id, "review");
        let menu = CODEX_PLAN_MENU.replace(
            "Fresh thread with this plan",
            "Start a fresh thread (current context: 28%\n                                       used)",
        );
        let tail =
            format!("• Proposed Plan\n  1. Combine Red and Fox.\n  2. Reply only Red Fox.\n{menu}");
        let mut seen =
            crate::screen_rules::explain(crate::screen_rules::bundled(Agent::Codex), &tail);
        bind_context(&mut seen, &tail).unwrap();
        let done = Said {
            state: "done".into(),
            app: "codex".into(),
            kind: None,
            child_pending: false,
            title: String::new(),
            msg: String::new(),
            progress: None,
        };
        let card = |host: &Host| {
            fibo_core::remote_cards::cards(
                &host.snapshot(),
                &host.recognition,
                fibo_core::content::now(),
            )
            .into_iter()
            .find(|c| c.id == id)
            .unwrap()
        };
        host.set_screen_wait(id, Some(seen.clone())).unwrap();
        let before = card(&host);
        assert!(before.wait_instance.is_some());
        host.program_said(id, Some(done.clone())).unwrap();
        let after = card(&host);
        assert_eq!(after.phase, Phase::Waiting);
        assert_eq!(after.wait_instance, before.wait_instance);
        assert_eq!(after.wait_kind, Some(WaitKind::Choices));
        assert_eq!(
            after.waiting.as_deref(),
            Some(concat!(
                "Implement this plan?\n1. Yes, implement this plan\n",
                "2. Yes, clear context and implement\n3. No, stay in Plan mode"
            ))
        );

        host.set_screen_wait(id, None).unwrap();
        assert_eq!(card(&host).phase, Phase::Idle);
        assert!(card(&host).wait_instance.is_none());
        // The next menu can also arrive after the report.
        host.set_screen_wait(id, Some(seen)).unwrap();
        let again = card(&host);
        assert_eq!(again.phase, Phase::Waiting);
        assert!(again.wait_instance.is_some());
        assert_ne!(again.wait_instance, before.wait_instance);
        host.program_said(
            id,
            Some(Said {
                state: "error".into(),
                ..done
            }),
        )
        .unwrap();
        assert_eq!(card(&host).status.as_deref(), Some("error"));
        assert!(card(&host).wait_instance.is_none());
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_native_menu_change_retires_the_previous_phone_buttons() {
        use fibo_core::model::Agent;
        let (mut host, root) = crate::host::tests::fixture();
        host.workspace = fibo_core::sample::every_state();
        let id = "pty-running";
        host.workspace
            .agent_sessions
            .iter_mut()
            .find(|s| s.id == "running")
            .unwrap()
            .runtime = Agent::Grok;
        host.bind_process(std::process::id(), id, "running");
        let rules = crate::screen_rules::bundled(Agent::Grok);
        let mut observe = |tail: &str| {
            let seen = crate::screen_rules::explain(rules.clone(), tail);
            assert!(seen.waiting());
            host.set_screen_wait(id, Some(seen)).unwrap();
            fibo_core::remote_cards::cards(
                &host.snapshot(),
                &host.recognition,
                fibo_core::content::now(),
            )
            .into_iter()
            .find(|c| c.id == id)
            .unwrap()
        };
        let single = "Where?\n1 (○) Alpha\n2 (○) Beta\nTab:next answer  Esc:back";
        let first = observe(single);
        let next = observe(&single.replace("Beta", "Gamma"));
        assert!(first.wait_instance.is_some() && next.wait_instance.is_some());
        assert_ne!(first.wait_instance, next.wait_instance);
        assert!(next.waiting.unwrap().contains("2. Gamma"));
        let multi = observe(&single.replace("(○)", "[ ]"));
        assert!(multi.wait_instance.is_none());
        assert!(!multi.waiting.unwrap().contains("Beta"));
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_phone_menu_press_delivers_only_the_verified_key_to_the_pty() {
        // A login shell can still be initializing when the test sends Ctrl+C.
        // Wait for a plain reader with no startup files or job control.
        let argv = [
            fibo_platform::shell::sh().to_string_lossy().into_owned(),
            "-c".into(),
            "trap '' INT; : > ready; read -r end".into(),
        ];
        for (agent, text, key, expected) in [
            (Agent::Grok, "Where?\n1 (○) Alpha\n2 (○) Beta\nTab:next answer  Esc:back", "2", "2"),
            (Agent::Cursor, "Question 1 of 1\n1. Where?\n› [ ] Alpha\n[ ] Beta\n↑/↓ option · ←/→ question · Space select · Enter next/submit · Esc to skip", "down", "\x1b[B"),
            (Agent::Cursor, "$ echo test\nRun this command?\n→ Run (once) (y)\nSkip & tell the agent what to do instead (esc or n)", "reject", "\x03"),
            (Agent::Grok, "┃\n┃  Print the example\n┃  echo test\n┃\n┃  1 (●) Yes, proceed\n┃  2 (○) No, reject (type to add feedback)\n1/2:select  Tab:next option  Ctrl+C:cancel", "allow", "1"),
        ] {
            let (mut host, mut child, root) = terminal(&argv, agent, text);
            let until = Instant::now() + Duration::from_secs(15);
            while !root.join("ready").exists() {
                assert!(Instant::now() < until, "input reader did not start");
                std::thread::sleep(Duration::from_millis(10));
            }
            let written = host.terminals["t"].lock().unwrap().input.observe_writes();
            let mut seen = crate::screen_rules::explain(crate::screen_rules::rules(agent), text);
            let ask = if seen.approval().is_some() { bind_context(&mut seen, text).unwrap() } else { None };
            host.set_screen_wait("t", Some(seen)).unwrap();
            let target = host.approval_target("t").unwrap();
            let instance = host.wait_instance("t").unwrap();
            let shared = Arc::new(Mutex::new(host));
            if let Some(ask) = ask {
                let mut answer = ApprovalAnswer {
                    id: "t".into(), question: ask.question, allow: key == "allow", ..Default::default()
                };
                assert!(answer_instance(&shared, answer.clone(), None).is_err());
                answer.target = Some(target);
                answer.subject = Some(ask.subject);
                answer_instance(&shared, answer, Some(instance)).unwrap();
            } else {
                let press = |token| wait::press(&shared, "t".into(), target.clone(), token, key.into());
                assert!(press("previous".into()).is_err());
                press(instance.clone()).unwrap();
                assert!(press(instance).is_err());
            }
            assert_eq!(written.try_iter().collect::<Vec<_>>(), [expected.as_bytes()], "{agent:?}");
            let _ = child.kill();
            drop(shared);
            let _ = child.wait();
            fs::remove_dir_all(root).unwrap();
        }
    }

    /// `Request::ReadApproval` must evaluate the session's own CLI rules instead of
    /// hardcoding Claude's default rules. Claude treats a menu containing
    /// "Tell Claude what to change" as a `plan` rule (not `approval`), whereas Codex
    /// has no such rule and reads the same prompt as `approval`.
    #[test]
    fn read_approval_uses_the_sessions_own_screen_rules() {
        let shell = fibo_platform::shell::interactive();
        let (host, mut child, root) = terminal(
            &fibo_platform::shell::stay(&shell),
            Agent::Codex,
            "Would you like to proceed?\n❯ 1. Yes\n  2. Tell Claude what to change\n",
        );
        let target = ControlTarget {
            session: "s1".into(),
            turn: String::new(),
        };
        let shared = Arc::new(Mutex::new(host));

        // Codex rules recognize this prompt as an approval.
        let reply = client::dispatch(
            &shared,
            Request::ReadApproval {
                id: "t".into(),
                target: target.clone(),
            },
        )
        .unwrap();
        let Reply::Approval(ask) = reply else {
            panic!("expected Reply::Approval, got {reply:?}");
        };
        assert_eq!(ask.question, "Would you like to proceed?");

        // Switching the session to Claude applies Claude's rules (which classify it as plan).
        lock(&shared).unwrap().workspace.agent_sessions[0].runtime = Agent::Claude;
        assert!(
            client::dispatch(
                &shared,
                Request::ReadApproval {
                    id: "t".into(),
                    target,
                },
            )
            .is_err(),
            "Claude rules must classify the plan menu as plan, not approval"
        );

        let _ = child.kill();
        let _ = child.wait();
        drop(shared);
        let _ = fs::remove_dir_all(root);
    }
}
