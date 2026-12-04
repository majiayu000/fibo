use super::*;
use std::{collections::HashSet, time::Instant};

fn held(size: usize, dirty: impl Fn(usize) -> bool) -> Held {
    let at = Instant::now();
    let entries = (0..size)
        .map(|i| {
            (
                format!("/fixture/logs/{i:05}/session-{i:020x}.jsonl"),
                Entry {
                    runtime: Agent::Codex,
                    cursor: Cursor::default(),
                    parser: crate::content::Parser::default(),
                    dirty: dirty(i).then_some(at),
                    subagents: None,
                    used: at + Duration::from_micros(((i % 29) / 3) as u64),
                },
            )
        })
        .collect();
    Held {
        entries,
        ..Default::default()
    }
}

#[test]
fn held_trim_retains_dirty_and_the_same_most_recent_clean_entries() {
    for size in [0, 64, 65, 71, 72, 80, 128, 256] {
        for dirty_pattern in [0, 1, 2, 3] {
            let mut held = held(size, |i| match dirty_pattern {
                0 => false,
                1 => i % 3 == 0,
                2 => i % 5 != 0,
                _ => true,
            });
            let mut clean: Vec<_> = held
                .entries
                .iter()
                .filter(|(_, e)| e.dirty.is_none())
                .collect();
            // A stable sort is the expected sequence of the previous one-at-a-time
            // minimum scans, including entries which have the same timestamp.
            clean.sort_by_key(|(_, e)| e.used);
            let expired: HashSet<_> = clean
                .into_iter()
                .take(size.saturating_sub(HELD_CLEAN))
                .map(|(path, _)| path.as_str())
                .collect();
            let expected: HashSet<_> = held
                .entries
                .keys()
                .filter(|path| !expired.contains(path.as_str()))
                .cloned()
                .collect();
            held.trim();
            assert_eq!(
                held.entries.keys().cloned().collect::<HashSet<_>>(),
                expected,
                "size {size}, dirty pattern {dirty_pattern}"
            );
        }
    }
}
