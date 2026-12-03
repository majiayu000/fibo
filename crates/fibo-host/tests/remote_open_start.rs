//! What the phone's 新任务, a todo's 开始 and 接着做 tell the host they start: the Agent with
//! its first message exactly as the command line hands it over, or the conversation it picks
//! back up. The host keeps it until the terminal runs a conversation
//! (`Workspace::agent_starts`): a task the TUI redraws (OpenCode's `┃`, Codex's rendered
//! backticks) is tied by it, and a CLI resumed with nothing to say is tied before it speaks.
#[path = "remote_v2/common.rs"]
mod common;
use common::*;
use fibo_core::{agent::Agent, model::*, protocol::*};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::process::Command;

/// A CLI that only says it is up: nothing binds it, so what the host keeps for it stays.
fn fake(bin: &Path, name: &str) {
    let path = bin.join(name);
    fs::write(&path, "#!/bin/sh\necho STARTED\nexec sleep 60\n").unwrap();
    Command::new("chmod").arg("+x").arg(&path).status().unwrap();
}

fn started(h: &Host, terminal: &str) -> AgentStart {
    h.workspace()
        .agent_starts
        .get(terminal)
        .cloned()
        .unwrap_or_else(|| panic!("the host kept nothing for {terminal}"))
}

#[test]
fn named_open_replays_the_original_terminal_after_the_todo_is_edited() {
    let h = Host::start();
    let shell = scratch(&h, "open-receipt-shell");
    fake(&shell, "shell");
    let shell = shell.join("shell");
    let work = scratch(&h, "open-receipt-work");
    let task = Task {
        id: "todo".into(),
        space: "s".into(),
        title: "Original task".into(),
        description: "Original instructions".into(),
        acceptance: vec![],
        agent: Agent::Codex,
    };
    h.call(Request::Edit {
        edit: Edit::AddTask(task.clone()),
        request: None,
    })
    .unwrap();
    let mut phone = Remote::open(&h, None, &[("SHELL", &shell)]);
    let open = json!({"op": "open", "task": "todo", "cwd": work, "request": "start"});
    let first = phone.ok(open.clone());
    let terminal = first["terminal"].as_str().unwrap();
    h.wait_screen(terminal, "STARTED");
    let original = h.workspace().terminals[0].clone();
    let first_prompt = started(&h, terminal).prompt;
    h.call(Request::Edit {
        edit: Edit::UpdateTask(Task {
            title: "Renamed on the desktop".into(),
            description: "Different instructions".into(),
            ..task
        }),
        request: None,
    })
    .unwrap();
    drop(phone);
    let mut phone = Remote::open(&h, None, &[("SHELL", &shell)]);
    assert_eq!(phone.ok(open.clone()), first);
    for (field, value) in [
        ("prompt", json!("different prompt")),
        ("cwd", json!("/usr")),
        ("agent", json!("claude")),
        ("space", json!("different space")),
        ("task", json!("different task")),
        ("resume", json!("different resume")),
        ("images", json!(["different image"])),
    ] {
        let mut changed = open.clone();
        changed[field] = value;
        let error = phone.error(changed);
        assert!(
            error.contains("already used with different arguments"),
            "{field}: {error}"
        );
    }
    let mut next_id = open.clone();
    next_id["request"] = json!("another-start");
    assert!(phone.error(next_id).contains("已有对话在启动或运行"));
    let mut other = Remote::open(&h, None, &[("SHELL", &shell)]);
    other
        .ok(json!({"op": "hello", "version": fibo_remote::protocol::VERSION, "client": "phone-2"}));
    assert!(other.error(open.clone()).contains("已有对话在启动或运行"));

    h.call(Request::Edit {
        edit: Edit::CreateTab {
            tab: Tab {
                id: "moved-tab".into(),
                space: "s".into(),
                default_task: None,
                title: "Moved".into(),
                layout: Some(fibo_core::layout::Layout::Leaf(terminal.to_owned())),
            },
        },
        request: None,
    })
    .unwrap();
    let moved = phone.ok(open.clone());
    assert_eq!(
        moved,
        json!({"terminal": terminal, "tab": "moved-tab", "space": "s"})
    );
    let after = h.workspace();
    assert_eq!(after.terminals.len(), 1);
    assert_eq!(after.terminals[0].pid, original.pid);
    assert_eq!(started(&h, terminal).prompt, first_prompt);
    h.call(Request::Edit {
        edit: Edit::CloseTab {
            id: "moved-tab".into(),
            expect: Some(vec![terminal.to_owned()]),
        },
        request: None,
    })
    .unwrap();
    assert!(phone.error(open).contains("画面不存在"));
    let after_close = h.workspace();
    assert!(after_close.terminal_tab(terminal).is_none());
    assert!(after_close.terminals.iter().all(|t| t.id == terminal));
    eprintln!(
        "original PID {:?}, replay recovered first and moved tabs, one process",
        original.pid
    );
}

#[test]
fn each_way_the_phone_starts_an_agent_tells_the_host_what_with() {
    let h = Host::start();
    let work = scratch(&h, "work");
    let bin = scratch(&h, "bin");
    fake(&bin, "claude");
    fake(&bin, "codex");
    let shell = bin.join("fake-shell");
    fs::write(
        &shell,
        format!(
            "#!/bin/sh\nwhile [ \"$1\" = -l ] || [ \"$1\" = -i ]; do shift; done\nPATH={}:$PATH exec /bin/sh \"$@\"\n",
            shell_quote(&bin.to_string_lossy())
        ),
    )
    .unwrap();
    Command::new("chmod")
        .arg("+x")
        .arg(&shell)
        .status()
        .unwrap();
    let mut r = Remote::open(&h, None, &[("SHELL", shell.as_path())]);
    let cwd = work.to_string_lossy();

    // A new task: a leading dash, quotes, backticks and a second line, as typed.
    let task = "--keep \"double\" 'single' and `sh job.sh`\nLine two: reply with only OK";
    let opened = r
        .ok(json!({ "op": "open", "cwd": cwd, "agent": "codex", "prompt": task, "request": "n1" }));
    let terminal = opened["terminal"].as_str().unwrap().to_owned();
    h.wait_screen(&terminal, "STARTED");
    let start = started(&h, &terminal);
    assert_eq!(
        (
            start.agent,
            start.prompt.as_deref(),
            start.resume.as_deref()
        ),
        (Agent::Codex, Some(task), None)
    );
    assert!(start.at > 0, "the host stamps when it started it");

    // Pictures: Claude Code's first message is the words with each picture after them.
    let pic = r.ok(json!({ "op": "image", "data": "iVBORw0KGgo=" }))["path"]
        .as_str()
        .unwrap()
        .to_owned();
    let opened = r.ok(
        json!({ "op": "open", "cwd": cwd, "agent": "claude", "prompt": "看图",
        "images": [pic], "request": "c1" }),
    );
    let terminal = opened["terminal"].as_str().unwrap().to_owned();
    h.wait_screen(&terminal, "STARTED");
    let want = format!("看图\n\n@{pic}");
    assert_eq!(
        started(&h, &terminal).prompt.as_deref(),
        Some(want.as_str())
    );

    // A todo's 开始: its handoff, several lines, is the first message.
    h.call(Request::Edit {
        request: None,
        edit: Edit::AddTask(Task {
            id: "t1".into(),
            space: "s".into(),
            title: "修键盘".into(),
            description: "按键重复，先查驱动".into(),
            acceptance: vec![],
            agent: Agent::Codex,
        }),
    })
    .unwrap();
    let first_task = json!({ "op": "open", "task": "t1", "cwd": cwd, "request": "t1" });
    let opened = r.ok(first_task.clone());
    let terminal = opened["terminal"].as_str().unwrap().to_owned();
    h.wait_screen(&terminal, "STARTED");
    let w = h.workspace();
    let handoff = w.task_handoff(
        w.tasks.iter().find(|t| t.id == "t1").unwrap(),
        "fibo todo note",
    );
    assert!(handoff.contains('\n'));
    assert_eq!(
        started(&h, &terminal).prompt.as_deref(),
        Some(handoff.as_str())
    );

    let mut second_phone = Remote::open(&h, None, &[("SHELL", shell.as_path())]);
    let attempt =
        |request: &str| json!({ "op": "open", "task": "t1", "cwd": cwd, "request": request });
    let running = second_phone.error(attempt("second-task"));
    assert!(running.contains("已有对话在启动或运行"), "{running}");
    assert_eq!(r.ok(first_task.clone()), opened);
    let count = h.workspace().terminals.len();
    h.call(Request::Edit {
        request: None,
        edit: Edit::SetTaskOutcome {
            id: "t1".into(),
            outcome: Outcome::Completed,
            seen: None,
        },
    })
    .unwrap();
    let completed = second_phone.error(attempt("late-task"));
    assert!(completed.contains("已经收尾"), "{completed}");
    assert_eq!(
        r.ok(first_task),
        opened,
        "the original receipt survives task completion"
    );
    assert_eq!(
        h.workspace().terminals.len(),
        count,
        "neither stale start spawned a process"
    );
    eprintln!("second start refused while first is preparing; completed task refused; original tab returned");

    // 接着做: the conversation it resumes, in its CLI's own id.
    h.codex("old", &work, &[], "sleep 60");
    let old = h.workspace().current_agent("old").unwrap().clone();
    h.call(Request::Stop { id: "old".into() }).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while h.workspace().current_agent("old").is_some() {
        assert!(
            std::time::Instant::now() < until,
            "the old pane never ended"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let opened = r.ok(json!({ "op": "open", "resume": old.id, "request": "r1" }));
    let terminal = opened["terminal"].as_str().unwrap().to_owned();
    h.wait_screen(&terminal, "STARTED");
    let start = started(&h, &terminal);
    assert_eq!(
        (start.agent, start.prompt, start.resume),
        (Agent::Codex, None, Some(old.cli_session_id))
    );

    // A plain shell starts no Agent: nothing kept.
    let opened = r.ok(json!({ "op": "open", "cwd": cwd, "request": "s1" }));
    let terminal = opened["terminal"].as_str().unwrap();
    assert!(!h.workspace().agent_starts.contains_key(terminal));
}

#[test]
fn a_resume_owns_its_conversation_before_the_cli_binds() {
    use rusqlite::Connection;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    let h = Host::start();
    let work = scratch(&h, "resume-work");
    let shell = h.root.join("slow-start");
    // This shell never reaches Ctrl/Alt input or writes a log. Keep the host between
    // launching a real child and binding it to the conversation until the test stops it.
    fs::write(&shell, "#!/bin/sh\necho STARTED\nexec /bin/sleep 60\n").unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o700)).unwrap();
    let mut a = Remote::open(&h, None, &[("SHELL", shell.as_path())]);
    let mut b = Remote::open(&h, None, &[("SHELL", shell.as_path())]);
    assert!(b.ok(json!({ "op": "hello", "version": fibo_remote::protocol::VERSION, "client": "other-phone" })).is_object());

    let request = |id: &str, session: &str| json!({"op":"open", "request":id, "resume":session});
    let desk = |terminal: &str, session: &AgentSession| Request::Launch {
        id: terminal.into(),
        space: "s".into(),
        argv: vec![
            "/bin/sh".into(),
            "-c".into(),
            "echo STARTED; exec /bin/sleep 60".into(),
        ],
        cwd: work.to_string_lossy().into_owned(),
        cols: 80,
        rows: 24,
        scheme: Default::default(),
        colors: None,
        start: Some(AgentStart::resuming(
            session.runtime,
            &session.cli_session_id,
        )),
    };
    let stop = |id: &str| {
        h.call(Request::Stop { id: id.into() }).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while {
            let w = h.workspace();
            w.terminals
                .iter()
                .any(|t| t.id == id && t.state != ProcessState::Exited)
                || w.agent_starts.contains_key(id)
        } {
            assert!(Instant::now() < until, "terminal {id} never ended");
            std::thread::sleep(Duration::from_millis(20));
        }
    };

    h.codex("first-history", &work, &[], "sleep 60");
    let first = h
        .workspace()
        .current_agent("first-history")
        .unwrap()
        .clone();
    let select = a.ok(request("already-bound", &first.id));
    assert_eq!(select["terminal"], "first-history");
    assert_eq!(select["existing"], true);
    let mut text = request("bound-words", &first.id);
    text["prompt"] = json!("new words");
    assert!(a.error(text).contains("本次内容未发送"));
    let image = a.ok(json!({ "op": "image", "data": "iVBORw0KGgo=" }));
    let mut image_only = request("bound-image", &first.id);
    image_only["images"] = json!([image["path"]]);
    assert!(a.error(image_only).contains("本次内容未发送"));
    assert!(h.call(desk("stale-desktop", &first)).is_err());
    stop("first-history");

    // A rejected placement never fences this session against a new attempt.
    let db = Connection::open(h.root.join("workbench.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_tab BEFORE INSERT ON tabs
         BEGIN SELECT RAISE(ABORT, 'test tab write failed'); END;",
    )
    .unwrap();
    let retry = request("first-resume", &first.id);
    assert!(a.error(retry.clone()).contains("test tab write failed"));
    assert!(h.workspace().agent_starts.is_empty());
    db.execute_batch("DROP TRIGGER reject_tab").unwrap();

    let opened = a.ok(retry.clone());
    let id = opened["terminal"].as_str().unwrap();
    h.wait_screen(id, "STARTED");
    let before = h.workspace();
    assert!(before.current_agent(id).is_none());
    assert_eq!(
        started(&h, id).resume.as_deref(),
        Some(first.cli_session_id.as_str())
    );
    let pid = before
        .terminals
        .iter()
        .find(|t| t.id == id)
        .unwrap()
        .pid
        .unwrap();
    assert_eq!(a.ok(retry), opened);
    let competing = request("second-resume", &first.id);
    let same = b.error(competing.clone());
    assert!(same.contains("这段对话已在运行或正在恢复"), "{same}");
    let desk_refused = h.call(desk("desk-race", &first)).unwrap_err();
    assert!(desk_refused
        .to_string()
        .contains("这段对话已在运行或正在恢复"));
    let after = h.workspace();
    assert_eq!(after.terminals, before.terminals);
    assert_eq!(after.tabs, before.tabs);
    eprintln!(
        "held terminal {id} pid {pid}: second phone and direct desktop refused while still unbound"
    );

    // Another historical conversation in the same folder can still be restored.
    h.codex("other-history", &work, &[], "sleep 60");
    let other = h
        .workspace()
        .current_agent("other-history")
        .unwrap()
        .clone();
    stop("other-history");
    let independent = a.ok(request("other-resume", &other.id));
    let other_id = independent["terminal"].as_str().unwrap();
    assert_ne!(id, other_id);
    h.wait_screen(other_id, "STARTED");

    // The successful first resume's real exit releases the fence and the second
    // request is free to try again with its existing ID.
    stop(id);
    let reopened = b.ok(competing);
    let replacement = reopened["terminal"].as_str().unwrap();
    assert_ne!(id, replacement);
    h.wait_screen(replacement, "STARTED");
    assert_eq!(
        started(&h, replacement).resume.as_deref(),
        Some(first.cli_session_id.as_str())
    );
    eprintln!("after pid {pid} exited: first conversation could reopen in {replacement}; other {other_id} stayed active");
}
