//! What the input box of Codex or Claude Code holds, read off the screen: whether an Enter
//! sent there now would send something the user left in it. The box is the lowest row opening
//! with the Agent's prompt mark. Its own hint and a suggestion are faint; what a person typed
//! is not.
use super::claude_suggestion::{blank, cell, opening};
use fibo_core::agent::Agent;
use fibo_core::terminal::{
    libghostty_vt::{style::StyleColor, terminal::Mode, Terminal},
    Vt,
};
use std::io;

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
        let agent = match mark.as_str() {
            "❯" => Agent::Claude,
            "›" => Agent::Codex,
            _ => continue,
        };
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
        // A visible continuation rules out an empty box even without a known layout.
        let below = if y + 1 < rows {
            opening(t, y + 1, cols)?
        } else {
            None
        };
        let ends = below.is_none_or(|(_, first)| matches!(first.as_str(), "─" | "╰" | "━"));
        // A blank row can also separate paragraphs. Check the rest of a recognized box.
        return Ok(if ends && draft(vt, agent)?.is_none() {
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
pub(crate) fn draft(vt: &Vt, agent: Agent) -> io::Result<Option<String>> {
    Ok(box_words(vt, agent)?.filter(|words| !words.is_empty()))
}

/// A review can also answer a line-oriented program. Without an Agent box or bracketed
/// paste, a visible cursor past the start of the line after typing may be an unfinished line.
pub(crate) fn review_draft(vt: &Vt, agent: Agent, typed: bool) -> io::Result<bool> {
    if let Some(words) = box_words(vt, agent)? {
        return Ok(!words.is_empty());
    }
    let t = vt.terminal();
    Ok(typed
        && !t.mode(Mode::BRACKETED_PASTE).map_err(io::Error::other)?
        && t.is_cursor_visible().map_err(io::Error::other)?
        && t.cursor_x().map_err(io::Error::other)? != 0)
}

/// An empty string is a recognized empty box. None means no box was identified.
/// Claude Code 2.1.357 draws its box between two rules, opening with `❯`, or `!` once a line
/// runs as a shell command. Codex's opens with `›`, or `»` in ultra, and below it only an
/// indented footer follows; its own output starts in the first column.
fn box_words(vt: &Vt, agent: Agent) -> io::Result<Option<String>> {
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
            Agent::Codex if known => codex_bottom(t, y, rows)?,
            Agent::Codex => return Ok(None),
            _ => match below_rule {
                Some(end) if known && y > 0 && edge(y - 1)? => Some(end),
                _ => continue,
            },
        };
        let cursor = if agent == Agent::Codex && t.is_cursor_visible().map_err(io::Error::other)? {
            Some(t.cursor_y().map_err(io::Error::other)?)
        } else {
            None
        };
        let box_rows = y..end.unwrap_or(rows);
        let words = typed(t, box_rows.clone(), cols, end.or(cursor).unwrap_or(y))?;
        // Codex hides the cursor in a menu. A numbered list with the cursor inside
        // the box is the user's draft, even when its first line looks like an option.
        let digits = words.trim_start_matches(|c: char| c.is_ascii_digit());
        if agent == Agent::Codex
            && digits.len() < words.len()
            && digits.starts_with(". ")
            && cursor.is_none_or(|row| !box_rows.contains(&row))
        {
            return Ok(None);
        }
        // An empty line in shell mode still turns what is sent into a command.
        return Ok(match mark.as_str() {
            "!" => Some(format!("! {words}").trim_end().to_owned()),
            _ => Some(words),
        });
    }
    Ok(None)
}

/// Codex 0.180 shades the box, including blank lines, but not the footer. Compare
/// the padding at the left edge so highlighting inside a draft cannot end it.
fn codex_bottom(t: &Terminal<'static, 'static>, y: u16, rows: u16) -> io::Result<Option<u16>> {
    let Some(fill) = cell(t, 0, y)?
        .map(|c| c.background)
        .filter(|b| *b != StyleColor::None)
    else {
        return Ok(None);
    };
    let mut end = y + 1;
    while end < rows && cell(t, 0, end)?.is_some_and(|c| c.background == fill) {
        end += 1;
    }
    Ok(Some(end))
}

/// With NO_COLOR the cursor may be anywhere in a multiline draft. The footer
/// is the last block of text after a blank row below that cursor. A shaded
/// box or a Claude rule already gives the exact end (`through` is past it).
fn typed(
    t: &Terminal<'static, 'static>,
    box_rows: std::ops::Range<u16>,
    cols: u16,
    through: u16,
) -> io::Result<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut gap = false;
    let mut footer = None;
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
        // A faint footer still occupies a row. Empty space below it does not.
        let empty = line.is_empty() && !hint;
        if gap && !empty {
            footer = Some(lines.len());
        }
        gap = y > through && empty;
        lines.push(line.to_owned());
    }
    if let Some(at) = footer {
        lines.truncate(at);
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
            "\r\n\r\n  third line",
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
            // Even after typing, a recognized empty box wins over the cursor column.
            for (vt, agent) in [(claude(input), Agent::Claude), (codex(input), Agent::Codex)] {
                assert_eq!(
                    review_draft(&vt, agent, true).unwrap(),
                    words.is_some(),
                    "{input:?}"
                );
            }
            // An Agent whose box nobody measured is never read.
            assert_eq!(read(&claude(input), Agent::Grok), None);
        }
        // The menu pointer in Codex is a numbered option with no editing cursor.
        assert_eq!(
            read(&claude("1. fix"), Agent::Claude).as_deref(),
            Some("1. fix")
        );
        assert_eq!(read(&codex("\x1b[?25l1. Yes"), Agent::Codex), None);
    }

    #[test]
    fn codex_without_color_keeps_blank_lines_up_to_the_editing_cursor() {
        let mut vt = Vt::new(60, 10).unwrap();
        vt.feed(
            "›\r\n\r\n  1. first draft\r\n\r\n  rest\x1b7\r\n\r\n  GPT-6 · /tmp\x1b8".as_bytes(),
        );
        assert_eq!(
            draft(&vt, Agent::Codex).unwrap().as_deref(),
            Some("1. first draft\n\nrest")
        );
    }

    #[test]
    fn codex_without_color_keeps_paragraphs_below_the_cursor_but_not_the_footer() {
        let idle = include_str!("../../tests/fixtures/mode-screens/codex-idle.txt");
        let ultra = include_str!("../../tests/fixtures/mode-screens/codex-ultra-idle.txt");
        for (mark, footer) in [
            ("›", idle.trim_end().rsplit_once("\n\n").unwrap().1),
            ("»", ultra.trim_end().rsplit_once("\n\n").unwrap().1),
            ("›", "  GPT-6 · /work"),
            ("›", "  \x1b[2mGPT-6 · /work\x1b[22m"),
        ] {
            for (input, expected) in [
                ("", None),
                ("\n\n  third line", Some("third line")),
                ("one\n\n  two\n\n  three", Some("one\n\ntwo\n\nthree")),
            ] {
                let mut vt = Vt::new(120, 12).unwrap();
                let screen = format!("{mark} \x1b7{input}\n\n{footer}\x1b8");
                vt.feed(screen.replace('\n', "\r\n").as_bytes());
                if mark == "›" {
                    let state = if expected.is_some() {
                        Composer::Draft
                    } else {
                        Composer::Empty
                    };
                    assert_eq!(composer(&vt).unwrap(), state, "{screen:?}");
                }
                assert_eq!(
                    draft(&vt, Agent::Codex).unwrap().as_deref(),
                    expected,
                    "{screen:?}"
                );
                assert_eq!(
                    review_draft(&vt, Agent::Codex, true).unwrap(),
                    expected.is_some()
                );
            }
        }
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
        let ultra = screen("› say hi\n\n• Hi!\n\n» half a sent\x1b7\n\n  GPT-6 ultra · /tmp\x1b8");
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
