//! A turn the account's usage limit ended: when that limit renews, and whether it has.
//!
//! When: the error says it (`try again at Dec 22nd, 2026 7:04 AM`, `resets 3pm
//! (Asia/Shanghai)`), to the minute and in the zone of the machine that ran the CLI. The
//! limits the same log recorded before the error say the same moment to the second
//! (`resets_at`), but the record that comes with the error itself has no windows at all, and
//! the percentage beside an earlier one can read 74 while the account is out (12-17). So the
//! error's words decide, and `resets_at` only makes them exact.
//!
//! Whether: never from the clock alone. An account may renew days early (12-20) and a limit
//! may move, so a reading taken after the moment has to say it is open.
use crate::content::{Content, Turn};
use crate::quota::Quota;
use jiff::{Timestamp, ToSpan, civil, tz::TimeZone};
use regex::Regex;
use std::sync::OnceLock;

const SLACK: i64 = 86_400;
/// No limit CLIs report today is further ahead than a month.
const LONGEST: i64 = 35 * 86_400;
const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

macro_rules! pattern {
    ($name:ident, $text:literal) => {
        fn $name() -> &'static Regex {
            static RE: OnceLock<Regex> = OnceLock::new();
            RE.get_or_init(|| Regex::new($text).expect("a valid pattern"))
        }
    };
}
pattern!(clock, r"(?i)^(\d{1,2})(?::(\d{2}))?\s*(am|pm)$");
pattern!(
    dated,
    r"^([A-Za-z]{3})[a-z]* (\d{1,2})(?:, (\d{4}))?(?: at|,) (.+)$"
);
// Codex: the day is left out when it is today's.
pattern!(
    codex,
    r"(?i)hit your usage limit[\s\S]*?try again at (?:([a-z]{3}) (\d{1,2})(?:st|nd|rd|th)?, (\d{4}) )?(\d{1,2}:\d{2} ?[ap]m)"
);
// Claude Code, also behind an organization's spend limit, where the window it names is the
// one that opens again.
pattern!(
    claude,
    r"(?i)(?:hit|reached) your [^\n]*?limit\b[^\n]*?\bresets ((?:[a-z]{3} \d{1,2}(?: at|,) )?\d{1,2}(?::\d{2})?\s?[ap]m(?: \([^)\n]+\))?)"
);

/// When the limit that ended this turn renews, Unix seconds. None: the turn did not end on
/// one, or the CLI did not say when. To the minute, its seconds dropped, unless a recorded
/// window has them.
pub fn renews_at(c: &Content) -> Option<u64> {
    let failed = c.failed_at().filter(|_| c.turn == Turn::Error)?;
    let failed = i64::try_from(failed).ok()?;
    let said = if let Some(m) = codex().captures(&c.error) {
        let time = m[4].to_owned();
        let words = match (m.get(1), m.get(2), m.get(3)) {
            (Some(month), Some(day), Some(year)) => {
                let (month, day, year) = (month.as_str(), day.as_str(), year.as_str());
                format!("{month} {day}, {year} at {time}")
            }
            _ => time,
        };
        reset_time(&words, failed, LONGEST)
    } else {
        reset_time(
            claude().captures(&c.error)?.get(1)?.as_str(),
            failed,
            LONGEST,
        )
    };
    let said = u64::try_from(said).ok().filter(|at| *at > 0)?;
    let exact = (c.quota.iter().flat_map(|q| &q.windows))
        .map(|w| w.resets_at)
        .find(|at| (said..said + 60).contains(at));
    Some(exact.unwrap_or(said))
}

/// Why a failed turn stopped, in the few words a row has: a used-up limit with when it
/// renews, in this machine's time, else what the reasons rules know. Past that time only the
/// clock says so, never that it has renewed. None: no rule knows the error.
pub fn stopped_on(c: &Content, now: u64) -> Option<String> {
    use crate::reason::{Kind, rules};
    match renews_at(c) {
        Some(at) if at > now => Some(crate::t!(
            "额度用完 · {when} 恢复",
            when = crate::time::upcoming(at, now)
        )),
        Some(_) => Some(crate::t!("额度用完 · 已到恢复时间").into()),
        None => Some(rules().phrase(Kind::Error, &c.error).text).filter(|t| !t.is_empty()),
    }
}

/// What a reading taken now says of the limit that ended a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Room {
    Open,
    /// Still used up, until then when the reading says.
    Spent(Option<u64>),
}

/// Whether `reading` has room for a turn that `error` ended. `allowed` is the provider's own
/// yes or no, when it gives one; the percentages decide otherwise. A window counting only one
/// model matters only to a turn whose error names that model.
pub fn room(reading: &Quota, allowed: Option<bool>, error: &str, now: u64) -> Room {
    let error = error.to_lowercase();
    let spent: Vec<u64> = (reading.windows.iter())
        .filter(|w| w.name.is_empty() || error.contains(&w.name.to_lowercase()))
        .filter(|w| w.used >= 100 && !w.reset(now))
        .map(|w| w.resets_at)
        .collect();
    if allowed == Some(true) || (allowed.is_none() && spent.is_empty()) {
        return Room::Open;
    }
    Room::Spent(spent.into_iter().max().filter(|at| *at > now))
}

/// "Nov 7 at 3:49pm (Asia/Shanghai)", "Oct 9, 2:59pm (UTC)", "Oct 9, 2026 at 3pm", "3pm (UTC)".
/// A window is never further ahead than its length, which settles the year or the day. 0 when
/// it reads as none of them: a window then says nothing of when, rather than the wrong time.
pub fn reset_time(text: &str, now: i64, span: i64) -> i64 {
    let mut s = text.trim();
    let mut zone = TimeZone::system();
    if let (Some(open), true) = (s.rfind('('), s.ends_with(')')) {
        if let Ok(named) = TimeZone::get(&s[open + 1..s.len() - 1]) {
            zone = named;
        }
        s = s[..open].trim();
    }
    let Ok(at) = Timestamp::from_second(now) else {
        return 0;
    };
    let today = at.to_zoned(zone.clone()).date();
    let moment = |date: civil::Date, (h, m): (i8, i8)| -> Option<i64> {
        let local = civil::DateTime::new(date.year(), date.month(), date.day(), h, m, 0, 0).ok()?;
        Some(local.to_zoned(zone.clone()).ok()?.timestamp().as_second())
    };
    if let Some(d) = dated().captures(s) {
        let month = d[1].to_ascii_lowercase();
        let Some(month) = MONTHS.iter().position(|m| *m == month) else {
            return 0;
        };
        let (Some(time), Ok(day)) = (hour_minute(&d[4]), d[2].parse::<i8>()) else {
            return 0;
        };
        let on = |year: i16| civil::Date::new(year, month as i8 + 1, day).ok();
        if let Some(year) = d.get(3).and_then(|y| y.as_str().parse().ok()) {
            return on(year).and_then(|x| moment(x, time)).unwrap_or(0);
        }
        let mut past = 0;
        for year in today.year() - 1..=today.year() + 1 {
            let Some(r) = on(year).and_then(|x| moment(x, time)) else {
                continue;
            };
            if r >= now - SLACK && r <= now + span + SLACK {
                return r;
            }
            if r < now {
                past = r;
            }
        }
        return past;
    }
    let Some(time) = hour_minute(s) else {
        return 0;
    };
    (0..=2)
        .filter_map(|d: i64| today.checked_add(d.days()).ok())
        .filter_map(|date| moment(date, time))
        .find(|r| *r > now)
        .unwrap_or(0)
}

fn hour_minute(text: &str) -> Option<(i8, i8)> {
    let m = clock().captures(text.trim())?;
    let pm = m[3].eq_ignore_ascii_case("pm");
    let hour = m[1].parse::<i8>().ok()? % 12 + if pm { 12 } else { 0 };
    let minute = m.get(2).map_or(Some(0), |x| x.as_str().parse().ok())?;
    Some((hour, minute))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quota::Window;

    fn at(zone: &str, y: i16, mo: i8, d: i8, h: i8, m: i8) -> u64 {
        let zone = TimeZone::get(zone).unwrap();
        let when = civil::DateTime::new(y, mo, d, h, m, 0, 0).unwrap();
        when.to_zoned(zone).unwrap().timestamp().as_second() as u64
    }
    fn here(y: i16, mo: i8, d: i8, h: i8, m: i8) -> u64 {
        let when = civil::DateTime::new(y, mo, d, h, m, 0, 0).unwrap();
        let zoned = when.to_zoned(TimeZone::system()).unwrap();
        zoned.timestamp().as_second() as u64
    }
    fn failed(error: &str, at: u64, resets: &[u64]) -> Content {
        Content {
            turn: Turn::Error,
            error: error.into(),
            signal_at: at,
            quota: (!resets.is_empty()).then(|| Quota {
                windows: resets.iter().map(|r| window(100, *r, "")).collect(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }
    #[test]
    fn a_stopped_turn_says_the_limit_and_when_it_renews() {
        let spend = "You've hit your individual spend limit · run /usage-credits to ask your admin for a higher limit · your 5-hour limit resets 10:20pm (Asia/Shanghai)";
        let at_stop = at("Asia/Shanghai", 2026, 12, 23, 19, 48);
        let renews = at("Asia/Shanghai", 2026, 12, 23, 22, 20);
        let c = failed(spend, at_stop, &[]);
        assert_eq!(renews_at(&c), Some(renews));
        let when = crate::time::upcoming(renews, at_stop);
        assert_eq!(
            stopped_on(&c, at_stop).unwrap(),
            format!("额度用完 · {when} 恢复")
        );
        assert_eq!(stopped_on(&c, renews).unwrap(), "额度用完 · 已到恢复时间");
        // No time given, another error a rule knows, and one no rule does.
        let says = |e: &str| stopped_on(&failed(e, at_stop, &[]), at_stop);
        assert_eq!(says("You've hit your usage limit.").unwrap(), "额度用完");
        assert_eq!(says("Not logged in").unwrap(), "要重新登录");
        assert_eq!(says("zzz"), None);
        assert_eq!(says(""), None);
    }
    fn window(used: u16, resets_at: u64, name: &str) -> Window {
        Window {
            minutes: 300,
            used,
            resets_at,
            name: name.into(),
        }
    }

    const CODEX_WEEK: &str = "You’ve hit your usage limit. Visit https://chatgpt.com/settings/usage to purchase more credits or try again at Dec 22nd, 2026 7:04 AM.";

    /// The real 12-17 error and the window recorded a second before it: the same moment, one
    /// to the minute and one to the second.
    #[test]
    fn codex_words_are_this_machines_time_and_its_window_makes_them_exact() {
        let stopped = here(2026, 12, 17, 17, 56);
        let said = here(2026, 12, 22, 7, 4);
        assert_eq!(renews_at(&failed(CODEX_WEEK, stopped, &[])), Some(said));
        let exact = failed(CODEX_WEEK, stopped, &[said - 9_000, said + 16]);
        assert_eq!(renews_at(&exact), Some(said + 16));
        // A window of another time is not this limit's.
        let other = failed(CODEX_WEEK, stopped, &[said + 5 * 86_400]);
        assert_eq!(renews_at(&other), Some(said));
        // The five-hour one leaves today's date out.
        let short = "You've hit your usage limit. Try again at 11:30 PM.";
        let got = renews_at(&failed(short, stopped, &[]));
        assert_eq!(got, Some(here(2026, 12, 17, 23, 30)));
        // Said before midnight of a time after it: tomorrow's.
        let late = "You've hit your usage limit. Try again at 1:10 AM.";
        let got = renews_at(&failed(late, here(2026, 12, 17, 23, 0), &[]));
        assert_eq!(got, Some(here(2026, 12, 18, 1, 10)));
    }

    /// Every wording of Claude Code's found in this machine's logs, July to November.
    #[test]
    fn claude_words_are_read_in_the_zone_they_name() {
        let zone = "Asia/Shanghai";
        let stopped = at(zone, 2026, 11, 17, 12, 25);
        for (error, when) in [
            (
                "You've hit your 5-hour limit · resets 1:20pm (Asia/Shanghai)",
                at(zone, 2026, 11, 17, 13, 20),
            ),
            (
                "You've hit your session limit · resets 12:20am (Asia/Shanghai)",
                at(zone, 2026, 11, 18, 0, 20),
            ),
            (
                "You've hit your weekly limit · resets Nov 20 at 6pm (Asia/Shanghai)",
                at(zone, 2026, 11, 20, 18, 0),
            ),
            (
                "You've hit your Fable limit · resets Nov 20 at 6pm (Asia/Shanghai)",
                at(zone, 2026, 11, 20, 18, 0),
            ),
            (
                "You've hit your org's monthly spend limit · visit https://claude.ai/admin-settings/usage to raise it · your 5-hour limit resets 3:30pm (Asia/Shanghai)",
                at(zone, 2026, 11, 17, 15, 30),
            ),
            (
                "You've hit your 5-hour limit · resets 6am (UTC)",
                at("UTC", 2026, 11, 17, 6, 0),
            ),
        ] {
            assert_eq!(
                renews_at(&failed(error, stopped, &[])),
                Some(when),
                "{error}"
            );
        }
    }

    /// A failure with no moment to wait for, or on someone else's account, is not offered.
    #[test]
    fn other_failures_have_no_moment() {
        for error in [
            "",
            "Credit balance is too low",
            "You've reached your Fable 5 limit. Run /usage-credits to continue or switch models with /model.",
            "API Error: Request rejected (429) · Your token-plan 5-hour quota has been exhausted. The quota will reset at 07-29 06:58:00 UTC.",
            "API Error: 529 overloaded",
            "You've hit your usage limit. Visit https://chatgpt.com/settings/usage to purchase more credits.",
        ] {
            assert_eq!(
                renews_at(&failed(error, 1_797_000_000, &[])),
                None,
                "{error}"
            );
        }
        let mut done = failed(CODEX_WEEK, 1_797_000_000, &[]);
        done.turn = Turn::Completed;
        assert_eq!(
            renews_at(&done),
            None,
            "the turn no longer stands on that error"
        );
    }

    #[test]
    fn a_reading_opens_only_when_nothing_it_counts_is_used_up() {
        let now = 1_000;
        let q = |windows| Quota {
            at: now,
            windows,
            ..Default::default()
        };
        let both = q(vec![window(2, 5_000, ""), window(100, 9_000, "")]);
        assert_eq!(room(&both, None, "", now), Room::Spent(Some(9_000)));
        assert_eq!(room(&both, Some(true), "", now), Room::Open);
        // The provider refuses though no window says why.
        let fine = q(vec![window(74, 9_000, "")]);
        assert_eq!(room(&fine, None, "", now), Room::Open);
        assert_eq!(room(&fine, Some(false), "", now), Room::Spent(None));
        // A percentage from before its window rolled over is no longer said of anything.
        assert_eq!(
            room(&q(vec![window(100, 900, "")]), None, "", now),
            Room::Open
        );
        // One model's week stops only turns on that model.
        let fable = q(vec![window(3, 5_000, ""), window(100, 9_000, "Fable")]);
        assert_eq!(room(&fable, None, "hit your 5-hour limit", now), Room::Open);
        assert_eq!(
            room(&fable, None, "You've hit your Fable limit", now),
            Room::Spent(Some(9_000))
        );
    }
}
