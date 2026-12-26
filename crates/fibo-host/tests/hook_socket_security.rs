#![cfg(unix)]
//! Guards host IPC privilege separation: `hook.sock` accepts `Request::Hook` alone and
//! rejects admin/control requests, while per-terminal capability tokens (`MOORING_HOOK_TOKEN`)
//! prevent forged terminal claims across detached hooks and host takeovers.
#[path = "support/tied.rs"]
mod tied;
use fibo_core::{model::*, protocol::*};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use tied::SpawnTied;

struct Host {
    child: tied::Tied,
    root: PathBuf,
}

impl Host {
    fn start(root: &Path) -> Self {
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "hook_security_daemon",
                "--nocapture",
            ])
            .env("MOORING_FIXTURE_RUNTIME", root)
            .env("MOORING_REMOTE_EXE", env!("CARGO_BIN_EXE_fibo"))
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn_tied()
            .unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        while rpc(&root.join("workbench.sock"), &Request::Workspace).is_err()
            || !root.join("hook.sock").exists()
        {
            assert!(
                Instant::now() < until,
                "host never listened on both sockets"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Self {
            child,
            root: root.to_owned(),
        }
    }

    fn take_over(mut self) -> Self {
        let root = self.root.clone();
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "hook_security_takeover_daemon",
                "--nocapture",
            ])
            .env("MOORING_FIXTURE_RUNTIME", &root)
            .env("MOORING_REMOTE_EXE", env!("CARGO_BIN_EXE_fibo"))
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn_tied()
            .unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            if self.child.try_wait().unwrap().is_some()
                && rpc(&root.join("workbench.sock"), &Request::Workspace).is_ok()
                && root.join("hook.sock").exists()
            {
                break;
            }
            assert!(Instant::now() < until, "takeover host never took over");
            std::thread::sleep(Duration::from_millis(25));
        }
        Self { child, root }
    }

    fn workspace(&self) -> Workspace {
        match rpc(&self.root.join("workbench.sock"), &Request::Workspace).unwrap() {
            Reply::Workspace(w) => w,
            other => panic!("unexpected workspace reply: {other:?}"),
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.child.kill_tree();
    }
}

#[test]
#[ignore = "subprocess fixture daemon for hook_socket_security"]
fn hook_security_daemon() {
    let root = PathBuf::from(std::env::var_os("MOORING_FIXTURE_RUNTIME").unwrap());
    fibo_host::serve_with_roots(&root, vec![(Agent::Claude, root.join("logs/claude"))]).unwrap();
}

#[test]
#[ignore = "subprocess fixture takeover daemon for hook_socket_security"]
fn hook_security_takeover_daemon() {
    let root = PathBuf::from(std::env::var_os("MOORING_FIXTURE_RUNTIME").unwrap());
    fibo_host::serve_taking_over(
        &root,
        vec![(Agent::Claude, root.join("logs/claude"))],
        7,
        None,
    )
    .unwrap();
}

fn wait_file(path: &Path) -> String {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(text) = fs::read_to_string(path) {
            if !text.trim().is_empty() {
                return text;
            }
        }
        assert!(Instant::now() < until, "timed out waiting for {path:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn hook_socket_refuses_non_hook_requests_and_enforces_terminal_tokens_across_takeover() {
    let root = std::env::temp_dir().join(format!("kl-hk-{}", uuid::Uuid::new_v4().simple()));
    let h = Host::start(&root);
    let admin = root.join("workbench.sock");
    let hook_sock = root.join("hook.sock");

    // 1. hook.sock refuses every non-Hook control request before dispatch.
    for forbidden in [
        Request::Workspace,
        Request::Handoff,
        Request::WatchPane {
            id: "t1".into(),
            clipboard: true,
        },
        Request::ClaimInput,
        Request::RemotePair {
            name: "evil".into(),
            role: "full".into(),
        },
        Request::Attach {
            id: "t1".into(),
            takeover: true,
            watch: false,
            clipboard: false,
        },
        Request::SendText {
            session: None,
            id: "t1".into(),
            text: "ls".into(),
            submit: true,
        },
        Request::Edit {
            request: None,
            edit: Edit::AddSpace(Space {
                id: "evil".into(),
                name: "Evil".into(),
                cwd: "/tmp".into(),
            }),
        },
    ] {
        let err = rpc(&hook_sock, &forbidden)
            .expect_err("hook.sock must refuse non-hook request")
            .to_string();
        assert!(
            err.contains("hook socket accepts hook requests only"),
            "unexpected error for {forbidden:?}: {err}"
        );
    }

    // 2. Launch a managed terminal and capture its MOORING_HOOK_TOKEN & PID.
    rpc(
        &admin,
        &Request::Edit {
            request: None,
            edit: Edit::AddSpace(Space {
                id: "s".into(),
                name: "Sec".into(),
                cwd: "/tmp".into(),
            }),
        },
    )
    .unwrap();
    let tok_file = root.join("token.txt");
    let pid_file = root.join("pid.txt");
    let script = format!(
        "printf '%s' \"$MOORING_HOOK_TOKEN\" > '{}'; printf '%s' \"$$\" > '{}'; sleep 30",
        tok_file.display(),
        pid_file.display()
    );
    rpc(
        &admin,
        &Request::Launch {
            id: "t1".into(),
            space: "s".into(),
            argv: vec!["/bin/sh".into(), "-c".into(), script],
            cwd: "/tmp".into(),
            cols: 80,
            rows: 24,
            scheme: Default::default(),
            colors: None,
            start: None,
        },
    )
    .unwrap();
    let token = wait_file(&tok_file);
    let real_pid: u32 = wait_file(&pid_file).trim().parse().unwrap();
    assert!(
        !token.is_empty(),
        "terminal must receive MOORING_HOOK_TOKEN"
    );

    let log = root.join("logs/claude/session.jsonl");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    fs::write(
        &log,
        "{\"type\":\"user\",\"sessionId\":\"c-1\",\"cwd\":\"/tmp\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n",
    )
    .unwrap();

    // 3. Unrelated PID without token claiming running terminal t1 is rejected on both sockets.
    let forged_no_token = Request::Hook {
        runtime: Agent::Claude,
        pid: 999_999,
        cli_session_id: "c-1".into(),
        transcript: log.to_string_lossy().into_owned(),
        ended: false,
        event: Some("UserPromptSubmit".into()),
        facts: Default::default(),
        terminal: Some("t1".into()),
        token: None,
        cwd: "/tmp".into(),
    };
    for sock in [&hook_sock, &admin] {
        let err = rpc(sock, &forged_no_token)
            .expect_err("forged terminal claim without token must fail")
            .to_string();
        assert!(err.contains("token"), "{err}");
    }

    // 4. Wrong token is rejected even when the PID is genuinely inside t1.
    let wrong_token = Request::Hook {
        runtime: Agent::Claude,
        pid: real_pid,
        cli_session_id: "c-1".into(),
        transcript: log.to_string_lossy().into_owned(),
        ended: false,
        event: Some("UserPromptSubmit".into()),
        facts: Default::default(),
        terminal: Some("t1".into()),
        token: Some("wrong-token".into()),
        cwd: "/tmp".into(),
    };
    let err = rpc(&hook_sock, &wrong_token)
        .expect_err("wrong token must be rejected")
        .to_string();
    assert!(err.contains("token"), "{err}");

    // 5. Valid token succeeds on hook.sock even with an exited/detached PID.
    let valid_detached = Request::Hook {
        runtime: Agent::Claude,
        pid: 999_999,
        cli_session_id: "c-1".into(),
        transcript: log.to_string_lossy().into_owned(),
        ended: false,
        event: Some("UserPromptSubmit".into()),
        facts: Default::default(),
        terminal: Some("t1".into()),
        token: Some(token.clone()),
        cwd: "/tmp".into(),
    };
    assert!(matches!(
        rpc(&hook_sock, &valid_detached).unwrap(),
        Reply::Ok
    ));
    assert!(
        h.workspace().current_agent("t1").is_some(),
        "valid hook over hook.sock must bind session"
    );

    // 6. Per-terminal token survives host handoff/takeover and hook.sock keeps enforcing it.
    let h2 = h.take_over();
    let err = rpc(&hook_sock, &forged_no_token)
        .expect_err("after takeover, missing token must still be rejected")
        .to_string();
    assert!(err.contains("token"), "{err}");
    assert!(matches!(
        rpc(&hook_sock, &valid_detached).unwrap(),
        Reply::Ok
    ));

    // 7. The real `fibo hook` CLI reaches `hook.sock` using MOORING_HOOK_TOKEN.
    let mut cli = Command::new(env!("CARGO_BIN_EXE_fibo"))
        .args(["hook", "--agent", "claude", "--runtime"])
        .arg(&root)
        .env("MOORING_TERMINAL", "t1")
        .env("MOORING_HOOK_TOKEN", &token)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let payload = serde_json::json!({
            "session_id": "c-1",
            "transcript_path": log.to_string_lossy(),
            "hook_event_name": "PostToolUse",
            "cwd": "/tmp"
        });
        cli.stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
    }
    let out = cli.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "fibo hook CLI failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    drop(h2);
    let _ = fs::remove_dir_all(&root);
}
