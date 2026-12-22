//! What the input box of Codex or Claude Code holds, read off the screen: whether an Enter
//! sent there now would send something the user left in it. The box is the lowest row opening
//! with the Agent's prompt mark. Its own hint and a suggestion are faint; what a person typed
//! is not.
use super::claude_suggestion::{blank, cell, opening};
use fibo_core::terminal::Vt;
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
