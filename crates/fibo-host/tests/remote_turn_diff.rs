//! `diff` with `turn` through `fibo remote --stdio`: what a conversation changed this turn, as
//! its log says, whatever Git thinks of the folder; and `file` answering source and pictures.
//! Both for the full role only.
#[path = "remote_v2/common.rs"]
mod common;
use common::*;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

const BEFORE: &str = "2026-11-06T11:00:00Z";
const THEN: &str = "2026-11-06T12:00:00Z";
/// `THEN` in seconds.
const THEN_AT: u64 = 1_793_966_400;

fn user(cwd: &Path, u: &str, at: &str, text: &str) -> Value {
    json!({"type":"user","uuid":u,"timestamp":at,"cwd":cwd,"entrypoint":"cli","userType":"external","message":{"content":text}})
}
/// An edit as Claude Code logs it: the call, and a result that holds the patch.
fn edit(u: &str, at: &str, path: &Path, was: &str, now: &str) -> [Value; 2] {
    let path = path.to_string_lossy();
    [
        json!({"type":"assistant","uuid":format!("{u}-call"),"timestamp":at,"message":{"content":[{"type":"tool_use","id":u,"name":"Edit",
            "input":{"file_path":path,"old_string":was,"new_string":now}}]}}),
        json!({"type":"user","uuid":format!("{u}-result"),"timestamp":at,"message":{"content":[{"type":"tool_result","tool_use_id":u,"content":"ok"}]},
            "toolUseResult":{"filePath":path,"structuredPatch":[{"oldStart":1,"newStart":1,"lines":[format!("-{was}"),format!("+{now}")]}]}}),
    ]
}
fn said(u: &str, at: &str, text: &str) -> Value {
    json!({"type":"assistant","uuid":u,"timestamp":at,"message":{"content":[{"type":"text","text":text}]}})
}

/// The turn's changes once the host has read the log.
fn turn_of(r: &mut Remote, terminal: &str, files: usize) -> Value {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let d = r.ok(json!({ "op": "diff", "terminal": terminal, "turn": true }));
        if d["files"].as_array().unwrap().len() == files {
            return d;
        }
        assert!(Instant::now() < until, "never {files} files: {d}");
        std::thread::sleep(Duration::from_millis(100));
    }
}
fn file<'a>(d: &'a Value, path: &str) -> &'a Value {
    (d["files"].as_array().unwrap().iter())
        .find(|f| f["path"] == path)
        .unwrap_or_else(|| panic!("no {path}: {d}"))
}

#[test]
fn a_turns_changes_outlive_a_commit_and_need_no_git() {
    let h = Host::start();
    let secret = "ghp_0123456789abcdefghijklmnopqrstuv";
    let repo = scratch(&h, "repo");
    git(&repo, &["init", "-q"]);
    fs::write(repo.join("a.rs"), "new\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "the Agent committed it"]);
    let plain = scratch(&h, "plain");
    fs::write(plain.join("a.rs"), "changed again\n").unwrap();
    for (terminal, dir) in [("committed", &repo), ("no-git", &plain)] {
        let mut rows = vec![user(dir, "u0", BEFORE, "first")];
        rows.extend(edit("t0", BEFORE, &dir.join("older.rs"), "x", "y"));
        rows.push(said("a0", BEFORE, "done"));
        rows.push(user(dir, "u1", THEN, "go"));
        rows.extend(edit("t1", THEN, &dir.join("a.rs"), "old", "new"));
        let env = [&dir.join(".env"), &dir.join("notes.rs")];
        rows.extend(edit("t2", THEN, env[0], "A=1", "A=hunter2"));
        rows.extend(edit("t3", THEN, env[1], "x", &format!("// {secret}")));
        rows.push(said("a1", THEN, "done"));
        h.claude(terminal, dir, &rows, "sleep 60");
    }
    let mut r = Remote::open(&h, Some("full"), &[]);
    assert!(r.ops().iter().any(|o| o == "turndiff"));

    for terminal in ["committed", "no-git"] {
        let d = turn_of(&mut r, terminal, 3);
        assert_eq!(d["turn_began"], THEN_AT, "{d}");
        assert!(d.get("summary").is_none(), "{d}");
        assert_eq!((&d["added"], &d["removed"]), (&json!(3), &json!(3)));
        let a = file(&d, "a.rs");
        assert_eq!(a["patch"], "@@ -1,1 +1,1 @@\n-old\n+new\n", "{d}");
        // What is in a file that keeps secrets stays here, and a secret elsewhere is hidden.
        let env = file(&d, ".env");
        assert_eq!(env["patch"], "", "{d}");
        assert!(env["note"].as_str().unwrap().contains("密钥"), "{d}");
        let text = d.to_string();
        assert!(!text.contains("hunter2") && !text.contains(secret), "{d}");
        // Another turn's file is not this one's.
        assert!(!text.contains("older.rs"), "{d}");
    }
    let same = turn_of(&mut r, "committed", 3);
    assert!(file(&same, "a.rs").get("note").is_none(), "{same}");
    let since = turn_of(&mut r, "no-git", 3);
    let note = file(&since, "a.rs")["note"].as_str().unwrap().to_owned();
    assert!(note.contains("后来又变了"), "{note}");

    // Asked as before, the work tree is what it always was: nothing left, or no repository.
    let tree = r.ok(json!({ "op": "diff", "terminal": "committed" }));
    assert_eq!(tree["files"], json!([]), "{tree}");
    assert!(tree.get("turn_began").is_none(), "{tree}");
    r.error(json!({ "op": "diff", "terminal": "no-git" }));
    // A folder names no conversation.
    r.error(json!({ "op": "diff", "cwd": repo, "turn": true }));

    // A lesser role hears what it always heard: names and counts, whatever it asks.
    for role in ["view", "answer"] {
        let mut lesser = Remote::open(&h, Some(role), &[]);
        assert!(!lesser.ops().iter().any(|o| o == "turndiff"), "{role}");
        let plain = lesser.ok(json!({ "op": "diff", "terminal": "committed" }));
        let asked = lesser.ok(json!({ "op": "diff", "terminal": "committed", "turn": true }));
        assert_eq!(asked, plain, "{role}");
        assert_eq!(asked["summary"], true, "{role}: {asked}");
        for f in asked["files"].as_array().unwrap() {
            assert_eq!(f["patch"], "", "{role}: {asked}");
        }
    }
}

#[test]
fn a_terminal_without_a_conversation_changed_nothing() {
    let h = Host::start();
    let work = scratch(&h, "work");
    h.launch("shell", &work, "sleep 60");
    let mut r = Remote::open(&h, Some("full"), &[]);
    let d = r.ok(json!({ "op": "diff", "terminal": "shell", "turn": true }));
    assert_eq!(
        (&d["files"], &d["turn_began"]),
        (&json!([]), &json!(0)),
        "{d}"
    );
    r.error(json!({ "op": "diff", "terminal": "nowhere", "turn": true }));
}

#[test]
fn a_full_phone_reads_source_and_pictures_and_no_other_does() {
    let h = Host::start();
    let work = scratch(&h, "work");
    fs::write(work.join("main.rs"), "fn main() {}\n").unwrap();
    fs::write(work.join("shot.png"), b"\x89PNG\r\n\x1a\nrest").unwrap();
    fs::write(work.join(".env"), "A=hunter2\n").unwrap();
    h.launch("t", &work, "sleep 60");
    let ask = |path: &str| json!({ "op": "file", "terminal": "t", "path": path });
    let mut r = Remote::open(&h, Some("full"), &[]);
    assert!(r.ops().iter().any(|o| o == "filemedia"));
    let source = r.ok(ask("main.rs"));
    assert_eq!(source["text"], "fn main() {}\n");
    assert!(source.get("image").is_none(), "{source}");
    let shot = r.ok(ask("shot.png"));
    assert_eq!(shot["mime"], "image/png");
    assert_eq!(shot["image"], "iVBORw0KGgpyZXN0");
    assert!(!r.ask(ask(".env")).to_string().contains("hunter2"));
    for role in ["view", "answer"] {
        let mut lesser = Remote::open(&h, Some(role), &[]);
        assert!(!lesser.ops().iter().any(|o| o == "filemedia"), "{role}");
        lesser.error(ask("main.rs"));
        lesser.error(ask("shot.png"));
    }
}
