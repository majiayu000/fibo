//! The first prompt of a shared-daemon Codex conversation, bound to its pane by the Enter that
//! started its turn. The records are a real Codex 0.172 rollout (`fibo run codex` in the
//! v0.1.4 RC1 walk, 2026-11-24, `tests/fixtures/codex-0172-first-turn.jsonl`), its long
//! strings cut: the turn starts at Enter (15:19:45), then tools, instructions and AGENTS.md
//! are written, and the task only at 15:19:51, past the 3 s an Enter press may be from it.
use super::*;
use crate::recognition::{screen_bindings, screen_key, ScreenTerminal, ScreenThread};

const ROLLOUT: &str = include_str!("../../tests/fixtures/codex-0172-first-turn.jsonl");
const TASK: &str = "echo walk-r14x-sixth-no-update";
/// 2026-11-24T15:19:45Z, when the turn started and `fibo run` pressed Enter.
const ENTER: u64 = 1_795_533_585;

/// The fixture's lines, with its tools record padded to `tools` bytes of description: the
/// real one makes 212 KiB before the task (0.169: about 90 KiB, under the 128 KiB a first
/// read of a recent log takes from its end).
fn rollout(tools: usize) -> Vec<String> {
    (ROLLOUT.lines())
        .map(|line| {
            let mut v: serde_json::Value = serde_json::from_str(line).unwrap();
            if v["payload"]["type"] == "additional_tools" {
                v["payload"]["tools"][0]["description"] = "x".repeat(tools).into();
            }
            v.to_string()
        })
        .collect()
}

#[test]
fn a_codex_0172_first_prompt_binds_by_the_enter_that_started_its_turn() {
    for tools in [0, 200 * 1024] {
        let root = std::env::temp_dir().join(format!("kl-172-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("logs")).unwrap();
        let root = root.canonicalize().unwrap();
        let log = root.join("logs/rollout.jsonl");
        let lines = rollout(tools);
        let task = lines.iter().position(|l| l.contains(TASK)).unwrap();
        let mut index = Index::open(&root, vec![(Agent::Codex, root.join("logs"))]).unwrap();
        index.initialize().unwrap();
        // First seen as the host saw it: everything up to the task, then the task.
        let mut file = fs::File::create(&log).unwrap();
        for (i, range) in [(0, task), (task, lines.len())].into_iter().enumerate() {
            for line in &lines[range.0..range.1] {
                writeln!(file, "{line}").unwrap();
            }
            index.update_many([log.clone()], i as u64 + 1).unwrap();
            index.flush().unwrap();
        }
        let path = log.to_str().unwrap();
        let (latest, at) = index.latest_user(path).unwrap().unwrap();
        assert_eq!((latest.as_str(), at), (TASK, ENTER + 6), "tools {tools}");
        let began = index.turn_began(path, at).unwrap();
        assert_eq!(
            began,
            Some(ENTER),
            "tools {tools}: the turn's start was dropped"
        );
        let transcript = index.cached().unwrap().remove(0);
        let thread = ScreenThread {
            transcript: &transcript,
            key: screen_key(&latest),
            at: Some(at),
            began,
            cwd: transcript.cwd.clone(),
            first: None,
            forked_from: None,
        };
        let pane = ScreenTerminal {
            terminal: "pty".into(),
            runtime: Agent::Codex,
            cwd: Some(transcript.cwd.clone()),
            screen: String::new(),
            current: None,
            submits: vec![ENTER],
            launched: None,
        };
        let bound = screen_bindings(&[thread], &[pane]);
        assert_eq!(bound.len(), 1, "tools {tools}");
        let _ = fs::remove_dir_all(&root);
    }
}

/// A shared writer may deliver the first message and its image in one file event.
/// The prompt then fits neither the prefix nor the last 128 KiB. A card alone
/// cannot bind the terminal: the matcher reads the indexed user records.
#[test]
fn a_large_codex_image_prompt_is_available_to_screen_matching_on_first_read() {
    for with_reply in [true, false] {
        let f = Fixture::new();
        let log = f.0.join("logs/image-prompt.jsonl");
        let path = log.to_str().unwrap();
        let now = fibo_core::content::now();
        let prompt = "检查预览 [Image #1] 这次为什么没有显示完成按钮呢？";
        let rows = [
            serde_json::json!({"type":"session_meta","payload":{"id":"test-image","cwd":"/tmp","source":"vscode","originator":"codex-tui","thread_source":"user"}}),
            serde_json::json!({"timestamp":now-6,"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
            serde_json::json!({"type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"x".repeat(133*1024)}]}}),
            serde_json::json!({"timestamp":now,"type":"response_item","payload":{"type":"message","role":"user","content":[
                {"type":"input_text","text":"<image name=[Image #1] path=\"/tmp/test.png\">"},
                {"type":"input_image","image_url":format!("data:image/png;base64,{}", "A".repeat(1072000))},
                {"type":"input_text","text":"</image>"},{"type":"input_text","text":prompt}
            ]}}),
            serde_json::json!({"timestamp":now,"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Checking"}]}}),
        ];
        let mut file = fs::File::create(&log).unwrap();
        for row in &rows[..if with_reply { 5 } else { 4 }] {
            writeln!(file, "{row}").unwrap();
        }
        drop(file);
        let mut index = f.index();
        index.update(Agent::Codex, &log, true).unwrap();
        index.flush().unwrap();
        let card = index.card(path).unwrap().unwrap();
        assert_eq!(
            card.asks.last().map(|q| q.text.as_str()),
            Some(prompt),
            "card, reply={with_reply}"
        );
        assert_eq!(
            index.latest_user(path).unwrap(),
            Some((prompt.into(), now)),
            "binding, reply={with_reply}"
        );
        assert_eq!(index.turn_began(path, now).unwrap(), Some(now - 6));
        drop(index);
        let index = f.index();
        assert_eq!(
            index.latest_user_text(path).unwrap().as_deref(),
            Some(prompt)
        );
        // Also exercise a prior host's partial index: it kept the card but
        // omitted the record. Takeover uses the same backfill as chat history.
        if !with_reply {
            index
                .db
                .execute(
                    "DELETE FROM session_records WHERE path=?1 AND kind='user'",
                    [path],
                )
                .unwrap();
            assert!(index.latest_user(path).unwrap().is_none());
        }
        let transcript = index.cached().unwrap().remove(0);
        index.backfill_for_association(&transcript).unwrap();
        let (history, _) = index.chat(path, 0, None, None, 10, false).unwrap();
        let prompts = history
            .iter()
            .filter(|m| m.user)
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(prompts, [prompt]);
        assert_eq!(index.latest_user(path).unwrap(), Some((prompt.into(), now)));
    }
}
