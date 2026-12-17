//! `fibo todo list` as a person reads it: one line per todo, the ones due today or earlier
//! first, then the ones waiting on you, and only the first line of the latest note;
//! `fibo todo show` has the rest.
use super::list_text::{one_line, pad, paint};
use fibo_core::reason::{fit, width};
use fibo_core::status::TaskState;

const TITLE: usize = 36;
const NOTE: usize = 44;

pub(super) struct Line {
    pub id: String,
    pub state: TaskState,
    pub space: String,
    pub title: String,
    /// Its due day as it reads (`已到期 3 天`) and days until it, when it has one.
    pub due: Option<(String, Option<i64>)>,
    /// The latest note, whole; only its first line is shown.
    pub note: String,
}

fn tone(s: TaskState) -> &'static str {
    match s {
        TaskState::Claimed | TaskState::Proven | TaskState::Settled => "38;5;79",
        TaskState::Working => "38;5;221",
        TaskState::NotStarted | TaskState::Noted => "",
        _ => "2",
    }
}

fn first_line(s: &str) -> String {
    one_line(s.lines().find(|l| !l.trim().is_empty()).unwrap_or(""))
}

/// Days until due for a todo due today or earlier; None for the rest.
fn overdue(l: &Line) -> Option<i64> {
    l.due.as_ref().and_then(|(_, d)| *d).filter(|d| *d <= 0)
}
fn due_tone(l: &Line) -> &'static str {
    match overdue(l) {
        Some(d) if d < 0 => "38;5;203",
        Some(_) => "38;5;221",
        None => "2",
    }
}

pub(super) fn render(mut lines: Vec<Line>, color: bool) -> String {
    // Due by today first, the longest overdue at the top; then the usual order.
    lines.sort_by_key(|l| (overdue(l).is_none(), overdue(l), l.state.rank()));
    let count = |s: TaskState| lines.iter().filter(|l| l.state == s).count();
    let mut out = t!("{n} 条待办", n = lines.len());
    for s in [
        TaskState::Claimed,
        TaskState::Proven,
        TaskState::Settled,
        TaskState::Working,
        TaskState::Noted,
        TaskState::NotStarted,
        TaskState::Idle,
    ] {
        let n = count(s);
        if n > 0 {
            out.push_str(&format!(" · {} {n}", s.label()));
        }
    }
    let due_now = lines.iter().filter(|l| overdue(l).is_some()).count();
    if due_now > 0 {
        out.push_str(&t!(" · 到期 {n}", n = due_now));
    }
    out.push('\n');
    let col = |f: &dyn Fn(&Line) -> String| lines.iter().map(|l| width(&f(l))).max().unwrap_or(1);
    let title = |l: &Line| fit(&one_line(&l.title), TITLE);
    let note = |l: &Line| {
        let n = fit(&first_line(&l.note), NOTE);
        if n.is_empty() {
            "-".into()
        } else {
            n
        }
    };
    let (state_w, space_w) = (col(&|l| l.state.label().into()), col(&|l| l.space.clone()));
    let (title_w, note_w) = (col(&title), col(&note));
    let due = |l: &Line| l.due.as_ref().map_or(String::new(), |(s, _)| s.clone());
    // The column only when some todo has a day, so lists without any read as before.
    let due_w = lines.iter().any(|l| l.due.is_some()).then(|| col(&due));
    for l in &lines {
        let due_col = due_w.map_or(String::new(), |w| {
            format!("{}  ", paint(color, due_tone(l), &pad(&due(l), w)))
        });
        out.push_str(&format!(
            "{}  {due_col}{}  {}  {}  {}\n",
            paint(color, tone(l.state), &pad(l.state.label(), state_w)),
            pad(&l.space, space_w),
            pad(&title(l), title_w),
            paint(color, "2", &pad(&note(l), note_w)),
            paint(color, "2", &l.id),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn line(id: &str, state: TaskState, note: &str) -> Line {
        Line {
            id: id.into(),
            state,
            space: "her".into(),
            title: "opus5.5缓存为0？？".into(),
            due: None,
            note: note.into(),
        }
    }
    #[test]
    fn a_long_note_shows_only_its_first_line_cut_short() {
        let note = format!("已查实：{}\n\n后续要做：\n1. 合并", "很长的说明".repeat(40));
        let out = render(
            vec![
                line("a", TaskState::Working, &note),
                line("b", TaskState::NotStarted, ""),
            ],
            false,
        );
        assert_eq!(out.lines().count(), 3, "{out}");
        assert!(!out.contains("后续要做"), "{out}");
        let w: Vec<usize> = out.lines().skip(1).map(width).collect();
        assert!(w.iter().all(|w| *w < 130), "{out}");
    }
    #[test]
    fn todos_waiting_on_you_come_first() {
        let out = render(
            vec![
                line("new", TaskState::NotStarted, ""),
                line("work", TaskState::Working, ""),
                line("proven", TaskState::Proven, ""),
            ],
            false,
        );
        let order: Vec<&str> = out
            .lines()
            .skip(1)
            .map(|l| l.rsplit(' ').next().unwrap())
            .collect();
        assert_eq!(order, ["proven", "work", "new"]);
        assert!(
            out.starts_with("3 条待办 · 验收齐了 1 · 进行中 1 · 未开始 1"),
            "{out}"
        );
    }
    #[test]
    fn todos_due_by_today_come_first_and_a_list_without_days_has_no_column() {
        let mut overdue = line("overdue", TaskState::NotStarted, "");
        overdue.due = Some(("已到期 3 天".into(), Some(-3)));
        let mut today = line("today", TaskState::NotStarted, "");
        today.due = Some(("今天到期".into(), Some(0)));
        let mut later = line("later", TaskState::NotStarted, "");
        later.due = Some(("12-30 到期".into(), Some(14)));
        let out = render(
            vec![line("proven", TaskState::Proven, ""), later, today, overdue],
            false,
        );
        let order: Vec<&str> = (out.lines().skip(1))
            .map(|l| l.rsplit(' ').next().unwrap())
            .collect();
        assert_eq!(order, ["overdue", "today", "proven", "later"], "{out}");
        assert!(out.lines().next().unwrap().ends_with(" · 到期 2"), "{out}");
        assert!(out.contains("已到期 3 天"), "{out}");

        let plain = render(vec![line("a", TaskState::NotStarted, "")], false);
        assert!(!plain.contains("到期"), "{plain}");
    }
}
