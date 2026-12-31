//! A conversation changing panes, and asking which conversation a pane shows.
use super::*;

fn type_in(h: &Host, pane: &str, text: &str) {
    let (mut stream, _, _) = h.attach(pane, false);
    send(
        &mut stream,
        CONTROL,
        &Request::Input {
            bytes: text.as_bytes().to_vec(),
            lossy: false,
        },
    )
    .unwrap();
    assert!(matches!(ack(&mut stream), Reply::Ok));
}
/// Waits until `pane` is a recognized Codex no conversation is tied to.
fn wait_unbound(h: &Host, pane: &str) {
    // Hints are computed after a submitted command; the fixture has none, so probe via input.
    type_in(h, pane, "\n");
    let until = Instant::now() + Duration::from_secs(10);
    while !recognition(h).terminal_hints.contains_key(pane) {
        assert!(
            Instant::now() < until,
            "{pane} never unbound: {:?}",
            recognition(h).terminal_hints
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn a_thread_resumed_in_a_new_pane_moves_there_with_its_next_prompt() {
    let h = Host::start_with_submit_window_ms(0);
    h.setup();
    let [thread] = ids();
    let gate = h.root.join("resumed");
    daemon_codex(
        &h,
        "old",
        "proj",
        &[step("先把登录页的跳转回归问题查清楚", &thread, None)],
        "",
    );
    wait_for(&h, "the first pane binds", |w| {
        current_is(w, "old", &thread)
    });
    daemon_codex(
        &h,
        "new",
        "proj",
        &[step("接着把这个问题提交成一个 issue", &thread, Some(&gate))],
        "",
    );
    wait_unbound(&h, "new");
    fs::write(&gate, "").unwrap();
    wait_for(&h, "the thread follows its newest prompt", |w| {
        current_is(w, "new", &thread) && w.current_agent("old").is_none()
    });
    assert!(!recognition(&h).terminal_hints.contains_key("new"));
    wait_unbound(&h, "old");
    // The pane it left says it is unbound, and its exit does not end the moved session;
    // with the prompt scrolled out of reach nothing could bind it back.
    // (Past SUBMIT_WINDOW, or this Enter would count as evidence for the prompt.)
    h.wait_past_submit_window();
    for _ in 0..21 {
        type_in(&h, "new", &"say:……\n".repeat(10));
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_secs(1));
    h.call(Request::Stop { id: "old".into() }).unwrap();
    wait_for(&h, "the old pane is gone", |w| {
        w.terminals
            .iter()
            .any(|t| t.id == "old" && t.state != ProcessState::Running)
    });
    std::thread::sleep(Duration::from_secs(1));
    assert!(current_is(&h.workspace(), "new", &thread));
}

#[test]
fn a_thread_shown_on_both_panes_stays_put_until_its_pane_ends() {
    use std::io::Write;
    let h = Host::start();
    h.setup();
    let [thread] = ids();
    let prompt = "把通知投递日志整理成一张证据表格";
    daemon_codex(&h, "old", "proj", &[step(prompt, &thread, None)], "");
    wait_for(&h, "the first pane binds", |w| {
        current_is(w, "old", &thread)
    });
    daemon_codex(&h, "new", "proj", &[step(prompt, &thread, None)], "");
    wait_unbound(&h, "new");
    // A long turn keeps appending: this prompt's screen comparisons run out while it stays.
    let log = h.root.join(format!("logs/codex/{thread}.jsonl"));
    for _ in 0..8 {
        let mut file = fs::OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(
            file,
            "{}",
            serde_json::json!({"type":"event_msg","payload":{"type":"agent_reasoning","text":"…"}})
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(400));
        assert!(current_is(&h.workspace(), "old", &thread));
    }
    h.call(Request::Stop { id: "old".into() }).unwrap();
    wait_for(&h, "the pane still showing it takes over at once", |w| {
        current_is(w, "new", &thread)
    });
    assert!(!recognition(&h).terminal_hints.contains_key("new"));
}

#[test]
fn a_pane_ending_hours_after_the_last_prompt_hands_over_to_the_pane_showing_it() {
    let h = Host::start();
    h.setup();
    let [thread] = ids();
    let prompt = "把这个问题提交成 issue 并注明来源";
    let long_ago = fibo_core::content::now() - 3 * 3600;
    let logs = h.root.join("logs/codex");
    fs::create_dir_all(&logs).unwrap();
    let log = logs.join(format!("{thread}.jsonl"));
    fs::write(
        &log,
        format!(
            "{}\n{}\n",
            serde_json::json!({"type":"session_meta","payload":{"id":thread,"cwd":"/tmp"}}),
            serde_json::json!({"timestamp":long_ago,"type":"event_msg","payload":{"type":"user_message","message":prompt}}),
        ),
    )
    .unwrap();
    fs::File::options()
        .write(true)
        .open(&log)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(long_ago as u64))
        .unwrap();
    // Its TUI holds the log open, so the old pane holds it without any recent prompt.
    let cli = h.root.join("codex");
    std::os::unix::fs::symlink("/bin/sh", &cli).unwrap();
    let script = format!(
        "exec 3<{}; while read -r line; do :; done",
        shell_quote(&log.to_string_lossy())
    );
    h.call(h.launch(
        "old",
        &format!(
            "exec {} -c {}",
            shell_quote(&cli.to_string_lossy()),
            shell_quote(&script)
        ),
    ))
    .unwrap();
    type_in(&h, "old", "\n");
    wait_for(&h, "the open file binds the old log", |w| {
        current_is(w, "old", &thread)
    });
    daemon_codex(&h, "new", "proj", &[], "");
    wait_unbound(&h, "new");
    type_in(&h, "new", &format!("say:› {prompt}\n"));
    std::thread::sleep(Duration::from_millis(500));
    assert!(h.workspace().current_agent("new").is_none());
    h.call(Request::Stop { id: "old".into() }).unwrap();
    wait_for(
        &h,
        "the old conversation moves to the pane showing it",
        |w| current_is(w, "new", &thread),
    );
}

fn associate(h: &Host, pane: &str) -> Option<String> {
    match h
        .call(Request::AssociateScreen { id: pane.into() })
        .unwrap()
    {
        Reply::ScreenAssociated { session } => session,
        other => panic!("{other:?}"),
    }
}
/// A thread's log with a prompt the pane never painted, its comparisons used up by a turn
/// that kept appending: only a user asking can still tie it to a screen.
fn exhausted_thread(h: &Host, thread: &str, prompt: &str) -> PathBuf {
    exhausted_threads(h, &[(thread, prompt)])
        .into_iter()
        .next()
        .unwrap()
}

fn exhausted_threads(h: &Host, items: &[(&str, &str)]) -> Vec<PathBuf> {
    use std::io::Write;
    let logs: Vec<PathBuf> = items
        .iter()
        .map(|(thread, prompt)| {
            let log = h.root.join(format!("logs/codex/{thread}.jsonl"));
            fs::create_dir_all(log.parent().unwrap()).unwrap();
            fs::write(
                &log,
                format!(
                    "{}\n{}\n",
                    serde_json::json!({"type":"session_meta","payload":{"id":thread,"cwd":"/tmp"}}),
                    serde_json::json!({"timestamp":fibo_core::content::now(),"type":"event_msg","payload":{"type":"user_message","message":prompt}}),
                ),
            )
            .unwrap();
            log
        })
        .collect();
    for _ in 0..8 {
        for log in &logs {
            let mut file = fs::OpenOptions::new().append(true).open(log).unwrap();
            writeln!(
                file,
                "{}",
                serde_json::json!({"type":"event_msg","payload":{"type":"agent_reasoning","text":"…"}})
            )
            .unwrap();
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    logs
}

#[test]
fn cloud_codex_shows_its_title_and_pause_without_taking_a_local_thread() {
    let mut h = Host::start_with_submit_window_ms(0);
    h.setup();
    let [local] = ids();
    let prompt = "检查同一个项目最近的提交和未完成的任务";
    daemon_codex(&h, "cloud", "☁️ 评估项目当前进展 | demo", &[], "");
    wait_unbound(&h, "cloud");
    let wait_note = |h: &Host, expected: &str| {
        wait_for(h, expected, |_| {
            recognition(h)
                .terminal_notes
                .get("cloud")
                .is_some_and(|n| n.note == expected)
        });
    };
    // The process probe can finish before the TUI writes its first title.
    wait_note(&h, "☁️ 评估项目当前进展 · 空闲");
    let seen = recognition(&h);
    assert_eq!(seen.terminal_titles["cloud"], "☁️ 评估项目当前进展 | demo");
    assert!(!seen.terminal_hints["cloud"].contains("发下一句"));
    // This local prompt would otherwise be a unique screen match.
    h.wait_past_submit_window();
    exhausted_thread(&h, &local, prompt);
    type_in(&h, "cloud", &format!("say:› {prompt}\n"));
    type_in(&h, "cloud", "say:■ Cloud conversation history is unavailable. Sending is paused and your draft is saved here.\nsay:› Ask Codex to do anything\n");
    let paused = "☁️ 评估项目当前进展 · 发送已暂停";
    wait_note(&h, paused);
    assert_eq!(associate(&h, "cloud"), None);
    let _new_host = super::restart_binding::take_over(&mut h);
    wait_note(&h, paused);
    let seen = recognition(&h);
    assert_eq!(seen.terminal_titles["cloud"], "☁️ 评估项目当前进展 | demo");
    let workspace = h.workspace();
    assert!(workspace.current_agent("cloud").is_none());
    let cards = fibo_core::remote_cards::cards(&workspace, &seen, fibo_core::content::now());
    assert_eq!(cards[0].title.as_deref(), Some(paused));
    assert!(cards[0].session.is_none());

    type_in(&h, "cloud", "title:⠋ ☁️ 检查构建 | demo\n");
    wait_note(&h, "☁️ 检查构建 · 工作中");
    type_in(&h, "cloud", "title:☁️ 评估项目当前进展 | demo\n");
    wait_note(&h, paused);
    type_in(&h, "cloud", "clear\n");
    wait_note(&h, "☁️ 评估项目当前进展 · 空闲");
    type_in(&h, "cloud", "title:demo\n");
    wait_note(&h, "codex · 空闲 · 未关联对话");
    type_in(&h, "cloud", &format!("say:› {prompt}\n"));
    wait_for(
        &h,
        "the same TUI can still bind a local conversation",
        |_| associate(&h, "cloud").is_some(),
    );
    assert!(current_is(&h.workspace(), "cloud", &local));
}

#[test]
fn asking_ties_an_unbound_pane_to_the_conversation_on_its_screen() {
    let h = Host::start_with_submit_window_ms(0);
    h.setup();
    let [thread] = ids();
    let prompt = "把这个问题提交成 issue 并注明来源";
    daemon_codex(&h, "p", "proj", &[], "");
    wait_unbound(&h, "p");
    // Past SUBMIT_WINDOW, or the Enter above would count as evidence for the prompt.
    h.wait_past_submit_window();
    exhausted_thread(&h, &thread, prompt);
    // Words it has not shown name nothing.
    assert_eq!(associate(&h, "p"), None);
    assert!(h.workspace().current_agent("p").is_none());
    type_in(&h, "p", &format!("say:› {prompt}\n"));
    std::thread::sleep(Duration::from_millis(500));
    assert!(h.workspace().current_agent("p").is_none());
    let session = associate(&h, "p").expect("the screen names the conversation");
    let w = h.workspace();
    let bound = w.current_agent("p").unwrap();
    assert_eq!(bound.id, session);
    assert_eq!(bound.cli_session_id, thread);
    assert!(!recognition(&h).terminal_hints.contains_key("p"));
    // Asked again it answers the same, and marks nothing done by itself.
    assert_eq!(associate(&h, "p"), Some(session));
    assert_eq!(bound.outcome, fibo_core::model::Outcome::Open);
}

#[test]
fn asking_does_not_guess_between_panes_or_threads() {
    let h = Host::start_with_submit_window_ms(0);
    h.setup();
    let [two_panes, first, second] = ids();
    let shared = "两个窗格都显示这同一句提问内容";
    daemon_codex(&h, "a", "proj", &[], "");
    daemon_codex(&h, "b", "proj", &[], "");
    daemon_codex(&h, "c", "proj", &[], "");
    for pane in ["a", "b", "c"] {
        wait_unbound(&h, pane);
    }
    h.wait_past_submit_window();
    exhausted_thread(&h, &two_panes, shared);
    type_in(&h, "a", &format!("say:› {shared}\n"));
    type_in(&h, "b", &format!("say:› {shared}\n"));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(associate(&h, "a"), None);
    assert_eq!(associate(&h, "b"), None);
    // One screen showing two threads' newest prompts. (Past SUBMIT_WINDOW, or the Enters
    // above would make these threads fit the other panes too, and hide the case.)
    h.wait_past_submit_window();
    let (one, other) = (
        "同一个窗格里第一条对话的提问",
        "同一个窗格里第二条对话的提问",
    );
    exhausted_threads(&h, &[(&first, one), (&second, other)]);
    type_in(&h, "c", &format!("say:› {one}\n"));
    type_in(&h, "c", &format!("say:› {other}\n"));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(associate(&h, "c"), None);
    let w = h.workspace();
    for pane in ["a", "b", "c"] {
        assert!(w.current_agent(pane).is_none(), "{pane}");
    }
}

#[test]
fn an_older_conversations_words_on_the_screen_are_not_what_the_pane_runs() {
    let h = Host::start();
    h.setup();
    let [older] = ids();
    let stale = "这是启动之前就有的旧对话最后一句";
    let log = h.root.join(format!("logs/codex/{older}.jsonl"));
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    // Made old outside the watched folder: the index must never see it as just written, which
    // is not what an old conversation looks like.
    let making = h.root.join("older-log");
    let long_ago = fibo_core::content::now() - 3 * 3600;
    fs::write(
        &making,
        format!(
            "{}\n{}\n",
            serde_json::json!({"type":"session_meta","payload":{"id":older,"cwd":"/tmp"}}),
            serde_json::json!({"timestamp":long_ago,"type":"event_msg","payload":{"type":"user_message","message":stale}}),
        ),
    )
    .unwrap();
    fs::File::options()
        .write(true)
        .open(&making)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(long_ago as u64))
        .unwrap();
    fs::rename(&making, &log).unwrap();
    daemon_codex(&h, "d", "proj", &[], "");
    wait_unbound(&h, "d");
    type_in(&h, "d", &format!("say:› {stale}\n"));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(associate(&h, "d"), None);
    assert!(h.workspace().current_agent("d").is_none());
}

/// The second shell starts Codex between the first pane's Enter and the daemon
/// logging its prompt. That shell Enter used to make *both* prompts ambiguous.
#[test]
fn a_shell_enter_starting_codex_does_not_compete_with_another_panes_prompt() {
    let h = Host::start();
    h.setup();
    let [first, second] = ids();
    let gate = h.root.join("first-ready");
    let task = "检查日报中出现异常的项目并说明原因";
    daemon_codex(&h, "first", "proj", &[step(task, &first, Some(&gate))], "");
    let ready = h.root.join("second-ready");
    let cli = shell_quote(&h.root.join("codex").to_string_lossy());
    let ask = "确认这项新功能支持哪些输出尺寸";
    let script = format!(
        r#"echo ready > {}; while read -r line; do echo "› $line"; done"#,
        shell_quote(&ready.to_string_lossy())
    );
    h.call(h.launch(
        "second",
        &format!("read cmd; {cli} -c {}; :", shell_quote(&script)),
    ))
    .unwrap();
    type_in(&h, "second", "codex\r");
    let at = fibo_core::content::now();
    wait_file(&ready);
    h.call(Request::RefreshAgents).unwrap();
    assert!(recognition(&h).terminal_hints.contains_key("second"));
    // Keep the first log's prompt in the launch Enter's second, even on a slow machine.
    let seed = format!(
        "{}\n{}\n",
        serde_json::json!({"timestamp":at-3,"type":"event_msg","payload":{"type":"task_started","turn_id":"first"}}),
        serde_json::json!({"timestamp":at,"type":"event_msg","payload":{"type":"user_message","message":task}})
    );
    fs::write(h.root.join("first-seed-0"), seed).unwrap();
    fs::write(&gate, "").unwrap();
    wait_for(&h, "only the first pane submitted a prompt", |w| {
        current_is(w, "first", &first) && w.current_agent("second").is_none()
    });
    type_in(&h, "second", &format!("{ask}\r"));
    let second_at = fibo_core::content::now();
    fs::write(
        h.root.join(format!("logs/codex/{second}.jsonl")),
        format!(
            "{}\n{}\n",
            serde_json::json!({"type":"session_meta","payload":{"id":second,"cwd":"/tmp"}}),
            serde_json::json!({"timestamp":second_at,"type":"event_msg","payload":{"type":"user_message","message":ask}})
        ),
    )
    .unwrap();
    wait_for(&h, "each Codex owns its distinct prompt", |w| {
        current_is(w, "first", &first) && current_is(w, "second", &second)
    });
}

/// A daemon can keep an idle conversation's file open for hours. The next prompt
/// must be seen before that file closes, even when it is too short to match by text.
#[test]
fn an_idle_unbound_codex_sees_the_next_prompt_while_the_writer_stays_open() {
    use std::io::Write;
    let h = Host::start();
    h.setup();
    let [id] = ids();
    daemon_codex(&h, "p", "proj", &[], "");
    wait_unbound(&h, "p");
    let old = fibo_core::content::now() - 3600;
    let path = h.root.join(format!("logs/codex/{id}.jsonl"));
    let staging = h.root.join("old");
    let mut writer = fs::File::create(&staging).unwrap();
    writeln!(
        writer,
        "{}",
        serde_json::json!({"type":"session_meta","payload":{"id":id,"cwd":"/tmp"}})
    )
    .unwrap();
    writeln!(writer, "{}", serde_json::json!({"timestamp":old,"type":"event_msg","payload":{"type":"user_message","message":"ok"}})).unwrap();
    writer
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(old))
        .unwrap();
    fs::rename(&staging, &path).unwrap();
    wait_for(&h, "the idle log is indexed", |w| {
        w.agent_sessions.iter().any(|s| s.cli_session_id == id)
    });
    assert!(h.workspace().current_agent("p").is_none());
    // Let the directory event settle before the only write to the idle file.
    h.wait_past_submit_window();
    type_in(&h, "p", "继续\r");
    let at = fibo_core::content::now();
    // The running daemon can append after the half-second CLI startup probe.
    std::thread::sleep(Duration::from_secs(1));
    writeln!(writer, "{}", serde_json::json!({"timestamp":at,"type":"event_msg","payload":{"type":"user_message","message":"继续"}})).unwrap();
    wait_for(&h, "the short follow-up binds before close", |w| {
        current_is(w, "p", &id)
    });
    drop(writer);
}
