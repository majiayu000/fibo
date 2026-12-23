//! 设置 › 通用 › 等你时保持唤醒: when the host keeps its computer from sleeping by itself
//! (docs/decisions/2026-12-23-keep-awake.md). The rule and its words; `fibo-host`
//! `host/awake.rs` holds the computer to it, `fibo_platform::awake` asks the system.
use crate::model::Workspace;
use crate::status::{first_ask_needs_you, needs_you};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

/// How long one wait for the user counts: a meal or a meeting, not a night.
pub const WAIT_FOR: u64 = 2 * 3600;
/// How long before its moment something ticked counts: a whole five-hour usage window.
pub const SOON: u64 = 6 * 3600;
/// How long after it, for the host's next tries: an unread limit is asked again 5 minutes on.
pub const LATE: u64 = 30 * 60;

/// What the host says of it in `RecognitionStatus`; absent where it cannot be done.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AwakeStatus {
    /// The computer is being kept awake now, and for what.
    #[serde(default)]
    pub held: Option<Kept>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// How many wait for the user.
    pub waiting: usize,
    /// How many ticked sends and starts are soon due.
    pub scheduled: usize,
    /// It ends by then, whatever happens.
    pub until: u64,
}

impl Kept {
    pub fn why(&self) -> String {
        let mut why = Vec::new();
        if self.waiting > 0 {
            why.push(t!("{n} 个会话在等你", n = self.waiting));
        }
        if self.scheduled > 0 {
            why.push(t!("{n} 个勾选的安排快到点", n = self.scheduled));
        }
        why.join(t!("，"))
    }
}

/// When each wait still going on was first seen, by whose it is and in which turn.
pub type Seen = HashMap<(String, String), u64>;

/// What to stay awake for at `now`. `asks` are the terminals asking something before any
/// conversation (`RecognitionStatus::first_asks`). A wait counts from the earlier of its own
/// time and when it was first `seen`: a restarted host does not start it over, and a log
/// still being written to does not push it on.
pub fn wanted(w: &Workspace, asks: &BTreeSet<&str>, seen: &mut Seen, now: u64) -> Option<Kept> {
    let mut waits = HashMap::new();
    for s in w.agent_sessions.iter().filter(|s| needs_you(w, s, now)) {
        let turn = w.current_turn(&s.id).unwrap_or_default().to_owned();
        let since = w.session_updated(s).max(w.review_since(&s.id));
        waits.insert((s.id.clone(), turn), since);
    }
    for terminal in asks.iter().filter(|t| first_ask_needs_you(w, t, now)) {
        waits.insert(((*terminal).to_owned(), String::new()), now);
    }
    seen.retain(|wait, _| waits.contains_key(wait));
    let mut ends = Vec::new();
    for (wait, since) in waits {
        let first = seen.entry(wait).or_insert(now);
        *first = since.min(*first);
        ends.push(*first + WAIT_FOR);
    }
    ends.retain(|end| *end > now);
    let waiting = ends.len();
    for entry in w.scheduled.iter().flat_map(|all| all.values()) {
        let near = entry.due.saturating_sub(SOON) <= now && now < entry.due + LATE;
        // Missed: only the user's yes starts it now.
        if near && entry.waiting() && !entry.missed() && w.scheduled_refusal(entry).is_none() {
            ends.push(entry.due + LATE);
        }
    }
    Some(Kept {
        waiting,
        scheduled: ends.len() - waiting,
        until: ends.into_iter().max()?,
    })
}

#[cfg(test)]
#[path = "awake_tests.rs"]
mod tests;
