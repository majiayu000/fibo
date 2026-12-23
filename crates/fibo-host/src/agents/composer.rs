//! What the input box of Codex or Claude Code holds, read off the screen: whether an Enter
//! sent there now would send something the user left in it. The box is the lowest row opening
//! with the Agent's prompt mark. Its own hint and a suggestion are faint; what a person typed
//! is not.
use super::claude_suggestion::{blank, cell, opening};
use fibo_core::agent::Agent;
use fibo_core::terminal::{libghostty_vt::Terminal, Vt};
use std::io;

const PROMPTS: [&str; 2] = ["❯", "›"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Composer {
    Empty,
    /// Words that are not the Agent's own hint.
    Draft,
    /// The mark points at a numbered option, not at a box.
    Choice,
    /// No such row: a full-screen page, a shell, an Agent not listed here.
    Absent,
}

pub(crate) fn composer(vt: &Vt) -> io::Result<Composer> {
    let t = vt.terminal();
    let rows = t.rows().map_err(io::Error::other)?;
    let cols = t.cols().map_err(io::Error::other)?;
    for y in (0..rows).rev() {
        let Some((x, mark)) = opening(t, y, cols)? else {
            continue;
        };
        if !PROMPTS.contains(&mark.as_str()) {
            continue;
        }
        let mut typed = String::new();
        for x in x + 1..cols {
            let Some(c) = cell(t, x, y)? else { continue };
            // A drawn cursor may sit on the hint's first letter: inverse, and not faint.
            let cursor = c.inverse && typed.is_empty();
            if !blank(&c.text) && !c.faint && !cursor {
                typed.push_str(&c.text);
            }
        }
        if !typed.is_empty() {
            let digits = typed.trim_start_matches(|c: char| c.is_ascii_digit());
            let numbered = digits.len() < typed.len() && digits.starts_with('.');
            return Ok(if numbered {
                Composer::Choice
            } else {
                Composer::Draft
            });
        }
        // A draft whose first line is empty: its words are on the next rows of the box.
        let below = if y + 1 < rows {
            opening(t, y + 1, cols)?
        } else {
            None
        };
        let ends = below.is_none_or(|(_, first)| matches!(first.as_str(), "─" | "╰" | "━"));
        return Ok(if ends {
            Composer::Empty
        } else {
            Composer::Draft
        });
    }
    Ok(Composer::Absent)
}

/// The words left unsent in `agent`'s input box, as they stand on screen. `None` unless the
/// box itself is plainly there with somebody's words in it: a message is held back over
/// this, so an Agent, page or layout not measured here answers nothing.
///
/// Claude Code 2.1.357 draws its box between two rules, opening with `❯`, or `!` once a line
/// runs as a shell command. Codex's opens with `›`, or `»` in ultra, and below it only an
/// indented footer follows; its own output starts in the first column.
pub(crate) fn draft(vt: &Vt, agent: Agent) -> io::Result<Option<String>> {
    let marks = match agent {
        Agent::Claude => ["❯", "!"],
        Agent::Codex => ["›", "»"],
        _ => return Ok(None),
    };
    let t = vt.terminal();
    let rows = t.rows().map_err(io::Error::other)?;
    let cols = t.cols().map_err(io::Error::other)?;
    let edge = |y| -> io::Result<bool> {
        Ok(opening(t, y, cols)?.is_some_and(|(x, c)| x == 0 && matches!(c.as_str(), "─" | "━")))
    };
    let mut below_rule = None;
    for y in (0..rows).rev() {
        if agent == Agent::Claude && edge(y)? {
            below_rule = Some(y);
            continue;
        }
        let Some((0, mark)) = opening(t, y, cols)? else {
            continue;
        };
        let known = marks.contains(&mark.as_str());
        let end = match agent {
            Agent::Codex if known => rows,
            Agent::Codex => return Ok(None),
            _ => match below_rule {
                Some(end) if known && y > 0 && edge(y - 1)? => end,
                _ => continue,
            },
        };
        let words = typed(t, y..end, cols, agent == Agent::Claude)?;
        // `› 1. Yes` is a menu, which other checks answer for.
        let digits = words.trim_start_matches(|c: char| c.is_ascii_digit());
        if agent == Agent::Codex && digits.len() < words.len() && digits.starts_with(". ") {
            return Ok(None);
        }
        // An empty line in shell mode still turns what is sent into a command.
        return Ok(match mark.as_str() {
            "!" => Some(format!("! {words}").trim_end().to_owned()),
            _ => Some(words).filter(|w| !w.is_empty()),
        });
    }
    Ok(None)
}

/// What a person typed in the rows of a box, its hint and suggestion left out. `ruled`: the
/// box has a rule under it, so only that ends it; else its first blank row does, and the
/// footer comes next.
fn typed(
    t: &Terminal<'static, 'static>,
    box_rows: std::ops::Range<u16>,
    cols: u16,
    ruled: bool,
) -> io::Result<String> {
    let from = box_rows.start;
    let mut lines: Vec<String> = Vec::new();
    for y in box_rows {
        let (mut line, mut hint, mut cursor) = (String::new(), false, 0);
        // Past the mark and the column after it; the rows under it are indented as far.
        for x in 2..cols {
            let Some(c) = cell(t, x, y)? else { continue };
            if c.faint || blank(&c.text) {
                hint |= c.faint && !blank(&c.text);
                line.push(' ');
            } else {
                cursor += usize::from(c.inverse);
                line.push_str(&c.text);
            }
        }
        // A drawn cursor may sit on the hint's first letter: inverse, and not faint.
        if hint && cursor == 1 && line.trim().chars().count() == 1 {
            line.clear();
        }
        let line = line.trim_end();
        let begun = lines.iter().any(|l| !l.is_empty());
        if line.is_empty() && (begun || (!ruled && y > from)) {
            break;
        }
        lines.push(line.to_owned());
    }
    Ok(lines.join("\n").trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude(input: &str) -> Vt {
        let mut vt = Vt::new(60, 12).unwrap();
        let rule = "─".repeat(60);
        vt.feed(
            format!(
                "\x1b[2J\x1b[H❯ an earlier message\r\n\r\n⏺ Limit.\r\n\r\n{rule}\r\n❯\u{a0}{input}\x1b[0m\r\n{rule}\r\n  ⏵⏵ auto mode on\r\n"
            )
            .as_bytes(),
        );
        vt
    }
    fn codex(input: &str) -> Vt {
        let mut vt = Vt::new(60, 12).unwrap();
        vt.feed(
            format!(
                "\x1b[2J\x1b[H› an earlier message\r\n\r\n■ You've hit your usage limit.\r\n\r\n\x1b[1m›\x1b[22m {input}\x1b[0m\r\n\r\n  \x1b[2mgpt-5 · /tmp\x1b[22m"
            )
            .as_bytes(),
        );
        vt
    }

    #[test]
    fn hints_and_suggestions_leave_the_box_empty_and_typed_words_do_not() {
        for input in [
            "",
            "\x1b[7m \x1b[27m",
            "\x1b[2mAsk Codex to do anything\x1b[22m",
            "\x1b[7mr\x1b[27m\x1b[2mun the tests\x1b[22m",
        ] {
            assert_eq!(
                composer(&claude(input)).unwrap(),
                Composer::Empty,
                "{input:?}"
            );
            assert_eq!(
                composer(&codex(input)).unwrap(),
                Composer::Empty,
                "{input:?}"
            );
        }
        for input in [
            "half a sent",
            "半句话",
            "run\x1b[2m the tests\x1b[22m",
            "\r\n  second line",
        ] {
            assert_eq!(
                composer(&claude(input)).unwrap(),
                Composer::Draft,
                "{input:?}"
            );
            assert_eq!(
                composer(&codex(input)).unwrap(),
                Composer::Draft,
                "{input:?}"
            );
        }
    }

    /// The words a message would be joined to, and nothing on any screen but the box itself.
    #[test]
    fn only_words_in_the_box_itself_are_a_draft() {
        let read = |vt: &Vt, agent| draft(vt, agent).unwrap();
        for (input, words) in [
            ("half a sent", Some("half a sent")),
            ("半句话", Some("半句话")),
            ("run\x1b[2m the tests\x1b[22m", Some("run")),
            ("r\x1b[2mun the tests\x1b[22m", Some("r")),
            ("line one\r\n  line two", Some("line one\nline two")),
            ("\r\n  second line", Some("second line")),
            ("[Image #1]\x1b[7m \x1b[27m", Some("[Image #1]")),
            ("", None),
            ("\x1b[7m \x1b[27m", None),
            ("\x1b[2mTry \"fix the bug\"\x1b[22m", None),
            ("\x1b[7mr\x1b[27m\x1b[2mun the tests\x1b[22m", None),
        ] {
            assert_eq!(
                read(&claude(input), Agent::Claude).as_deref(),
                words,
                "{input:?}"
            );
            assert_eq!(
                read(&codex(input), Agent::Codex).as_deref(),
                words,
                "{input:?}"
            );
            // An Agent whose box nobody measured is never read.
            assert_eq!(read(&claude(input), Agent::Grok), None);
        }
        // A list typed into Claude's box is words; Codex's menus look the same as a list.
        assert_eq!(
            read(&claude("1. fix"), Agent::Claude).as_deref(),
            Some("1. fix")
        );
        assert_eq!(read(&codex("1. Yes"), Agent::Codex), None);
    }

    #[test]
    fn a_shell_line_is_a_draft_and_a_sent_message_is_not() {
        let screen = |rows: &str| {
            let mut vt = Vt::new(60, 12).unwrap();
            vt.feed(format!("\x1b[2J\x1b[H{}", rows.replace('\n', "\r\n")).as_bytes());
            vt
        };
        let rule = "─".repeat(60);
        // 2.1.357: the footer opens with the same mark.
        for (line, words) in [("! ls -l", "! ls -l"), ("!", "!")] {
            let vt = screen(&format!(
                "❯ say hi\n\n⏺ Hi!\n\n{rule}\n{line}\n{rule}\n  ! for shell mode"
            ));
            assert_eq!(draft(&vt, Agent::Claude).unwrap().as_deref(), Some(words));
        }
        // A page without the box: what was said earlier is not waiting to be sent.
        for page in [
            format!("❯ say hi\n\n⏺ Hi!\n\n{rule}\n  Ask · Color\n\n  ❯ 1. Red"),
            format!("{rule}\n❯ say hi\n\n⏺ Hi!\n"),
        ] {
            assert_eq!(
                draft(&screen(&page), Agent::Claude).unwrap(),
                None,
                "{page}"
            );
        }
        for page in ["› say hi\n\n• Hi!\n", "› say hi\n\n• Hi!\n\n■ Stopped"] {
            assert_eq!(draft(&screen(page), Agent::Codex).unwrap(), None, "{page}");
        }
        let ultra = screen("› say hi\n\n• Hi!\n\n» half a sent\n\n  GPT-6 ultra · /tmp");
        assert_eq!(
            draft(&ultra, Agent::Codex).unwrap().as_deref(),
            Some("half a sent")
        );
    }

    #[test]
    fn a_menu_is_a_choice_and_a_shell_has_no_box() {
        let mut vt = Vt::new(60, 8).unwrap();
        vt.feed(
            "\x1b[2J\x1b[H What do you want to do?\r\n\r\n❯ 1. Stop and wait for limit to reset\r\n  2. Upgrade your plan\r\n"
                .as_bytes(),
        );
        assert_eq!(composer(&vt).unwrap(), Composer::Choice);
        let mut vt = Vt::new(60, 8).unwrap();
        vt.feed(b"\x1b[2J\x1b[H$ ls\r\nsrc\r\n$ ");
        assert_eq!(composer(&vt).unwrap(), Composer::Absent);
    }
}
