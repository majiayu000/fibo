//! When a todo should be looked at again: a calendar day in this machine's time, kept in
//! its log (`TaskLog::due`) so the user's words stay theirs. A date in the title never
//! comes back on its own; this one is shown by `fibo todo list` and at session start.
use super::*;
use fibo_platform::clock::local;

/// Days since 1970-01-01 of a calendar day (proleptic Gregorian).
fn day_number(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
fn days_in(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
/// `(year, month, day)` of a stored or typed `YYYY-MM-DD`; None unless it is a real day.
fn ymd(s: &str) -> Option<(i64, i64, i64)> {
    let mut parts = s.trim().splitn(3, '-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    if y.len() != 4 || m.is_empty() || m.len() > 2 || d.is_empty() || d.len() > 2 {
        return None;
    }
    let (y, m, d): (i64, i64, i64) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    ((1..=12).contains(&m) && (1..=days_in(y, m)).contains(&d)).then_some((y, m, d))
}
/// Today's day number on this machine's calendar.
fn today(now: u64) -> (i64, i64) {
    let t = local(now);
    (
        day_number(t.year.into(), t.month.into(), t.day.into()),
        t.year.into(),
    )
}

/// What `--due` takes: `YYYY-MM-DD`, or `MM-DD` in whichever year puts it nearest today,
/// stored as `YYYY-MM-DD`; `none` clears it. Anything else is refused, never guessed.
pub fn parse_due(input: &str, now: u64) -> Result<Option<String>, String> {
    let input = input.trim();
    if input.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let refused = || {
        t!(
            "到期日写成 2026-12-30 或 12-30，清掉写 none；收到的是「{input}」",
            input
        )
    };
    if let Some((y, m, d)) = ymd(input) {
        return Ok(Some(format!("{y:04}-{m:02}-{d:02}")));
    }
    let (today, year) = today(now);
    let nearest = (year - 1..=year + 1)
        .filter_map(|y| ymd(&format!("{y}-{input}")))
        .min_by_key(|&(y, m, d)| (day_number(y, m, d) - today).abs());
    match nearest {
        Some((y, m, d)) if input.matches('-').count() == 1 => {
            Ok(Some(format!("{y:04}-{m:02}-{d:02}")))
        }
        _ => Err(refused()),
    }
}
/// Days from today until a stored due day: 0 today, negative once it has passed. None for
/// a value that is not a day (written by hand or by a newer build).
pub fn days_until(due: &str, now: u64) -> Option<i64> {
    let (y, m, d) = ymd(due)?;
    Some(day_number(y, m, d) - today(now).0)
}
/// The moment `hour` o'clock comes on a stored due day, on this machine's clock.
pub(super) fn moment(due: &str, hour: i64) -> Option<u64> {
    let (y, m, d) = ymd(due)?;
    let wall = day_number(y, m, d) * 86_400 + hour * 3600;
    // The offset in force then, not now: the clocks may change before that day.
    let guess = wall - local(u64::try_from(wall).ok()?).utc_offset;
    u64::try_from(wall - local(u64::try_from(guess).ok()?).utc_offset).ok()
}
/// How a due day reads next to a todo: `已到期 3 天`, `今天到期`, `明天到期`, `12-30 到期`.
pub fn due_label(due: &str, now: u64) -> String {
    match days_until(due, now) {
        Some(d) if d < 0 => t!("已到期 {n} 天", n = -d),
        Some(0) => t!("今天到期").into(),
        Some(1) => t!("明天到期").into(),
        Some(_) => t!("{day} 到期", day = due.get(5..).unwrap_or(due)),
        None => t!("到期日看不懂：{due}", due),
    }
}

impl Workspace {
    /// A todo's due day, as stored.
    pub fn task_due(&self, id: &str) -> Option<&str> {
        self.task_logs.get(id)?.due.as_deref()
    }
    /// Open todos due today or earlier, the longest overdue first, with days until due.
    pub fn due_tasks(&self, now: u64) -> Vec<(&Task, i64)> {
        let mut due: Vec<(&Task, i64)> = (self.tasks.iter())
            .filter_map(|t| Some((t, days_until(self.task_due(&t.id)?, now)?)))
            .filter(|(_, d)| *d <= 0)
            .filter(|(t, _)| !crate::status::task_state(self, t, now).closed())
            .collect();
        due.sort_by_key(|(_, d)| *d);
        due
    }
    pub(super) fn set_task_due(&mut self, task: String, due: Option<String>) -> Result<(), String> {
        if !self.tasks.iter().any(|t| t.id == task) {
            return Err(t!("待办不存在").into());
        }
        let due = match due {
            Some(day) => Some(match ymd(&day) {
                Some((y, m, d)) => format!("{y:04}-{m:02}-{d:02}"),
                None => return Err(t!("到期日不是 YYYY-MM-DD：{day}", day)),
            }),
            None => None,
        };
        self.task_logs.entry(task.clone()).or_default().due = due;
        self.reschedule_start(&task, crate::time::now());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noon local time on a day, so the test holds in any time zone.
    fn noon(y: i64, m: i64, d: i64) -> u64 {
        let utc_noon = (day_number(y, m, d) * 86_400 + 12 * 3600) as u64;
        let offset = local(utc_noon).utc_offset;
        (utc_noon as i64 - offset) as u64
    }

    #[test]
    fn day_numbers_match_the_calendar() {
        assert_eq!(day_number(1970, 1, 1), 0);
        assert_eq!(day_number(2000, 3, 1), 11_017);
        assert_eq!(day_number(2026, 12, 16) - day_number(2026, 11, 16), 30);
        assert_eq!(day_number(2025, 1, 1) - day_number(2024, 1, 1), 366);
    }

    #[test]
    fn due_takes_a_full_date_or_the_nearest_month_and_day() {
        let now = noon(2026, 12, 16);
        let p = |s| parse_due(s, now);
        assert_eq!(p("2026-12-30"), Ok(Some("2026-12-30".into())));
        assert_eq!(p("2027-1-5"), Ok(Some("2027-01-05".into())));
        assert_eq!(p("12-30"), Ok(Some("2026-12-30".into())));
        assert_eq!(
            p("01-05"),
            Ok(Some("2027-01-05".into())),
            "next year is nearer"
        );
        assert_eq!(
            p("12-01"),
            Ok(Some("2026-12-01".into())),
            "a day just passed"
        );
        assert_eq!(p("none"), Ok(None));
        for bad in [
            "",
            "2026-02-30",
            "2026-13-01",
            "12/30",
            "下周",
            "30",
            "2026-12-30-1",
        ] {
            assert!(p(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn labels_count_local_days() {
        let now = noon(2026, 12, 16);
        assert_eq!(due_label("2026-12-13", now), "已到期 3 天");
        assert_eq!(due_label("2026-12-16", now), "今天到期");
        assert_eq!(due_label("2026-12-17", now), "明天到期");
        assert_eq!(due_label("2026-12-30", now), "12-30 到期");
        assert_eq!(days_until("坏的", now), None);
    }

    #[test]
    fn only_open_todos_due_by_today_come_back_longest_overdue_first() {
        let mut w = crate::sample::every_state();
        let now = noon(2026, 12, 16);
        let space = w.spaces[0].id.clone();
        for id in ["yesterday", "long-ago", "later", "closed"] {
            w.edit(Edit::AddTask(Task {
                id: id.into(),
                space: space.clone(),
                title: id.into(),
                description: String::new(),
                acceptance: vec![],
                agent: Agent::Claude,
            }))
            .unwrap();
        }
        let set = |w: &mut Workspace, id: &str, due: Option<&str>| {
            w.edit(Edit::SetTaskDue {
                task: id.into(),
                due: due.map(Into::into),
            })
        };
        set(&mut w, "yesterday", Some("2026-12-15")).unwrap();
        set(&mut w, "long-ago", Some("2026-12-01")).unwrap();
        set(&mut w, "later", Some("2026-12-30")).unwrap();
        set(&mut w, "closed", Some("2026-12-02")).unwrap();
        w.edit(Edit::SetTaskOutcome {
            id: "closed".into(),
            outcome: Outcome::Completed,
            seen: None,
        })
        .unwrap();
        let due = |w: &Workspace| -> Vec<(String, i64)> {
            (w.due_tasks(now).into_iter())
                .map(|(t, d)| (t.id.clone(), d))
                .collect()
        };
        assert_eq!(
            due(&w),
            [("long-ago".to_owned(), -15), ("yesterday".to_owned(), -1)]
        );

        set(&mut w, "long-ago", None).unwrap();
        assert_eq!(w.task_due("long-ago"), None);
        assert_eq!(due(&w), [("yesterday".to_owned(), -1)]);
        assert!(
            set(&mut w, "yesterday", Some("12-30")).is_err(),
            "the host stores whole dates only"
        );
        assert_eq!(w.task_due("yesterday"), Some("2026-12-15"), "refused whole");
        assert!(set(&mut w, "gone", Some("2026-12-30")).is_err());
    }

    /// A log an older build wrote has no due day; one a newer build wrote keeps it.
    #[test]
    fn a_log_without_a_due_day_reads_as_none() {
        let old: TaskLog = serde_json::from_str(r#"{"created":1,"notes":[]}"#).unwrap();
        assert_eq!(old.due, None);
        let json = serde_json::to_string(&old).unwrap();
        assert!(
            !json.contains("due"),
            "nothing new written when unset: {json}"
        );
        let set: TaskLog = serde_json::from_str(r#"{"due":"2026-12-30"}"#).unwrap();
        assert_eq!(set.due.as_deref(), Some("2026-12-30"));
    }
}
