//! The model picked on the phone's new task page: `agents` lists what each CLI keeps on disk,
//! `open` hands the one picked to that CLI's own flags, and one it never listed opens nothing.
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

/// A CLI that writes each argument on its own line, then says it is up.
fn fake(bin: &Path, name: &str, said: &Path) {
    let said = shell_quote(&said.to_string_lossy());
    let body = format!("printf '%s\\n' \"$@\" > {said}\necho STARTED\nexec sleep 60");
    script(&bin.join(name), &body);
}

fn read(said: &Path) -> String {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let text = fs::read_to_string(said).unwrap_or_default();
        if !text.is_empty() || Instant::now() > end {
            return text;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_new_task_starts_with_the_model_picked_out_of_the_clis_own_list() {
    let h = Host::start();
    let work = scratch(&h, "work");
    let bin = scratch(&h, "bin");
    let (claude_home, codex_home) = (scratch(&h, "claude-home"), scratch(&h, "codex-home"));
    let (claude_said, codex_said) = (h.root.join("claude.txt"), h.root.join("codex.txt"));
    fake(&bin, "claude", &claude_said);
    fake(&bin, "codex", &codex_said);
    let shell = bin.join("fake-shell");
    let path = shell_quote(&bin.to_string_lossy());
    script(
        &shell,
        &format!(
            "while [ \"$1\" = -l ] || [ \"$1\" = -i ]; do shift; done\nPATH={path}:$PATH exec /bin/sh \"$@\""
        ),
    );
    fs::create_dir_all(claude_home.join("cache/model-catalog")).unwrap();
    let catalog = json!({ "fetchedAt": 1, "catalog": { "config": { "models": [
        { "id": "claude-opus-5-6", "name": "Opus 5.6", "section": "main",
          "runtime": { "effort_levels": ["low", "high"] } },
        { "id": "claude-opus-4-8[1m]", "name": "Opus 4.8", "section": "overflow" },
    ] } } });
    fs::write(
        claude_home.join("cache/model-catalog/tok-1-cc.json"),
        catalog.to_string(),
    )
    .unwrap();
    fs::write(
        claude_home.join("settings.json"),
        r#"{"model":"claude-opus-5-6"}"#,
    )
    .unwrap();
    let cache = json!({ "models": [{ "slug": "gpt-6.2-sol", "display_name": "GPT-6.2-Sol",
        "visibility": "list", "supported_reasoning_levels": [{ "effort": "low" }] }] });
    fs::write(codex_home.join("models_cache.json"), cache.to_string()).unwrap();
    let mut r = Remote::open(
        &h,
        None,
        &[
            ("SHELL", shell.as_path()),
            ("CLAUDE_CONFIG_DIR", claude_home.as_path()),
            ("CODEX_HOME", codex_home.as_path()),
        ],
    );
    assert!(r.ops().iter().any(|o| o == "openmodel"));

    let got = r.ok(json!({ "op": "agents" }));
    let of = |id: &str| -> Value {
        let mut all = got["agents"].as_array().unwrap().iter();
        all.find(|a| a["id"] == id).unwrap().clone()
    };
    let claude = of("claude");
    assert_eq!(claude["default_model"], "claude-opus-5-6");
    assert_eq!(claude["models"][0]["label"], "Opus 5.6");
    assert_eq!(claude["models"][0]["efforts"], json!(["low", "high"]));
    assert_eq!(claude["models"][1]["older"], true);
    assert_eq!(of("codex")["models"][0]["key"], "gpt-6.2-sol");
    assert_eq!(of("grok")["models"], json!([]));

    let before = h.workspace().terminals.len();
    let cwd = work.to_string_lossy();
    for (agent, model, effort) in [
        ("claude", "claude-opus-9; touch x", None),
        ("claude", "claude-opus-5-6", Some("ultra")),
        ("grok", "grok-5", None),
    ] {
        r.error(
            json!({ "op": "open", "cwd": cwd, "agent": agent, "prompt": "x",
            "model": model, "effort": effort, "request": format!("bad-{agent}-{model}") }),
        );
    }
    r.error(json!({ "op": "open", "cwd": cwd, "model": "claude-opus-5-6", "request": "shell" }));
    assert_eq!(h.workspace().terminals.len(), before, "nothing opened");

    // Words that begin with a dash still follow the flags as words.
    let ask = json!({ "op": "open", "cwd": cwd, "agent": "claude", "prompt": "-修一下",
        "model": "claude-opus-4-8[1m]", "request": "c1" });
    let opened = r.ok(ask.clone());
    h.wait_screen(opened["terminal"].as_str().unwrap(), "STARTED");
    assert_eq!(
        read(&claude_said),
        "--model\nclaude-opus-4-8[1m]\n--\n-修一下\n"
    );
    // Sent again after a lost reply: the same tab. With another model it is another request.
    assert_eq!(r.ok(ask.clone())["terminal"], opened["terminal"]);
    let mut other = ask;
    other["model"] = "claude-opus-5-6".into();
    r.error(other);

    let opened = r.ok(
        json!({ "op": "open", "cwd": cwd, "agent": "codex", "prompt": "go",
        "model": "gpt-6.2-sol", "effort": "low", "request": "x1" }),
    );
    h.wait_screen(opened["terminal"].as_str().unwrap(), "STARTED");
    assert_eq!(
        read(&codex_said),
        "--model\ngpt-6.2-sol\n-c\nmodel_reasoning_effort=low\ngo\n"
    );
}
