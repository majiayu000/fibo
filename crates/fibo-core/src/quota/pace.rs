//! Codex reports account percentages, not a charge per conversation. Compare weekly
//! readings from one account; rank this computer's threads separately by uncached use.
use super::{Quota, Window};
use crate::model::{Agent, AgentSession, SharedRow, Workspace};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};

const MINUTES: u64 = 30;
const WEEK: u32 = 10_080;
// Different replies for the same window can disagree by a couple of seconds.
const RESET_SKEW: u64 = 5;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadUsage {
    account: Option<u64>,
    /// High-water mark of the CLI's cumulative token counter, including cache hits.
    pub total: u64,
    reset: u64,
    minutes: VecDeque<Minute>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Minute {
    minute: u64,
    tokens: u64,
    // A small histogram. Repeated readings of the same percentage take one slot.
    readings: Vec<(u16, u32)>,
}

impl ThreadUsage {
    /// Only equality matters. Do not put the CLI's account identifier on a session card.
    pub fn new(account: Option<&str>) -> Self {
        let account = account.filter(|id| !id.is_empty()).map(|id| {
            let mut key = DefaultHasher::new();
            id.hash(&mut key);
            key.finish()
        });
        Self {
            account,
            ..Self::default()
        }
    }

    /// One fresh request, already deduplicated by the adapter. Keep the current minute
    /// as well as the previous 30 so a partial minute never triggers the indicator.
    pub fn record(&mut self, reading: &Quota, tokens: u64) {
        let Some(week) = week(reading, reading.at) else {
            return;
        };
        if self.account.is_none() || reading.at == 0 {
            return;
        }
        let minute = reading.at / 60;
        if self.minutes.back().is_some_and(|m| m.minute > minute) {
            return;
        }
        if self.reset.abs_diff(week.resets_at) > RESET_SKEW {
            self.minutes.clear();
        }
        self.reset = week.resets_at;
        while self
            .minutes
            .front()
            .is_some_and(|m| minute - m.minute > MINUTES)
        {
            self.minutes.pop_front();
        }
        if self.minutes.back().is_none_or(|m| m.minute != minute) {
            self.minutes.push_back(Minute {
                minute,
                ..Minute::default()
            });
        }
        let entry = self.minutes.back_mut().expect("minute just inserted");
        entry.tokens = entry.tokens.saturating_add(tokens);
        if let Some((_, n)) = entry
            .readings
            .iter_mut()
            .find(|(used, _)| *used == week.used)
        {
            *n = n.saturating_add(1);
        } else {
            entry.readings.push((week.used, 1));
        }
    }
}

fn week(q: &Quota, now: u64) -> Option<&Window> {
    q.windows
        .iter()
        .find(|w| w.minutes == WEEK && w.name.is_empty() && w.resets_at > now)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Contributor {
    /// Share the root row with this snapshot. Navigation resolves its id again on click.
    pub session: SharedRow<AgentSession>,
    pub tokens: u64,
    pub children: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Pace {
    pub from: u16,
    pub to: u16,
    pub tokens: u64,
    pub leaders: Vec<Contributor>,
}

impl Pace {
    pub fn fast(&self) -> bool {
        self.to.saturating_sub(self.from) >= 5
    }
}

fn median(counts: &BTreeMap<u16, u64>) -> Option<u16> {
    let mut left = counts.values().sum::<u64>().div_ceil(2);
    counts.iter().find_map(|(&value, &count)| {
        left = left.saturating_sub(count);
        (left == 0).then_some(value)
    })
}

/// Read only the workspace that supplied the displayed quota. Hidden or missing
/// roots still count in the denominator, but never become clickable session rows.
pub fn recent(w: &Workspace, agent: Agent, q: &Quota, now: u64) -> Option<Pace> {
    let reset = week(q, now)?.resets_at;
    let end = now / 60;
    let start = end.saturating_sub(MINUTES);
    let sessions = || w.agent_sessions.iter().filter(|s| s.runtime == agent);
    // Match the same latest reading (first of a tie) used by quota_merge.
    let owner = sessions().filter_map(|s| w.content.get(&s.id)).find(|c| {
        c.quota
            .as_ref()
            .is_some_and(|v| v.at == q.at && week(v, now) == week(q, now))
    })?;
    let account = owner.recent_usage.as_ref()?.account?;
    let threads: FxHashMap<_, _> = sessions()
        .filter_map(|s| {
            let card = w.content.get(&s.id)?;
            let usage = card.recent_usage.as_deref()?;
            (usage.account == Some(account))
                .then_some((s.cli_session_id.as_str(), (s, card, usage)))
        })
        .collect();
    let mut readings = BTreeMap::<u64, BTreeMap<u16, u64>>::new();
    let mut groups = FxHashMap::<&str, Contributor>::default();
    let mut total = 0u64;
    for &(thread, card, usage) in threads.values() {
        if usage.reset.abs_diff(reset) > RESET_SKEW {
            continue;
        }
        let mut tokens = 0u64;
        for m in usage.minutes.iter().rev().take_while(|m| m.minute >= start) {
            if m.minute >= end {
                continue;
            }
            tokens = tokens.saturating_add(m.tokens);
            let histogram = readings.entry(m.minute).or_default();
            for &(used, count) in &m.readings {
                *histogram.entry(used).or_default() += u64::from(count);
            }
        }
        if tokens == 0 {
            continue;
        }
        total = total.saturating_add(tokens);
        let (mut root, mut content) = (thread, card);
        // A broken or cyclic chain must not attach a child to an unrelated row.
        for _ in 0..threads.len() {
            if content.parent.is_empty() {
                break;
            }
            let Some(&(parent, parent_card, _)) = threads.get(content.parent.as_str()) else {
                break;
            };
            (root, content) = (parent, parent_card);
        }
        if !content.parent.is_empty() || !crate::status_group::shown(w, root) {
            continue;
        }
        let row = groups.entry(&root.id).or_insert_with(|| Contributor {
            session: root.clone(),
            tokens: 0,
            children: 0,
        });
        row.tokens = row.tokens.saturating_add(tokens);
        row.children += usize::from(root.id != thread.id);
    }
    if readings.len() < 2 {
        return None;
    }
    let mut leaders: Vec<_> = groups.into_values().collect();
    leaders.sort_by(|a, b| {
        b.tokens
            .cmp(&a.tokens)
            .then(a.session.id.cmp(&b.session.id))
    });
    leaders.truncate(3);
    Some(Pace {
        from: median(readings.first_key_value()?.1)?,
        to: median(readings.last_key_value()?.1)?,
        tokens: total,
        leaders,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::Content;

    const NOW: u64 = 60_000;
    const RESET: u64 = NOW + 604_800;

    fn quota(at: u64, used: u16, resets_at: u64) -> Quota {
        Quota {
            at,
            windows: vec![Window {
                used,
                minutes: WEEK,
                resets_at,
                ..Window::default()
            }],
            ..Quota::default()
        }
    }

    fn add(w: &mut Workspace, id: &str, parent: &str, owner: &str, samples: &[(u64, u16, u64)]) {
        let mut row = crate::sample::every_state().agent_sessions.remove(0);
        row.runtime = Agent::Codex;
        row.id = format!("fibo-{id}");
        row.cli_session_id = id.into();
        let mut usage = ThreadUsage::new(Some(owner));
        let mut card = Content {
            interactive: parent.is_empty(),
            parent: parent.to_string(),
            ..Content::default()
        };
        for &(at, used, tokens) in samples {
            let q = quota(at, used, RESET);
            usage.record(&q, tokens);
            card.quota = Some(q);
        }
        card.recent_usage = Some(Box::new(usage));
        w.content.insert(row.id.clone(), card.into());
        w.agent_sessions.push(row);
    }

    #[test]
    fn pace_groups_nested_threads_and_ranks_visible_roots_on_one_account() {
        let mut w = Workspace::default();
        add(&mut w, "root", "", "one", &[(NOW - 1800, 0, 40)]);
        add(&mut w, "child", "root", "one", &[(NOW - 500, 2, 20)]);
        add(&mut w, "grandchild", "child", "one", &[(NOW - 62, 5, 10)]);
        add(&mut w, "second", "", "one", &[(NOW - 61, 5, 20)]);
        add(&mut w, "unlinked", "gone", "one", &[(NOW - 72, 5, 10)]);
        add(&mut w, "outside", "", "two", &[(NOW - 70, 99, 999)]);
        add(&mut w, "unknown", "", "", &[(NOW - 70, 99, 999)]);
        let q = quota(NOW - 61, 5, RESET);
        let p = recent(&w, Agent::Codex, &q, NOW).unwrap();
        assert_eq!((p.from, p.to, p.tokens), (0, 5, 100));
        assert!(p.fast());
        let rows: Vec<_> = p
            .leaders
            .iter()
            .map(|c| (c.session.id.as_str(), c.tokens, c.children))
            .collect();
        assert_eq!(rows, [("fibo-root", 70, 2), ("fibo-second", 20, 0)]);
        assert!(recent(&w, Agent::Claude, &q, NOW).is_none());
        assert!(recent(&w, Agent::Codex, &q, RESET).is_none());
        assert!(recent(&w, Agent::Codex, &q, NOW + 1800).is_none());
    }

    #[test]
    fn pace_ignores_partial_minutes_and_isolated_readings() {
        let mut w = Workspace::default();
        add(
            &mut w,
            "a",
            "",
            "one",
            &[
                (NOW - 1801, 0, 999),
                (NOW - 1770, 70, 1),
                (NOW - 1769, 31, 1),
                (NOW - 1768, 70, 1),
                (NOW - 120, 74, 1),
                (NOW, 98, 999),
            ],
        );
        let q = quota(NOW, 98, RESET);
        let p = recent(&w, Agent::Codex, &q, NOW + 59).unwrap();
        assert_eq!((p.from, p.to, p.tokens), (70, 74, 4));
        assert!(!p.fast());
        assert!(recent(&w, Agent::Codex, &quota(NOW, 98, RESET + 300), NOW).is_none());
    }

    #[test]
    fn pace_keeps_only_one_week_and_the_bounded_minute_window() {
        let mut usage = ThreadUsage::new(Some("private-account"));
        for t in 0..100 {
            usage.record(&quota(NOW + t * 60, 50, RESET + t % 3), 10);
        }
        assert_eq!(usage.minutes.len(), 31);
        usage.record(&quota(NOW + 6000, 0, RESET + 3600), 7);
        assert_eq!(usage.minutes.len(), 1);
        assert_eq!(usage.minutes[0].tokens, 7);
        let saved = serde_json::to_string(&usage).unwrap();
        assert!(!saved.contains("private-account"));
        assert_eq!(serde_json::from_str::<ThreadUsage>(&saved).unwrap(), usage);
    }
}
