use super::*;

#[test]
fn every_line_of_a_long_command_is_kept() {
    let screen = "\
 Bash command
 Push it
╌╌╌╌╌╌
 git add -A
 git commit -m x
   && git push origin main
╌╌╌╌╌╌
 Do you want to proceed?
 ❯ 1. Yes
   2. No
";
    let a = approval_ask(screen).unwrap();
    assert_eq!(
        a.subject,
        "git add -A\ngit commit -m x\n  && git push origin main"
    );
}

#[test]
fn the_old_layout_still_reads_with_and_without_a_box() {
    let boxed = "╭──────╮\n│ Bash command │\n│              │\n│   git push origin main │\n│              │\n│ Do you want to proceed? │\n│ ❯ 1. Yes │\n│   2. No │\n╰──────╯\n";
    let a = approval_ask(boxed).unwrap();
    assert_eq!(
        (a.kind.as_str(), a.subject.as_str()),
        ("Bash command", "git push origin main")
    );
    let plain = "Bash command\n  git push origin main\n  Push the branch\n\nDo you want to proceed?\n> 1. Yes\n  2. No\n";
    let a = approval_ask(plain).unwrap();
    assert_eq!(a.subject, "git push origin main\nPush the branch");
}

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

/// 2026-11-26 phone-walk-2 (L80): in a 65-column split pane, Claude's Ink box leaves a
/// right margin so the 62-char Tip wraps before "to" (62 + 1 + 2 = 65); even at wider
/// rules or without dashed rules, an unclosed quote on the Tip line keeps "to auto mode\"
/// below" out of the note without eating a real description.
#[test]
fn wrapped_auto_mode_tip_stays_out_of_note_at_65_cols_and_wider() {
    let fixture = format!(
        "{}/tests/fixtures/screens/claude/approval-wrapped-65col.txt",
        env!("CARGO_MANIFEST_DIR")
    );
    let screen65 = std::fs::read_to_string(fixture).unwrap();
    let a = approval_ask(&screen65).unwrap();
    assert_eq!(a.kind, "Bash command");
    assert_eq!(a.subject, "touch phone-walk-approved.txt");
    assert_eq!(a.note, "Create empty approval marker file");

    // Even if the dashed rule is wider (e.g. 68 cols, 2-space padding, or wide em-dash),
    // the unclosed quote on `choose "switch` still catches `to auto mode" below`.
    let wider = screen65.replace(
        "╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌",
        &"╌".repeat(70),
    );
    assert_eq!(
        approval_ask(&wider).unwrap().note,
        "Create empty approval marker file"
    );

    // Lowercase description right after a closed Tip continuation stays intact.
    let lowercase_note = screen65.replace(
        "Create empty approval marker file",
        "create empty approval marker file",
    );
    assert_eq!(
        approval_ask(&lowercase_note).unwrap().note,
        "create empty approval marker file"
    );

    // Layout without dashed rules (`under_title`) also drops a wrapped quoted Tip.
    let no_rules = "\
 Bash command
 Tip: auto mode handles these prompts for you — choose \"switch
 to auto mode\" below

 touch phone-walk-approved.txt

 Make empty approval marker file

 Do you want to proceed?
 ❯ 1. Yes
   2. No
";
    let b = approval_ask(no_rules).unwrap();
    assert_eq!(b.subject, "touch phone-walk-approved.txt");
    assert_eq!(b.note, "Make empty approval marker file");
}
