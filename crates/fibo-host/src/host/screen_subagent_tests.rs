//! A Codex subagent's rollout opens with a copy of its parent's prompt, logged when the
//! subagent started, so it looks newer than the parent's own. 12-02 a pane running the
//! parent was tied to one (`01a23607`, a you-are-here subagent) by its screen, and its row
//! lost its name once the logs were read again.
use super::*;
use std::{fs, io::Write};

const PARENT: &str = "01a23542-f288-7792-9b66-33962cd1c74c";

fn write(path: &std::path::Path, lines: &[serde_json::Value]) {
    let mut f = fs::File::create(path).unwrap();
    for l in lines {
        writeln!(f, "{l}").unwrap();
    }
}

#[test]
fn a_subagents_copy_of_its_parents_prompt_does_not_match_a_screen() {
    let root = std::env::temp_dir().join(format!("kl-sub-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(root.join("logs")).unwrap();
    let root = root.canonicalize().unwrap();
    let said = "做完所有的 /goal 测试";
    let prompt = |at: &str| serde_json::json!({"timestamp":at,"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":said}]}});
    let parent = root.join("logs/rollout-parent.jsonl");
    write(
        &parent,
        &[
            serde_json::json!({"timestamp":"2026-12-02T06:00:00Z","type":"session_meta","payload":{"id":PARENT,"cwd":"/w","originator":"codex-tui","source":"cli"}}),
            prompt("2026-12-02T06:00:01Z"),
        ],
    );
    let child = root.join("logs/rollout-child.jsonl");
    write(
        &child,
        &[
            serde_json::json!({"timestamp":"2026-12-02T09:13:41Z","type":"session_meta","payload":{"id":"01a23607-f84e-7c82-ac29-791698e1c52a","cwd":"/w","originator":"codex-tui","forked_from_id":PARENT,"source":{"subagent":{"thread_spawn":{"parent_thread_id":PARENT,"depth":1,"agent_nickname":"Linnaeus"}}}}}),
            prompt("2026-12-02T09:13:41Z"),
        ],
    );
    let mut index =
        crate::log_index::Index::open(&root, vec![(Agent::Codex, root.join("logs"))]).unwrap();
    index.initialize().unwrap();
    index
        .update_many([parent.clone(), child.clone()], 1)
        .unwrap();
    index.flush().unwrap();
    let cached = index.cached().unwrap();
    let find = |p: &std::path::Path| {
        cached
            .iter()
            .find(|t| t.path == p.to_str().unwrap())
            .unwrap()
    };
    let workspace = Workspace::default();
    assert!(index.is_subagent(child.to_str().unwrap()).unwrap());
    assert!(!index.is_subagent(parent.to_str().unwrap()).unwrap());
    assert!(thread(&index, &workspace, find(&child), false)
        .unwrap()
        .is_none());
    assert!(thread(&index, &workspace, find(&parent), false)
        .unwrap()
        .is_some());
    // Windows refuses to remove the index's database while it is open.
    drop(index);
    let _ = fs::remove_dir_all(root);
}
