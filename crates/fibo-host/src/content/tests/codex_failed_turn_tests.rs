//! A Codex turn that ends in `task_complete` carrying an error failed, it did not finish.
use super::*;
#[test]
fn a_task_complete_with_an_error_is_a_failed_turn_with_its_words() {
    let limit = "You’ve hit your usage limit. Visit https://chatgpt.com/settings/usage to purchase more credits or try again at Dec 22nd, 2026 7:04 AM.";
    let mut p = Parser::default();
    add(
        &mut p,
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
    );
    add(
        &mut p,
        json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"t1","last_agent_message":null,"error":{"message":limit,"codex_error_info":"usage_limit_exceeded"}}}),
    );
    assert_eq!(p.card.turn, Turn::Error);
    assert_eq!(p.card.error, limit);
    // A completion with no error, or a null one (older Codex), still completes.
    for done in [
        json!({"type":"task_complete","last_agent_message":"好了"}),
        json!({"type":"task_complete","last_agent_message":"好了","error":null}),
    ] {
        add(
            &mut p,
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t2"}}),
        );
        add(&mut p, json!({"type":"event_msg","payload":done}));
        assert_eq!(p.card.turn, Turn::Completed, "{done}");
        assert!(p.card.error.is_empty(), "{done}: {}", p.card.error);
    }
}
