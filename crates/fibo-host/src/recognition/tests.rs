use super::processes::{agent_hint_in, agent_named, described, hinted_roots};
use super::*;
use crate::agents::{claude::claude_session_id, codex::codex_args};
#[test]
#[cfg_attr(
    windows,
    ignore = "用 /nohome 这类 Unix 路径搭的转录目录在 Windows 上认不出归属；待查是测试写法还是真问题"
)]
fn a_hook_transcript_belongs_to_the_cli_whose_root_holds_it() {
    use super::{transcript_owner, Agent, Path};
    let roots = crate::agents::roots(Path::new("/nohome"));
    let grok = Path::new("/nohome/.grok/sessions/%2Fx/01a1/updates.jsonl");
    let claude = Path::new("/nohome/.claude/projects/-x/abc.jsonl");
    // Grok runs the hook from Claude's settings with `--agent claude`.
    assert_eq!(transcript_owner(grok, &roots), Some(Agent::Grok));
    assert_eq!(transcript_owner(claude, &roots), Some(Agent::Claude));
    assert_eq!(
        transcript_owner(Path::new("/elsewhere/a.jsonl"), &roots),
        None
    );
}
#[test]
fn an_agent_hint_is_a_key_or_an_executable_in_any_case() {
    assert_eq!(agent_named("Claude"), Some(Agent::Claude));
    assert_eq!(agent_named(" codex "), Some(Agent::Codex));
    assert_eq!(agent_named("vim"), None);
}
#[test]
fn a_wrapper_started_with_fibo_agent_or_the_old_mooring_agent_is_named() {
    let hint = |vars: &[(&str, &str)]| {
        agent_hint_in(|name| {
            vars.iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        })
    };
    assert_eq!(hint(&[("FIBO_AGENT", "codex")]), Some(Agent::Codex));
    assert_eq!(hint(&[("MOORING_AGENT", "claude")]), Some(Agent::Claude));
    assert_eq!(
        hint(&[("FIBO_AGENT", "codex"), ("MOORING_AGENT", "claude")]),
        Some(Agent::Codex)
    );
    assert_eq!(hint(&[("OTHER", "claude")]), None);
}
#[test]
fn agent_hint_counts_the_outermost_wrapper_unless_the_cli_shows_below() {
    let c = Some(Agent::Claude);
    // shell 1 → wrapper 2 (hint) → child 3 (inherits hint) → tool 4 (inherits hint).
    let wrapped = [
        (1, 0, None, None),
        (2, 1, None, c),
        (3, 2, None, c),
        (4, 3, None, c),
    ];
    assert_eq!(hinted_roots(&wrapped), HashMap::from([(2, Agent::Claude)]));
    // The real CLI is visible under the wrapper: it is counted by name, the hint is not.
    let visible = [(1, 0, None, None), (2, 1, None, c), (3, 2, c, None)];
    assert!(hinted_roots(&visible).is_empty());
}

#[test]
fn a_visible_agents_command_inherits_its_hint_without_becoming_an_agent() {
    let codex = Some(Agent::Codex);
    // A wrapper starts Codex, whose command inherits FIBO_AGENT both before and after exec.
    // Another wrapper with its own hint must still count.
    let visible = [
        (1, 0, None, codex),
        (2, 1, codex, None),
        (3, 2, None, codex),
        (4, 3, None, codex),
        (5, 2, None, Some(Agent::Claude)),
    ];
    assert_eq!(hinted_roots(&visible), HashMap::from([(5, Agent::Claude)]));
}

#[test]
fn screen_wait_reads_only_strict_approval_and_choice_shapes() {
    let claude_approval = "⏺ Bash(git push origin feat/feedback)\n\n╭────────────────────────────╮\n│ Bash command               │\n│                            │\n│   git push origin feat/x   │\n│                            │\n│ Do you want to proceed?    │\n│ ❯ 1. Yes                   │\n│   2. Yes, and don't ask again for git push commands │\n│   3. No, and tell Claude what to do differently (esc) │\n╰────────────────────────────╯\n";
    assert_eq!(
        screen_wait(claude_approval).as_deref(),
        Some("Do you want to proceed?")
    );
    let codex_approval = "• Running cargo test\n\n  Would you like to run the following command?\n\n  $ cargo test --workspace\n\n› 1. Yes, proceed (y)\n  2. Yes, and don't ask again for this command in this session (a)\n  3. No, and tell Codex what to do differently (esc)\n\n  Press enter to confirm or esc to cancel\n";
    assert_eq!(
        screen_wait(codex_approval).as_deref(),
        Some("Would you like to run the following command?")
    );
    // Transcribed from the R9 real Claude Code 2.1.302 screen (evidence/r9-20261021/real-approval.png):
    // the approval R9 could not see from the log alone.
    let r9_claude_write = "● Write(approval-proof.txt)\n\n────────────────────────────────────────\n Create file\n approval-proof.txt\n╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌\n  1 ok\n╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌\n Do you want to create approval-proof.txt?\n ❯ 1. Yes\n   2. Yes, and switch to accept edits (auto-approve file edits and common\n      file commands) for this session (shift+tab)\n   3. No\n\n Esc to cancel · Tab to amend\n";
    assert_eq!(
        screen_wait(r9_claude_write).as_deref(),
        Some("Do you want to create approval-proof.txt?")
    );
    let choice = "☐ 部署\n\n要部署到哪个环境？\n\n❯ 1. staging\n     先在预发验证\n  2. production\n  3. Type something.\n\nEnter to select · ↑/↓ to navigate · Esc to cancel\n";
    assert_eq!(screen_wait(choice).as_deref(), Some("要部署到哪个环境？"));

    // A transcript that merely mentions the words, a plain numbered list in the
    // agent's answer, a menu without a cursor, and a stale footer far above all stay
    // unclassified.
    for text in [
        "Do you want to proceed? I think we should.\n1. Refactor\n2. Test\n",
        "The plan:\n1. Yes we can split it\n2. Then test\n\n> ",
        "Do you want to proceed?\n\n(answered)\n⏺ Running tests…\n",
        "Do you want to proceed?\n❯ 1. Yes\n  2. No\n⏺ Bash(ls)\n  ⎿ a\n  ⎿ b\n  ⎿ c\n  ⎿ d\n",
        "Pick one\n1. a\n2. b\nEnter to select · Esc to cancel\n",
        "Pick one\n❯ 1. a\n2. b\nEnter to select · Esc to cancel\nline\nline\nline\nline\n",
        "$ ls\nsrc  tests\n$ ",
    ] {
        assert_eq!(screen_wait(text), None, "{text}");
    }
}
#[test]
fn explicit_claude_id_uses_argv_boundaries() {
    let id = uuid::Uuid::new_v4().to_string();
    for flag in ["--session-id", "--resume", "-r"] {
        let args = vec!["claude".into(), flag.into(), id.clone(), "say ok".into()];
        assert_eq!(claude_session_id(&args), Some(id.clone()));
    }
    assert_eq!(
        claude_session_id(&["claude".into(), format!("--session-id={id}")]),
        Some(id.clone())
    );
    for args in [
        vec!["claude".into(), format!("please explain --session-id {id}")],
        vec![
            "claude".into(),
            "--".into(),
            "--session-id".into(),
            id.clone(),
        ],
        vec!["claude".into(), "--session-id".into(), "invalid".into()],
        vec![
            "claude".into(),
            "--session-id".into(),
            id.clone(),
            "--resume".into(),
            id,
        ],
    ] {
        assert_eq!(claude_session_id(&args), None);
    }
}

#[test]
fn codex_resume_uuid_is_exact_and_everything_else_is_not_identity() {
    let id = uuid::Uuid::new_v4().to_string();
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    for args in [
        v(&["codex", "resume", &id]),
        v(&["codex", "--no-daemon", "resume", &id, "继续"]),
        v(&["codex", "-m", "gpt", "resume", "-c", "a=1", &id]),
        v(&[
            "codex",
            "--dangerously-bypass-approvals-and-sandbox",
            "resume",
            "--",
            &id,
        ]),
    ] {
        assert_eq!(codex_args(&args).0, Some(id.clone()), "{args:?}");
    }
    for args in [
        v(&["codex"]),
        v(&["codex", &format!("resume {id}")]),
        v(&["codex", "fix", "resume", &id]),
        v(&["codex", "fork", &id]),
        v(&["codex", "resume", "--last"]),
        v(&["codex", "resume", "my thread name"]),
        v(&["codex", "-m", "resume", &id]),
    ] {
        assert_eq!(codex_args(&args).0, None, "{args:?}");
    }
    assert!(codex_args(&v(&["codex", "--no-daemon"])).1);
    assert!(!codex_args(&v(&["codex", "--", "--no-daemon"])).1);
}

/// (current thread id, its last update, its newest prompt)
type Current<'a> = Option<(&'a str, u64, &'a str)>;
fn screen_case(prompts: &[(&str, u64)], screens: &[(&str, Current)]) -> Vec<(String, String)> {
    let transcripts: Vec<_> = prompts
        .iter()
        .enumerate()
        .map(|(i, (_, updated))| Transcript {
            runtime: Agent::Codex,
            cli_id: format!("t{i}"),
            path: format!("/logs/t{i}.jsonl"),
            cwd: "/same".into(),
            updated: *updated,
        })
        .collect();
    let threads: Vec<_> = transcripts
        .iter()
        .zip(prompts)
        .filter_map(|(transcript, (prompt, _))| {
            Some(ScreenThread {
                transcript,
                key: Some(screen_key(prompt)?),
                at: None,
                began: None,
                cwd: "/same".into(),
                first: None,
                forked_from: None,
            })
        })
        .collect();
    let terminals: Vec<_> = screens
        .iter()
        .enumerate()
        .map(|(i, (screen, current))| ScreenTerminal {
            terminal: format!("pty-{i}"),
            runtime: Agent::Codex,
            cwd: Some("/same".into()),
            screen: screen_text(screen),
            current: current.map(|(id, at, prompt)| (id.into(), at, screen_key(prompt))),
            submits: vec![],
            launched: None,
        })
        .collect();
    screen_bindings(&threads, &terminals)
        .into_iter()
        .map(|(terminal, t)| (terminal, t.cli_id.clone()))
        .collect()
}

#[test]
fn a_thread_binds_only_to_a_screen_of_its_own_cli() {
    let prompt = "把左侧会话列表按最近活动排序";
    let transcript = |runtime| Transcript {
        runtime,
        cli_id: "c".into(),
        path: "/logs/c.jsonl".into(),
        cwd: "/same".into(),
        updated: 1,
    };
    let pane = |runtime| ScreenTerminal {
        terminal: "pty".into(),
        runtime,
        cwd: Some("/same".into()),
        screen: screen_text(prompt),
        current: None,
        submits: vec![],
        launched: None,
    };
    for (thread, screen, binds) in [
        (Agent::Claude, Agent::Claude, true),
        (Agent::Grok, Agent::Grok, true),
        (Agent::Claude, Agent::Codex, false),
        (Agent::Codex, Agent::Claude, false),
    ] {
        let t = transcript(thread);
        let threads = [ScreenThread {
            transcript: &t,
            key: screen_key(prompt),
            at: None,
            began: None,
            cwd: "/same".into(),
            first: None,
            forked_from: None,
        }];
        assert_eq!(
            screen_bindings(&threads, &[pane(screen)]).len(),
            usize::from(binds),
            "{thread:?} thread on a {screen:?} screen"
        );
    }
}

#[test]
fn screen_prompt_binds_one_to_one_and_refuses_everything_ambiguous() {
    let a = "请检查登录页的跳转逻辑并修复回归";
    let b = "给设置页补上深色模式的截图测试";
    // Same cwd, wrapped differently on screen: each thread finds only its own pane.
    assert_eq!(
        screen_case(
            &[(a, 1), (b, 1)],
            &[
                ("› 请检查登录页的跳转逻辑\n  并修复回归\n", None),
                (format!("› {b}").as_str(), None)
            ]
        ),
        vec![("pty-0".into(), "t0".into()), ("pty-1".into(), "t1".into())]
    );
    // Identical prompts on two panes bind neither.
    assert!(screen_case(&[(a, 1), (a, 1)], &[(a, None), (a, None)]).is_empty());
    // One thread visible on two panes, or a pane showing two threads: nothing.
    assert!(screen_case(&[(a, 1)], &[(a, None), (a, None)]).is_empty());
    assert!(screen_case(&[(a, 1), (b, 1)], &[(format!("{a}\n{b}").as_str(), None)]).is_empty());
    // Short prompts are never evidence.
    assert!(screen_case(&[("继续", 1)], &[("继续", None)]).is_empty());
    // /new: a newer thread takes its pane; an older one never does.
    assert_eq!(
        screen_case(
            &[(b, 5)],
            &[(format!("{a}\n{b}").as_str(), Some(("old", 4, a)))]
        ),
        vec![("pty-0".into(), "t0".into())]
    );
    assert!(screen_case(&[(b, 3)], &[(b, Some(("old", 4, a)))]).is_empty());
    // The pane's current thread already has this prompt: the screen cannot tell them apart.
    assert!(screen_case(&[(a, 5)], &[(a, Some(("old", 4, a)))]).is_empty());
}

#[test]
fn enter_at_the_logged_moment_binds_short_and_pasted_prompts() {
    let t = |i: usize| Transcript {
        runtime: Agent::Codex,
        cli_id: format!("t{i}"),
        path: format!("/logs/t{i}.jsonl"),
        cwd: "/same".into(),
        updated: 100,
    };
    let (t0, t1) = (t(0), t(1));
    let thread = |transcript, at| ScreenThread {
        transcript,
        key: screen_key("继续"),
        at: Some(at),
        began: None,
        cwd: "/same".into(),
        first: None,
        forked_from: None,
    };
    let pane = |i: usize, submits: Vec<u64>| ScreenTerminal {
        terminal: format!("pty-{i}"),
        runtime: Agent::Codex,
        cwd: Some("/same".into()),
        screen: screen_text("[Pasted Content 4096 chars]"),
        current: None,
        submits,
        launched: None,
    };
    let bound = |threads: &[ScreenThread], panes: &[ScreenTerminal]| {
        screen_bindings(threads, panes)
            .into_iter()
            .map(|(pane, t)| (pane, t.cli_id.clone()))
            .collect::<Vec<_>>()
    };
    // Each pane pressed Enter when its own thread logged a prompt.
    assert_eq!(
        bound(
            &[thread(&t0, 1000), thread(&t1, 1060)],
            &[pane(0, vec![1001]), pane(1, vec![1059])]
        ),
        vec![("pty-0".into(), "t0".into()), ("pty-1".into(), "t1".into())]
    );
    // Enter too far from the logged time is no evidence.
    assert!(bound(&[thread(&t0, 1000)], &[pane(0, vec![1010])]).is_empty());
    // Shared-daemon Codex logs a thread's first prompt seconds after Enter, once the
    // thread is built; the turn it opened began at Enter.
    let first = ScreenThread {
        began: Some(1000),
        ..thread(&t0, 1006)
    };
    assert_eq!(
        bound(&[first], &[pane(0, vec![1000])]),
        vec![("pty-0".into(), "t0".into())]
    );
    let first = ScreenThread {
        began: Some(1000),
        ..thread(&t0, 1006)
    };
    assert!(bound(&[first], &[pane(0, vec![990])]).is_empty());
    // Two panes pressing Enter together in one directory: neither binds.
    assert!(bound(
        &[thread(&t0, 1000)],
        &[pane(0, vec![1000]), pane(1, vec![1001])]
    )
    .is_empty());
    // Another directory never binds.
    let mut elsewhere = pane(0, vec![1000]);
    elsewhere.cwd = Some("/other".into());
    assert!(bound(&[thread(&t0, 1000)], &[elsewhere]).is_empty());
}

/// v0.1.4 RC2 walk, 2026-11-25 (bg2): `fibo run codex` with the long task a Codex pane closed
/// 4 s earlier had run, in the same folder. The new pane drew that task at once; the new
/// thread logged it only 5 s after Enter. Meanwhile the old thread, its newest prompt that
/// very task, was the one candidate shown there, and kept the pane for good. The start
/// `fibo run` now keeps (`control::run_agent::start`) is what tells them apart.
#[test]
fn a_task_run_again_binds_its_new_thread_not_the_old_one_with_the_same_words() {
    let task = "用你的后台终端功能启动两个长期运行的进程，启动后不要等它们结束，直接回复 started";
    let log = |i: usize, updated| Transcript {
        runtime: Agent::Codex,
        cli_id: format!("t{i}"),
        path: format!("/logs/t{i}.jsonl"),
        cwd: "/same".into(),
        updated,
    };
    let (old, new) = (log(0, 1032), log(1, 1076));
    // The old one ran in the pane that closed; the new one has run nowhere yet.
    let thread = |transcript, began: u64, at, ran| ScreenThread {
        transcript,
        key: screen_key(task),
        at: Some(at),
        began: Some(began),
        cwd: "/same".into(),
        first: Some(launched::First::logged(task, at, true, ran)),
        forked_from: None,
    };
    // Started at 1060, the task typed in and Enter pressed at 1064.
    let pane = |start: bool| ScreenTerminal {
        terminal: "pty".into(),
        runtime: Agent::Codex,
        cwd: Some("/same".into()),
        screen: screen_text(&format!("› {task}\n\n• Working (2s • esc to interrupt)")),
        current: None,
        submits: vec![1064],
        launched: start.then(|| launched::Launched {
            text: launched::words(task),
            at: 1060,
            cwd: "/same".into(),
        }),
    };
    let bound = |threads: &[ScreenThread], start| {
        (screen_bindings(threads, &[pane(start)]).into_iter())
            .map(|(pane, t)| (pane, t.cli_id.clone()))
            .collect::<Vec<_>>()
    };
    let before = || [thread(&old, 996, 1000, true)];
    let after = || {
        [
            thread(&old, 996, 1000, true),
            thread(&new, 1064, 1070, false),
        ]
    };
    // As before `fibo run` kept its start: the old thread took the pane.
    assert_eq!(bound(&before(), false), vec![("pty".into(), "t0".into())]);
    assert!(
        bound(&before(), true).is_empty(),
        "the old thread took the pane its task was started in again"
    );
    assert_eq!(bound(&after(), true), vec![("pty".into(), "t1".into())]);
}

/// 12-03: `codex fork --last` then a new prompt. The fork's pane shows the source's prompt
/// above its own, and the source thread (still in the index, its prompt on that screen) left
/// the pane bound to neither.
#[test]
fn a_fork_takes_its_pane_though_its_source_shows_there_too() {
    let log = |id: &str, updated| Transcript {
        runtime: Agent::Codex,
        cli_id: id.into(),
        path: format!("/logs/{id}.jsonl"),
        cwd: "/same".into(),
        updated,
    };
    let (source, fork) = (log("src", 100), log("fork", 200));
    let thread = |transcript, prompt: &str, forked_from: Option<&str>| ScreenThread {
        transcript,
        key: screen_key(prompt),
        at: None,
        began: None,
        cwd: "/same".into(),
        first: None,
        forked_from: forked_from.map(Into::into),
    };
    let pane = ScreenTerminal {
        terminal: "pty".into(),
        runtime: Agent::Codex,
        cwd: Some("/same".into()),
        screen: screen_text(
            "› remember the word alpha\n\n• ok\n\n› now say the word beta\n\n• beta",
        ),
        current: None,
        submits: vec![],
        launched: None,
    };
    let bound = |threads: &[ScreenThread]| {
        screen_bindings(threads, std::slice::from_ref(&pane))
            .into_iter()
            .map(|(pane, t)| (pane, t.cli_id.clone()))
            .collect::<Vec<_>>()
    };
    let threads = [
        thread(&source, "remember the word alpha", None),
        thread(&fork, "now say the word beta", Some("src")),
    ];
    assert_eq!(bound(&threads), vec![("pty".into(), "fork".into())]);
    // Two unrelated threads shown on one screen still bind neither.
    let threads = [
        thread(&source, "remember the word alpha", None),
        thread(&fork, "now say the word beta", None),
    ];
    assert!(bound(&threads).is_empty());
}

#[test]
fn submit_window_parser_keeps_production_default_and_accepts_ms_override() {
    use std::time::Duration;
    let default = Duration::from_secs(SUBMIT_WINDOW);
    assert_eq!(parse_submit_window_ms(None), default);
    assert_eq!(parse_submit_window_ms(Some("")), default);
    assert_eq!(parse_submit_window_ms(Some("not-a-number")), default);
    assert_eq!(parse_submit_window_ms(Some("-1")), default);
    assert_eq!(parse_submit_window_ms(Some("0")), Duration::from_millis(0));
    assert_eq!(
        parse_submit_window_ms(Some(" 1000 ")),
        Duration::from_millis(1000)
    );
    assert_eq!(
        parse_submit_window_ms(Some("3500")),
        Duration::from_millis(3500)
    );
}

#[test]
fn entered_honors_test_submit_window_env_in_subprocess() {
    const NAME: &str = "recognition::tests::entered_honors_test_submit_window_env_in_subprocess";
    if let Ok(mode) = std::env::var("FIBO_SUBMIT_WINDOW_TEST_CHILD") {
        let transcript = Transcript {
            runtime: Agent::Codex,
            cli_id: "t0".into(),
            path: "/logs/t0.jsonl".into(),
            cwd: "/same".into(),
            updated: 1000,
        };
        let thread = ScreenThread {
            transcript: &transcript,
            key: None,
            at: Some(1000),
            began: None,
            cwd: "/same".into(),
            first: None,
            forked_from: None,
        };
        match mode.as_str() {
            "default" => {
                assert_eq!(
                    submit_window(),
                    std::time::Duration::from_secs(SUBMIT_WINDOW)
                );
                assert!(entered(&thread, &[1003]));
                assert!(!entered(&thread, &[1004]));
            }
            "zero" => {
                assert_eq!(submit_window(), std::time::Duration::from_millis(0));
                assert!(entered(&thread, &[1000]));
                assert!(!entered(&thread, &[1001]));
            }
            "one-sec" => {
                assert_eq!(submit_window(), std::time::Duration::from_millis(1000));
                assert!(entered(&thread, &[1001]));
                assert!(!entered(&thread, &[1002]));
            }
            other => panic!("unexpected mode: {other}"),
        }
        return;
    }

    for (mode, env_val) in [
        ("default", None),
        ("zero", Some("0")),
        ("one-sec", Some("1000")),
    ] {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", NAME, "--nocapture", "--test-threads=1"])
            .env("FIBO_SUBMIT_WINDOW_TEST_CHILD", mode)
            .env_remove("FIBO_TEST_SUBMIT_WINDOW_MS");
        if let Some(val) = env_val {
            cmd.env("FIBO_TEST_SUBMIT_WINDOW_MS", val);
        }
        let out = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "mode={mode}\n{stdout}{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
/// Linux and macOS CI, 2026-12-29: the terminal of a `--no-daemon` Codex said 「仅显示状态」,
/// and an Agent running a command could not be stopped.
#[test]
fn a_command_that_has_not_run_its_program_yet_is_not_another_agent() {
    let asked = std::cell::RefCell::new(vec![]);
    let seen = described(vec![(1, 0), (2, 1), (3, 2), (4, 1), (5, 0)], |pid| {
        // A second look finds the program.
        let again = asked.borrow().contains(&pid);
        asked.borrow_mut().push(pid);
        let line = match pid {
            1 => "codex --no-daemon",
            2 | 3 if !again => "codex --no-daemon",
            4 => "codex exec review",
            5 => "codex --no-daemon",
            _ => "/bin/sleep 1.5",
        };
        line.split(' ').map(str::to_owned).collect()
    });
    let agents: Vec<_> = (seen.iter().filter(|p| p.runtime.is_some()))
        .map(|p| (p.pid, p.no_daemon))
        .collect();
    // A Codex of its own, below the first or in another terminal, still counts.
    assert_eq!(agents, [(1, true), (4, false), (5, true)]);
}
