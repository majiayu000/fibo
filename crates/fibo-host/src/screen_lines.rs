//! A screen's rows read back as the lines the CLI wrote. In a narrow pane a CLI wraps one
//! line over several rows: the approval question, a long option, the footer. The rules in
//! `screen_rules` read whole lines, so the rows are joined first wherever the CLI wrapped.
//!
//! A row continues the one above when both have words, it opens no option or marked line,
//! it starts at or right of where the text above starts, the row above does not end its
//! question, and the row above had no room left for the row's first word. The room is the
//! widest row read: a screen always has a rule, a box or a wrapped line reaching the edge.
//! A single word filling its row was cut, not wrapped, and is joined back without a space.
use fibo_core::reason::width;

pub(crate) mod follow_up;
pub(crate) mod own_answer;

/// Box sides and rules, trimmed off both ends like the frame around a prompt.
pub const FRAME: &[char] = &[
    '│', '┃', '║', '╭', '╮', '╰', '╯', '┌', '┐', '└', '┘', '─', '━', '═',
];
const SIDES: &[char] = &['│', '┃', '║'];
/// A row opening with one of these starts its own line: a cursor, a bullet, a tool's output.
const MARKS: &[char] = &[
    '❯', '›', '>', '▶', '•', '⏺', '⎿', '$', '✔', '✓', '✗', '✘', '■', '└', '├', '#',
];

struct Row<'a> {
    text: &'a str,
    /// Where the text's words begin, past an option's number or a bullet.
    starts: usize,
    indent: usize,
    /// The column the text ends at, and the last one it could reach.
    end: usize,
    room: Option<usize>,
}

/// A numbered option: whether a cursor marks it, its number, its text.
fn option(text: &str) -> Option<(bool, u32, &str)> {
    let rest = text.trim_start_matches(['❯', '›', '>', '▶', ' ']);
    let (n, words) = rest.split_once(". ")?;
    let n = n.parse::<u32>().ok().filter(|n| (1..=9).contains(n))?;
    Some((rest.len() != text.len(), n, words.trim()))
}
fn option_text(text: &str) -> Option<&str> {
    option(text).map(|(_, _, words)| words)
}
fn is_rule(text: &str) -> bool {
    text.chars().all(|c| ('\u{2500}'..='\u{257F}').contains(&c))
}

fn row(line: &str) -> Option<Row<'_>> {
    let text = line.trim().trim_matches(FRAME).trim();
    if text.is_empty() {
        return None;
    }
    let raw = line.trim_end();
    let lead = raw.len() - raw.trim_start().len();
    let rest = raw.trim_start();
    let inside = rest.trim_start_matches(SIDES);
    // Inside a box the indent is counted from its side, and the room ends at the other one.
    let (indent, room) = if inside.len() != rest.len() {
        let side = width(&rest[..rest.len() - inside.len()]);
        let indent = inside.len() - inside.trim_start().len();
        let boxed = rest.trim_end_matches(SIDES).len() != rest.len();
        (
            lead + side + indent,
            boxed.then(|| width(raw).saturating_sub(2)),
        )
    } else {
        (lead, None)
    };
    let head = option_text(text)
        .or_else(|| {
            text.strip_prefix(MARKS)
                .filter(|r| r.starts_with(' '))
                .map(str::trim_start)
        })
        .map_or(0, |words| width(&text[..text.len() - words.len()]));
    Some(Row {
        text,
        starts: indent + head,
        indent,
        end: indent + width(text),
        room,
    })
}

/// How `row` continues `above`: after a space, or with nothing between when one word longer
/// than the room was cut (a path, a run of CJK text). None: it starts a line of its own.
fn continues(above: &Row, row: &Row, room: usize) -> Option<&'static str> {
    let first = row.text.split_whitespace().next().unwrap_or("");
    // A CLI may keep the last column free: a word that would end in it wraps too.
    let room = above.room.unwrap_or(room);
    let wrapped = above.end + 1 + width(first) + 1 > room;
    let joins = option_text(row.text).is_none()
        && !row.text.starts_with(MARKS)
        && !is_rule(row.text)
        && !is_rule(above.text)
        && !above.text.ends_with(['?', '？'])
        && row.indent >= above.starts
        && wrapped;
    let cut = above.end + 2 > room && !above.text.contains(char::is_whitespace);
    joins.then_some(if cut { "" } else { gap(above.text) })
}

/// What goes between a wrapped row and the next one. A CLI also breaks after a hyphen inside a
/// word: a space put there would name another command than 「以后不再询问」 grants.
pub(crate) fn gap(above: &str) -> &'static str {
    let last = above.rsplit(char::is_whitespace).next().unwrap_or("");
    let inside = last.ends_with('-') && last.contains(|c: char| c.is_alphanumeric());
    if inside {
        ""
    } else {
        " "
    }
}

/// The non-empty lines of `tail`, frames trimmed, with wrapped rows joined by a space.
pub fn logical(tail: &str) -> Vec<String> {
    let lines: Vec<_> = tail.lines().collect();
    let room = lines.iter().map(|l| width(l.trim_end())).max().unwrap_or(0);
    join_rows(lines, room)
}

fn join_rows(lines: Vec<&str>, room: usize) -> Vec<String> {
    let question = crate::screen_ask::last_question(&lines);
    let mut out: Vec<String> = vec![];
    let mut above: Option<Row> = None;
    for (i, line) in lines.into_iter().enumerate() {
        let Some(r) = row(line) else {
            above = None;
            continue;
        };
        // Codex reserves a margin for the question that differs from the
        // options' margin. Use the same bounded question as the approval card.
        let gap = if question.is_some_and(|(first, last)| first < i && i <= last) {
            Some(" ")
        } else {
            above.as_ref().and_then(|a| continues(a, &r, room))
        };
        match (gap, out.last_mut()) {
            (Some(gap), Some(line)) => {
                line.push_str(gap);
                line.push_str(r.text);
            }
            _ => out.push(r.text.to_owned()),
        }
        above = Some(r);
    }
    out
}

/// Wide OpenCode panes draw the project directory beside the last menu entries
/// and a version beside the empty bottom border. Keep the anchor check strict:
/// only remove text aligned with that sidebar, never a subsequent output row.
pub(crate) fn opencode_lines(tail: &str) -> Vec<String> {
    let sidebar = tail.trim_end().lines().next_back().and_then(|bottom| {
        let (pad, version) = bottom.split_once("• OpenCode ")?;
        (pad.trim() == "┃"
            && pad.ends_with("  ")
            && version.split('.').count() == 3
            && version.split('.').all(|part| part.parse::<u32>().is_ok()))
        .then(|| width(pad))
    });
    let mut lines = if let Some(column) = sidebar {
        let left = tail.lines().map(|line| {
            if !line.trim_start().starts_with('┃') || line.len() <= column {
                return line;
            }
            let (mut col, mut byte) = (0, 0);
            for part in line.split_inclusive(' ') {
                col += width(part);
                byte += part.len();
                if col >= column {
                    break;
                }
            }
            if col == column && line[..byte].ends_with("  ") {
                line[..byte].trim_end()
            } else {
                line
            }
        });
        // Keep the actual room. Inferring it from a short footer could join
        // the next output row to that footer and revive an answered question.
        join_rows(left.collect(), column)
    } else {
        logical(tail)
    };
    const HINTS: &str = "ctrl+f fullscreen  ⇆ select  enter confirm";
    const BUTTONS: &str = "Allow once   Allow always   Reject";
    // In a split pane even Reject can be clipped. Require all three
    // button starts, the permission header and both rows cut at the
    // same edge. The legend starts one column before the buttons.
    if let [body @ .., buttons, hints] = lines.as_mut_slice() {
        if buttons.len() > BUTTONS.len() - "Reject".len()
            && BUTTONS.starts_with(buttons.as_str())
            && HINTS.starts_with(hints.as_str())
            && width(hints) == buttons.len() + 1
            && body.iter().any(|s| s == "△ Permission required")
        {
            buttons.push_str(&BUTTONS[buttons.len()..]);
        }
    }
    // Shrinking a pane can clip the old shortcut row anywhere before
    // OpenCode repaints it. Only a prefix of the legend after the buttons
    // is decoration. Keep changes to the request, buttons or other text.
    for line in lines.iter_mut().rev().take(3) {
        if let Some((buttons, hints)) = line.split_once(" Reject ") {
            if buttons.starts_with("Allow once ") && HINTS.starts_with(hints.trim_start()) {
                line.truncate(buttons.len() + " Reject".len());
            }
        }
    }
    lines
}

/// Codex 0.179 lays out the three shortcuts on one, two or three rows.
/// Even a clipped question whose numbers we cannot verify still consumes Enter.
pub(crate) fn codex_submit(tail: &str) -> bool {
    follow_up::footer(tail).is_some()
}

/// Keep the title together even when it begins with a number. The bullets
/// printed in scrollback are never the menu. Only the focused prompt counts.
pub(crate) fn codex_lines(tail: &str) -> Vec<String> {
    // A narrow request_user_input panel moves entire shortcuts onto the
    // next row, dropping the separator. Require all three in order.
    if let Some((body, hints)) = tail.rsplit_once("tab to add notes") {
        if hints
            .split_whitespace()
            .filter(|s| *s != "|")
            .eq("enter to submit answer esc to interrupt".split_whitespace())
        {
            // The timer is clipped at the edge. Treating that as wrapping
            // would join the question to the counter and lose its title.
            let body = body
                .lines()
                .map(|line| match line.split_once(" · auto-resolves in") {
                    Some((title, _))
                        if matches!(
                            title.trim(),
                            "Question 1/1 (1 unanswered)" | "Question 1/1"
                        ) =>
                    {
                        title
                    }
                    _ => line,
                })
                .collect::<Vec<_>>()
                .join("\n");
            let mut lines = logical(&body);
            lines.push("tab to add notes | enter to submit answer | esc to interrupt".into());
            return lines;
        }
    }
    if let Some((body, hints)) = follow_up::footer(tail) {
        let mut lines = logical(body);
        lines.push(hints);
        return lines;
    }
    if let Some((before, after)) = tail.rsplit_once("⇧← to answer") {
        let mut above = before.trim_end().lines().rev().map(str::trim);
        // During the final seconds of a sleep, Codex adds e.g. " · 9s".
        // The countdown changes neither the question nor the key that opens it.
        let count = above.next().and_then(follow_up::count);
        if let Some(n) = count.filter(|_| {
            above.next() == Some(follow_up::HEADER)
                && after.trim_start().starts_with('›')
                && after.trim().lines().count() <= 10
        }) {
            return vec![format!(
                "? {n} question{} ⇧← to answer",
                if n == 1 { "" } else { "s" }
            )];
        }
    }
    logical(tail)
}

/// What Enter would answer in a menu still open at the bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMenu {
    /// A numbered 「Yes」 menu or the OpenCode 「Allow once」 panel.
    Approval,
    /// Option 1 says 「Trust」: Codex trusting the folder.
    Trust,
}
/// OpenCode 1.19.5 wraps each column separately in a split pane. The request
/// and Reject may be gone. Read both complete left labels just to block input,
/// never to construct a question or choose a button.
fn opencode_menu(tail: &str) -> bool {
    if !tail.contains('⇆') {
        return false;
    }
    let mut rows = tail
        .trim_end()
        .lines()
        .rev()
        .map_while(|line| line.trim_start().strip_prefix('┃').map(str::trim_end))
        .fuse()
        .skip_while(|line| line.is_empty());
    for (label, next) in [("ctrl+f fullscreen", "⇆"), ("Allow once", "Al")] {
        let group: Vec<_> = rows.by_ref().take_while(|line| !line.is_empty()).collect();
        let Some(top) = group.last() else {
            return false;
        };
        let Some((_, right)) = top.trim_start().split_once("  ") else {
            return false;
        };
        let right = right.trim_start();
        let column = top.len() - right.len();
        let left = group
            .iter()
            .rev()
            .flat_map(|line| line.chars().take(column))
            .filter(|c| !c.is_whitespace());
        if !right.starts_with(next) || !left.eq(label.chars().filter(|c| !c.is_whitespace())) {
            return false;
        }
    }
    rows.any(|line| line.trim_start().starts_with('△'))
}

/// An open menu at the bottom can take Enter even when no rule read its question.
pub fn open_menu_at_bottom(tail: &str) -> Option<OpenMenu> {
    if opencode_menu(tail) {
        return Some(OpenMenu::Approval);
    }
    let lines = logical(tail);
    let last = lines.iter().rposition(|l| option(l).is_some())?;
    // Below the last option only its footer: anything more and the menu was answered.
    if last + 3 < lines.len() {
        return None;
    }
    let top = lines[..last]
        .iter()
        .rposition(|l| option(l).is_none())
        .map_or(0, |i| i + 1);
    let menu: Vec<_> = lines[top..=last].iter().filter_map(|l| option(l)).collect();
    if !menu.iter().any(|(cursor, _, _)| *cursor) {
        return None;
    }
    match menu.first()? {
        (_, 1, words) if words.starts_with("Yes") => Some(OpenMenu::Approval),
        (_, 1, words) if words.starts_with("Trust") => Some(OpenMenu::Trust),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{gap, logical, open_menu_at_bottom, OpenMenu};

    /// `rm -` and `git log --` end in a dash that is a word of its own.
    #[test]
    fn only_a_hyphen_inside_a_word_joins_without_a_space() {
        assert_eq!(gap("with `touch phone-walk-"), "");
        for apart in [
            "for commands that start",
            "with `rm -",
            "with `git log --",
            "",
        ] {
            assert_eq!(gap(apart), " ", "{apart}");
        }
    }

    #[test]
    fn a_narrow_codex_approval_reads_as_whole_lines() {
        let screen = "\
• Running touch phone-walk-cod…
    + Show details

  Would you like to run the
  following command?

› 1. Yes, proceed (y)
  2. Yes, and don't ask again
     for commands that start
     with `touch phone-walk-
     codex.txt` (p)
  3. No, and tell Codex what to
     do differently (esc)

  Press enter to confirm or esc
  to cancel
";
        assert_eq!(
            logical(screen),
            [
                "• Running touch phone-walk-cod… + Show details",
                "Would you like to run the following command?",
                "› 1. Yes, proceed (y)",
                "2. Yes, and don't ask again for commands that start with `touch phone-walk-codex.txt` (p)",
                "3. No, and tell Codex what to do differently (esc)",
                "Press enter to confirm or esc to cancel",
            ]
        );
    }
    #[test]
    fn rows_that_were_not_wrapped_stay_apart() {
        // Short rows, a question's end, rules, options and output each keep their line.
        let screen = "\
──────────────────────────────────────────
 Bash command
 touch second.txt
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 Do you want to make this edit to a file?
 Somewhere more text that runs on and on
 ❯ 1. Yes
   2. No
  ⎿  Interrupted · What should Claude do?
";
        assert_eq!(
            logical(screen),
            [
                "Bash command",
                "touch second.txt",
                "╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌",
                "Do you want to make this edit to a file?",
                "Somewhere more text that runs on and on",
                "❯ 1. Yes",
                "2. No",
                "⎿  Interrupted · What should Claude do?",
            ]
        );
    }
    #[test]
    fn an_open_yes_or_trust_menu_is_found_without_its_question() {
        let open =
            "  Allow this?\n› 1. Yes, proceed (y)\n  2. No (esc)\n\n  Press enter to confirm\n";
        assert_eq!(open_menu_at_bottom(open), Some(OpenMenu::Approval));
        let trust = "  Trust this folder? Codex\n  can read and run files\n\n› 1. Trust and continue\n  2. Back to Agent Command\n     Center\n";
        assert_eq!(open_menu_at_bottom(trust), Some(OpenMenu::Trust));
        // Answered and scrolled on, no cursor, or not a yes/no menu: nothing to wait for.
        let answered = format!("{open}• Ran touch a\n  └ done\n• Done\n›  next\n");
        assert_eq!(open_menu_at_bottom(&answered), None);
        assert_eq!(
            open_menu_at_bottom("Steps:\n1. Yes, it works\n2. No regressions\n"),
            None
        );
        assert_eq!(
            open_menu_at_bottom("› 1. Fix the bug\n  2. Yes, later\n"),
            None
        );
        assert_eq!(
            open_menu_at_bottom("│ >                 │\n  ? for shortcuts\n"),
            None
        );
    }
    #[test]
    fn a_question_never_takes_the_line_after_its_question_mark() {
        // Even with no blank line between them, a reason ending in 「?」 stays its own line.
        let screen = "\
  Would you like to run the following
  command?
  Reason: may I create this file for the
  test?
› 1. Yes, proceed (y)
";
        assert_eq!(
            logical(screen),
            [
                "Would you like to run the following command?",
                "Reason: may I create this file for the test?",
                "› 1. Yes, proceed (y)",
            ]
        );
    }
    #[test]
    fn a_boxed_prompt_wraps_inside_its_box() {
        let screen = "\
╭───────────────────────╮
│ Do you want to make   │
│ this edit to a.rs?    │
│ ❯ 1. Yes              │
│   2. No               │
╰───────────────────────╯
";
        assert_eq!(
            logical(screen),
            [
                "Do you want to make this edit to a.rs?",
                "❯ 1. Yes",
                "2. No"
            ]
        );
    }
}
