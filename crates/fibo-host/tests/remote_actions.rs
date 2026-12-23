//! What the phone can start, through `fibo remote --stdio`: the Agents a new task offers
//! (`agents`).
#[path = "remote_v2/common.rs"]
mod common;
use common::*;
use fibo_core::model::shell_quote;
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A login shell that finds only what is in `bin`: the host asks its own, so it is put in this
/// process's environment before the host starts.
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
