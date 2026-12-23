//! What the phone can start and leave ticked, through `fibo remote --stdio`: the Agents a new
//! task offers (`agents`), and 额度恢复后接着做 on a card (`continueafter`).
#[path = "remote_v2/common.rs"]
mod common;
use common::*;
use fibo_core::model::shell_quote;
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A login shell that finds only what is in `bin`: the host asks its own, so it is put in this
/// process's environment before the host starts. The other test here asks no shell.
fn shell_finding(names: &[&str]) -> std::path::PathBuf {
    let bin = std::env::temp_dir().join(format!("kl-bin-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&bin).unwrap();
    for name in names {
        script(&bin.join(name), "exec sleep 60");
    }
    let shell = bin.join("zsh");
    script(
        &shell,
        &format!(
            "while [ \"$1\" = -l ] || [ \"$1\" = -i ]; do shift; done\nPATH={}\nexec /bin/sh \"$@\"",
            shell_quote(&bin.to_string_lossy())
        ),
    );
    // macOS checks a new file the first time it runs, for seconds on a busy machine; the host
    // gives its shell five.
    let warm = std::process::Command::new(&shell)
        .args(["-c", ":"])
        .status();
    assert!(warm.unwrap().success());
    std::env::set_var("SHELL", &shell);
    bin
}

#[test]
fn a_phone_learns_which_agents_this_computer_can_start() {
    let bin = shell_finding(&["codex", "gemini", "kimi"]);
    let h = Host::start();
    let mut r = Remote::open(&h, None, &[]);
    assert!(r.ops().iter().any(|o| o == "agents"));
    let got = r.ok(json!({ "op": "agents" }));
    let of = |id: &str| -> Value {
        (got["agents"].as_array().unwrap().iter())
            .find(|a| a["id"] == id)
            .unwrap_or_else(|| panic!("no {id} in {got}"))
            .clone()
    };
    assert_eq!(of("codex")["installed"], true);
    assert_eq!(of("codex")["images"], true);
    assert_eq!(of("gemini")["installed"], true);
    assert_eq!(of("gemini")["images"], false);
    assert_eq!(of("grok")["installed"], false, "known here, not installed");
    assert_eq!(of("kimi")["message"], false);
    let default = h.workspace().settings.default_agent;
    assert_eq!(got["default"], default.key().to_lowercase());

    // The refusal is the host's too, before anything opens.
    let work = scratch(&h, "work");
    let refused = r.error(json!({ "op": "open", "cwd": work, "agent": "kimi",
        "prompt": "fix the bug", "request": "k1" }));
    assert!(refused.contains("Kimi"), "{refused}");
    assert!(h.workspace().terminals.is_empty());

    for role in ["view", "answer"] {
        let mut r = Remote::open(&h, Some(role), &[]);
        assert!(!r.ops().iter().any(|o| o == "agents"), "{role}");
        r.error(json!({ "op": "agents" }));
    }
    fs::remove_dir_all(bin).unwrap();
}

#[test]
fn a_phone_ticks_going_on_after_the_limit_for_the_turn_it_saw() {
    let h = Host::start();
    let work = scratch(&h, "work");
    let now = jiff::Zoned::now();
    let at = now.checked_add(jiff::Span::new().days(1)).unwrap();
    let limit = format!(
        "You’ve hit your usage limit. Try again at {} 7:04 AM.",
        at.strftime("%b %-d, %Y")
    );
    let stamp = now.timestamp().to_string();
    let event = |payload: Value| json!({"type":"event_msg","timestamp":stamp,"payload":payload});
    h.codex(
        "t",
        &work,
        &[
            event(json!({"type":"task_started","turn_id":"t1"})),
            event(json!({"type":"user_message","message":"fix the bug"})),
            event(
                json!({"type":"task_complete","turn_id":"t1","last_agent_message":null,
                "error":{"message":limit,"codex_error_info":"usage_limit_exceeded"}}),
            ),
        ],
        "echo READY; read done",
    );
    let card = |r: &mut Remote| -> Value {
        let list = r.ok(json!({ "op": "list" }));
        (list["terminals"].as_array().unwrap().iter())
            .find(|c| c["id"] == "t")
            .unwrap()
            .clone()
    };
    let mut r = Remote::open(&h, None, &[]);
    assert!(r.ops().iter().any(|o| o == "continueafter"));
    let until = Instant::now() + Duration::from_secs(30);
    let offered = loop {
        let c = card(&mut r);
        if c["continue_after"].is_object() {
            break c;
        }
        assert!(Instant::now() < until, "never offered: {c}");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(offered["continue_after"]["ticked"], false);
    let set = |on: Value, turn: &Value, request: &str| {
        json!({ "op": "continueafter", "session": offered["session"], "turn": turn,
            "on": on, "request": request })
    };
    let turn = &offered["turn"];
    let ticked = |h: &Host| {
        let w = h.workspace();
        w.scheduled_for(offered["session"].as_str().unwrap())
            .is_some()
    };

    for role in ["view", "answer"] {
        let mut phone = Remote::open(&h, Some(role), &[]);
        assert!(!phone.ops().iter().any(|o| o == "continueafter"), "{role}");
        phone.error(set(true.into(), turn, "no"));
        // Still told what will happen.
        assert_eq!(card(&mut phone)["continue_after"]["ticked"], false);
    }
    r.error(set(true.into(), &"another-turn".into(), "stale"));
    r.error(set(Value::Null, turn, "neither"));
    assert!(!ticked(&h));

    r.ok(set(true.into(), turn, "on-1"));
    assert!(ticked(&h));
    let shown = card(&mut r)["continue_after"].clone();
    assert_eq!(shown["ticked"], true);
    assert!(!shown["line"].as_str().unwrap().is_empty());
    r.error(set(false.into(), &"another-turn".into(), "stale-off"));
    assert!(ticked(&h));

    r.ok(set(false.into(), turn, "off-1"));
    assert!(!ticked(&h));
    // The first request again, its reply lost: answered, not ticked anew.
    r.ok(set(true.into(), turn, "on-1"));
    assert!(!ticked(&h));
}
