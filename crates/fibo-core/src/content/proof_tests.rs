use super::*;
use crate::content::Source;

fn record(kind: &str, summary: &str, code: i32, at: u64) -> Evidence {
    Evidence {
        kind: kind.into(),
        summary: summary.into(),
        exit_code: Some(code),
        at,
        source: Source {
            path: "fixture.jsonl".into(),
            inode: 1,
            offset: at,
        },
    }
}
fn card(started: u64, evidence: Vec<Evidence>) -> Content {
    Content {
        turn_started: started,
        turn_start_source: Some(record("", "", 0, started).source),
        evidence,
        ..Default::default()
    }
}

#[test]
fn done_lists_only_this_turns_records() {
    let mut c = card(
        100,
        vec![
            record("test", "cargo test：12 passed", 0, 50),
            record("commit", "[main abcdef1] fix", 0, 60),
            record("file", "文件修改：a.rs", 0, 120),
        ],
    );
    assert_eq!(c.here().done, "文件修改：a.rs");
    // An older card, or a start only a hook saw, has just the time to go by.
    c.turn_start_source = None;
    assert_eq!(c.here().done, "文件修改：a.rs");
    // No start seen: nothing says these are from another turn.
    c.turn_started = 0;
    assert!(c.here().done.contains("12 passed"));
}

#[test]
fn a_test_run_before_the_last_edit_says_so() {
    let mut c = card(100, vec![record("test", "cargo test：12 passed", 0, 110)]);
    c.touch("a.rs", 105, 1, 0);
    assert_eq!(c.here().done, "cargo test：12 passed");
    c.touch("a.rs", 120, 1, 0);
    assert_eq!(c.here().done, "cargo test：12 passed，之后又改过");
    c.keep_evidence(record("test", "cargo test：13 passed", 0, 130));
    assert_eq!(c.here().done, "cargo test：13 passed");
    c.keep_evidence(record("test", "cargo test：1 failed", 1, 140));
    assert_eq!(c.here().done, crate::content::NO_DONE);
}

#[test]
fn commands_never_push_out_what_this_turn_proved_or_failed() {
    let mut c = card(100, vec![]);
    c.keep_evidence(record("test", "bun test：9 passed", 0, 50));
    c.keep_evidence(record("test", "cargo test：1 failed", 101, 110));
    c.keep_evidence(record("commit", "[main abcdef1] fix", 0, 111));
    for at in 120..160 {
        c.keep_evidence(record("command", "ls", 0, at));
    }
    assert_eq!(c.evidence.len(), RECORDS);
    assert_eq!(c.failed_tests().count(), 1);
    assert!(c.here().done.contains("abcdef1"));
    assert_eq!(c.evidence.last().unwrap().at, 159);
    // Edits stay bounded too: an earlier turn's test goes before this turn's.
    for at in 160..200 {
        c.keep_evidence(record("file", "文件修改：a.rs", 0, at));
    }
    assert_eq!(c.evidence.len(), RECORDS);
    assert_eq!(c.failed_tests().count(), 1);
    assert!(!c.evidence.iter().any(|e| e.at == 50));
    // All proof, no room: the command being told still shows, and the next one replaces it.
    c.keep_evidence(record("command", "ls", 0, 200));
    c.keep_evidence(record("command", "make", 0, 201));
    assert_eq!(c.evidence.last().unwrap().summary, "make");
    assert_eq!(c.evidence.iter().filter(|e| e.kind == "command").count(), 1);
}

/// A card saved by an older build may hold any mix; the next record brings it to size.
#[test]
fn a_card_saved_before_still_reads_and_shrinks() {
    let old: Vec<_> = (0..20)
        .map(|n| record("command", "ls", 0, 110 + n))
        .collect();
    let mut c = card(100, old);
    c.keep_evidence(record("test", "cargo test：1 failed", 1, 200));
    assert_eq!(c.evidence.len(), RECORDS);
    assert_eq!(c.failed_tests().count(), 1);
}
