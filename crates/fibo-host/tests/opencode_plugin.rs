//! The OpenCode declaration against what a real OpenCode 1.19.5 draws and stores.
use fibo_host::screen_rules::{explain, Rules, Source};
use rusqlite::Connection;
use serde_json::Value;
use std::sync::Arc;

fn agent() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../plugins/opencode/agent.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}
fn rules() -> Arc<Rules> {
    let text = agent()["screen_rules"].to_string();
    Arc::new(Rules::parse(&text, Source::Bundled).unwrap())
}

/// Undoing `Side::None` or this rule leaves a session 在跑 while it waits for an answer.
#[test]
fn a_permission_prompt_is_a_wait_and_says_what_it_asks() {
    let asking = "  ┃  △ Permission required\n  ┃    # Shell command\n  ┃\n  ┃  $ sleep 15; echo x\n  ┃\n  ┃\n\
                  ┃   Allow once   Allow always   Reject          ctrl+f fullscreen  ⇆ select  enter confirm\n  ┃\n";
    let seen = explain(rules(), asking);
    assert_eq!(seen.question(), Some("$ sleep 15; echo x"));
    // Not an approval: buttons that answer it press numbers this prompt does not have.
    assert_eq!(seen.approval(), None);
    assert!(
        seen.blocks_chat_input(),
        "waiting input cannot become an approval"
    );
    // An edit shows its diff above the buttons; the question is the file, not a diff line.
    let edit = "  ┃  △ Permission required\n  ┃    → Edit /tmp/a.txt\n  ┃\n  ┃  1 + hi\n  ┃\n\
                ┃   Allow once   Allow always   Reject   ctrl+f fullscreen\n";
    assert_eq!(explain(rules(), edit).question(), Some("→ Edit /tmp/a.txt"));
    // OpenCode 2.x renamed "Allow always" to "Always allow".
    let asking_v2 = "  ┃  △ Permission required\n  ┃  $ cargo test\n  ┃\n\
                     ┃   Allow once   Always allow   Reject          enter confirm\n";
    assert_eq!(explain(rules(), asking_v2).question(), Some("$ cargo test"));
    assert!(explain(rules(), asking_v2).blocks_chat_input());
    let other_v2 = "  ┃  △ Permission required\n  ┃  Read outside workspace\n  ┃\n\
                    ┃   Allow once   Always allow   Reject          enter confirm\n";
    assert_eq!(
        explain(rules(), other_v2).question(),
        Some("△ Permission required")
    );
    assert!(explain(rules(), other_v2).blocks_chat_input());
    let working = "  ┃  Build · DeepSeek V4.1 Flash OpenCode Go · max\n   ⬝⬝⬝⬝⬝⬝⬝⬝  esc interrupt   tab agents  ctrl+p commands\n";
    assert_eq!(explain(rules(), working).question(), None);
    assert!(!explain(rules(), working).blocks_chat_input());
    let scrolled = format!("{asking}{}", "output line\n".repeat(6));
    assert_eq!(
        explain(rules(), &scrolled).question(),
        None,
        "answered long ago"
    );
}

/// A turn stopped with Esc or by an API error has no `step-finish`: it only shows in the
/// message. Undoing the UNION leaves the session 在跑 for ever.
#[test]
fn a_turn_that_ended_without_finishing_shows_in_the_records() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE message(id TEXT, session_id TEXT, time_updated INT, data TEXT);
         CREATE TABLE part(id TEXT, message_id TEXT, session_id TEXT, time_updated INT, data TEXT);
         INSERT INTO message VALUES
           ('msg_1','s',1,'{\"role\":\"user\"}'),
           ('msg_2','s',5,'{\"role\":\"assistant\",\"error\":{\"name\":\"MessageAbortedError\"}}'),
           ('msg_3','s',9,'{\"role\":\"assistant\",\"error\":{\"name\":\"APIError\"}}'),
           ('msg_4','s',9,'{\"role\":\"assistant\",\"finish\":\"stop\"}');
         INSERT INTO part VALUES ('prt_1','msg_1','s',2,'{\"type\":\"text\",\"text\":\"hi\"}');",
    )
    .unwrap();
    let plugin = agent();
    let query = plugin["source"]["records"].as_str().unwrap();
    let mut q = db.prepare(query).unwrap();
    let col = q.column_index("type").unwrap();
    let kinds: Vec<String> = q
        .query_map(rusqlite::params!["s", 0, ""], |r| r.get(col))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(kinds, ["text", "message-aborted", "message-error"]);
    let events = plugin["transcripts"]["events"].as_array().unwrap();
    let turn = |kind: &str| {
        events
            .iter()
            .find(|e| e["when"]["/type"] == kind)
            .map(|e| e["turn"].clone())
    };
    assert_eq!(turn("message-aborted"), Some("interrupted".into()));
    assert_eq!(turn("message-error"), Some("error".into()));
}

#[test]
fn only_explicit_dismissals_interrupt_a_tool_wait() {
    use fibo_core::agent::{EventRule, TurnEvent};
    let rules: Vec<EventRule> =
        serde_json::from_value(agent()["transcripts"]["events"].take()).unwrap();
    let turn = |tool: &str, error: &str| {
        let record = serde_json::json!({
            "type": "tool", "tool": tool, "status": "error", "tool_error": error
        });
        rules
            .iter()
            .filter(|e| e.matches(&record))
            .find_map(|e| e.turn)
    };
    let dismissal = "The user dismissed this question";
    let denied = "The user rejected permission to use this specific tool call.";
    assert_eq!(turn("question", dismissal), Some(TurnEvent::Interrupted));
    assert_eq!(turn("read", denied), Some(TurnEvent::Interrupted));
    assert_eq!(turn("read", dismissal), None);
    assert_eq!(turn("question", "request timed out"), None);
}

/// Undoing `input_hint` leaves `fibo run opencode` and a todo's 开始 waiting for an arrow
/// its box never shows, so the task is never handed over.
#[test]
fn its_empty_input_box_counts_as_ready_and_its_output_does_not() {
    let hints: Vec<String> = serde_json::from_value(agent()["input_hint"].clone()).unwrap();
    let ready = |screen: &str| {
        let screen = screen.to_lowercase();
        hints.iter().any(|h| screen.contains(&h.to_lowercase()))
    };
    // What OpenCode 1.19.5 draws on start.
    let empty = "  ┃  Ask anything… \"Fix broken tests\"\n  ┃\n  ┃  Build·DeepSeek V4.1 Flash OpenCode · max\n";
    assert!(ready(empty));
    // While it asks, typed text would land in the prompt: not ready.
    let asking =
        "  ┃  △ Permission required\n  ┃  $ touch p\n  ┃   Allow once   Allow always   Reject\n";
    assert!(!ready(asking));
    assert!(
        !fibo_core::terminal::agent_input_ready(empty),
        "the arrow check alone misses it"
    );
}

#[test]
fn v2_only_single_select_forms_are_numbered_questions() {
    let ask = "┃ Which format?\n┃  1. JSON\n┃  2. CSV\n┃  3. Type your own answer\n";
    let footer = "┃ ↑↓ select  enter submit  esc dismiss";
    let form = format!("{ask}{footer}");
    let seen = explain(rules(), &form);
    assert_eq!(seen.question(), Some("Which format?"));
    assert_eq!(seen.rule().unwrap().id, "choice");
    assert!(!seen.blocks_chat_input());
    for other in [
        "⇆ tab  ↑↓ select  enter toggle  esc dismiss",
        "⇆ tab  ↑↓ select  enter confirm  esc dismiss",
        "⇆ tab  enter submit  esc dismiss",
        "enter submit  esc dismiss",
    ] {
        let seen = explain(rules(), &format!("{ask}{other}"));
        assert_eq!(seen.rule().unwrap().id, "form", "{other}");
        assert!(seen.approval().is_none());
    }
    assert!(!explain(rules(), &format!("{form}\nAnswer received")).waiting());
}

// OpenCode 1.19.5 at 128 columns. Its project path and version sit beside the
// last few rows of the live dialog, even when the left column is empty.
#[test]
fn a_wide_question_keeps_only_the_live_menu_in_the_left_column() {
    let rules = rules();
    let ask = "  ┃  选一个？\n  ┃  1. Alpha\n  ┃     test option 1\n";
    let footer = "  ┃  ↑↓ select  enter submit  esc dismiss";
    let form = format!(
        "{ask}{:<86}/tmp/work\n{:<88}project:main\n  ┃\n{footer}\n{:<88}• OpenCode 1.19.5\n",
        "  ┃  2. 蓝色", "  ┃  3. Type your own answer", "  ┃"
    );
    let seen = explain(rules.clone(), &form);
    let single = format!("{ask}  ┃  2. 蓝色\n  ┃  3. Type your own answer\n{footer}\n  ┃\n");
    assert_eq!(seen.question(), Some("选一个？"));
    assert_eq!(seen, explain(rules.clone(), &single));
    for stale in [
        format!("{form}Answer received"),
        form.replace("• OpenCode 1.19.5", "Answer received"),
        form.replace("• OpenCode 1.19.5", "• OpenCode 1.19.5 finished"),
        form.replace(footer, &format!("{footer}\n  ┃  Answer received")),
    ] {
        assert!(!explain(rules.clone(), &stale).waiting());
    }
    let paged = form.replace("↑↓ select", "⇆ tab  ↑↓ select");
    assert_eq!(explain(rules, &paged).rule().unwrap().id, "form");
}

#[test]
fn a_clipped_permission_blocks_input_without_making_an_answerable_question() {
    use fibo_host::screen_lines::{open_menu_at_bottom, OpenMenu};
    // At 23 columns Allow once fits, but the shortcut and the next button wrap.
    let panel = "  ┃
  ┃  △ Permission
  ┃    required
  ┃    → Read
  ┃      notes.txt
  ┃
  ┃  Path: notes.
  ┃
  ┃
  ┃   Allow once   Allo
  ┃                alwa
  ┃
  ┃  ctrl+f      ⇆ sele
  ┃  fullscreen
  ┃";
    assert!(!explain(rules(), panel).waiting());
    assert_eq!(open_menu_at_bottom(panel), Some(OpenMenu::Approval));
    for other in [
        format!("{panel}\n  ┃  Ask anything…"),
        format!("{panel}\nDone"),
        panel.replace("△", "✓"),
        panel.replace("Allow once", "Allow only"),
        panel.replace("fullscreen", "files"),
        panel.replace("  ┃\n  ┃  ctrl+f", "\n  ┃  ctrl+f"),
    ] {
        assert_eq!(open_menu_at_bottom(&other), None, "{other}");
    }
}

#[test]
fn resizing_an_opencode_read_keeps_the_same_prompt_but_not_a_different_file() {
    let rules = rules();
    let read = "  ┃  △ Permission required\n  ┃    → Read notes.txt\n  ┃\n  ┃  Path: notes.txt";
    let buttons = "  ┃   Allow once   Allow always   Reject";
    let hints = "ctrl+f fullscreen  ⇆ select  enter confirm";
    let narrow = format!("{read}\n  ┃\n  ┃\n{buttons}        {hints}\n  ┃");
    let wide = format!(
        "{read}\n{:<88}/tmp/work\n{:<88}project:main\n{buttons}  {hints}\n{:<88}• OpenCode 1.19.5",
        "  ┃", "  ┃", "  ┃"
    );
    let seen = explain(rules.clone(), &narrow);
    assert!(seen.blocks_chat_input());
    assert_eq!(seen, explain(rules.clone(), &wide));
    // OpenCode 1.19.5 clips the last shortcut at 80–83 columns and again
    // when the sidebar appears at 121–125. At 79 it has its own row.
    for end in ["co", "con", "conf", "confi", "confir"] {
        for pane in [&narrow, &wide] {
            assert_eq!(seen, explain(rules.clone(), &pane.replace("confirm", end)));
        }
    }
    // Resizing from 165 to 82 or 95 columns briefly clips the old row
    // after "ctrl+f" or "ctrl+f fullscreen", before OpenCode repaints it.
    for (cut, _) in hints.char_indices() {
        let clipped = format!("{read}\n{buttons}        {}\n  ┃", &hints[..cut]);
        assert_eq!(seen, explain(rules.clone(), &clipped), "cut at {cut}");
    }
    for changed in ["ctrl+f files", "ctrl+f fullscreen  ⇆ submit", "finished"] {
        let different = narrow.replace(hints, changed);
        assert_ne!(seen, explain(rules.clone(), &different));
    }
    assert_ne!(
        seen,
        explain(
            rules.clone(),
            &narrow.replace("Allow always", "Always allow")
        )
    );
    let stacked = format!("{read}\n{buttons}\n  ┃\n  ┃  {hints}\n  ┃");
    assert_eq!(seen, explain(rules.clone(), &stacked));
    // At 39 columns even the final button is clipped. Both rows reach
    // the same edge, but the shortcut row starts a column earlier.
    for cols in 35..40 {
        let keys = format!("  ┃  {hints}")
            .chars()
            .take(cols)
            .collect::<String>();
        let row = buttons.chars().take(cols).collect::<String>();
        let clipped = format!("{read}\n{row}\n  ┃\n{keys}\n  ┃");
        assert_eq!(seen, explain(rules.clone(), &clipped), "{cols} columns");
    }
    let short = stacked.replace("Reject", "Rejec").replace(" confirm", "");
    for stale in [
        short.replace("Rejec", "Reset"),
        short.replace(" enter", " abort"),
        short.replace("△ Permission required", "Done"),
        short.replace("Rejec", "Reje"),
        format!("{short}\nfinished"),
    ] {
        assert!(!explain(rules.clone(), &stale).waiting());
    }
    assert_ne!(
        seen,
        explain(rules.clone(), &narrow.replace("confirm", "continue"))
    );
    assert_ne!(
        seen,
        explain(rules, &wide.replace("Path: notes.txt", "Path: other.txt"))
    );
}
