use super::*;

#[test]
fn a_command_cut_off_at_the_top_says_so() {
    let screen =
        " the rest of it\n git push origin main\n╌╌╌╌╌╌\n Do you want to proceed?\n ❯ 1. Yes\n";
    let a = approval_ask(screen).unwrap();
    assert!(a.truncated);
    assert!(a.subject.contains("git push origin main"));
}

#[test]
fn no_known_layout_leaves_the_subject_empty() {
    let a = approval_ask("Do you want to proceed?\n❯ 1. Yes\n  2. No\n").unwrap();
    assert_eq!(a.subject, "");
    assert!(approval_ask("$ ls\n").is_none());
}

#[test]
fn approval_details_uses_the_given_agents_screen_rules() {
    // A custom rule that matches an approval shape Claude's default rules reject.
    let custom = crate::screen_rules::Rules::parse(
        r#"{
            "id": "custom",
            "version": "1",
            "bottom_lines": 16,
            "rules": [{
                "id": "approval",
                "name": "审批",
                "state": "waiting",
                "anchor": { "starts_with": ["Approve tool call?"] },
                "menu": { "side": "below", "first_within": 3, "first_starts_with": "Allow", "last_within": 4 },
                "ask": "anchor"
            }]
        }"#,
        crate::screen_rules::Source::Bundled,
    )
    .unwrap();
    let tail = "Approve tool call?\n❯ 1. Allow once\n  2. Deny\n";
    // Claude's default rules do not match this custom CLI prompt.
    assert!(approval_details_for(Some(Agent::Claude), tail).is_err());
    // Using the CLI's own rules reads the approval cleanly.
    let seen = crate::screen_rules::explain(std::sync::Arc::new(custom), tail);
    let ask = described_approval(&seen, tail).unwrap();
    assert_eq!(ask.question, "Approve tool call?");
}
