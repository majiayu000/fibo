//! The last row of Claude Code's single-choice question, where the user writes an answer of
//! their own. Measured on 2.1.357: ↓ moves one row at a time; on that row the footer says
//! `enter to submit` instead of `enter to select`, a paste lands in the row itself, wrapped
//! under its first letter, and Enter sends it as the answer. Anything laid out otherwise is
//! not read, so nothing is typed into it.

/// What the row says while nothing is written in it.
pub(crate) const PLACEHOLDER: &str = "Type something else";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OwnAnswer {
    /// Everything between the panel's rule and its first option.
    question: String,
    /// Each option with what is written under it.
    options: Vec<String>,
    cursor: usize,
    field: String,
}

/// An option starts in the fifth column; only the pointer may stand before it.
fn option(row: &str) -> Option<(bool, usize, &str)> {
    let (focused, rest) = match row.strip_prefix("  ❯ ") {
        Some(rest) => (true, rest),
        None => (false, row.strip_prefix("    ")?),
    };
    let (n, words) = rest.split_once(". ")?;
    let n = n.parse().ok().filter(|_| n.len() == 1)?;
    Some((focused, n, words.trim()))
}

impl OwnAnswer {
    pub(crate) fn read(tail: &str) -> Option<Self> {
        let rows: Vec<&str> = tail.trim_end().lines().map(str::trim_end).collect();
        let blank = rows.iter().rposition(|r| r.is_empty())?;
        let footer = rows[blank + 1..].join(" ");
        let (selects, submits) = (
            footer.contains("enter to select"),
            footer.contains("enter to submit"),
        );
        let form = ["toggle", "switch"].iter().any(|w| footer.contains(w));
        if selects == submits || form || !footer.contains("esc to cancel") {
            return None;
        }
        let rule = rows[..blank].iter().rposition(|r| r.starts_with("───"))?;
        let mut panel = rows[rule + 1..blank].iter().peekable();
        let mut question = String::new();
        while let Some(row) = panel.next_if(|r| option(r).is_none()) {
            question.push_str(row);
            question.push('\n');
        }
        let mut options: Vec<String> = Vec::new();
        let mut cursor = None;
        for row in panel {
            // Words wrap under the option's own, so a numbered line in a pasted answer
            // stands three columns to the right of a real option.
            if row.is_empty() || row.starts_with("       ") {
                let last = options.last_mut()?;
                last.push('\n');
                last.push_str(row.trim());
                continue;
            }
            let (focused, n, words) = option(row)?;
            if n != options.len() + 1 || (focused && cursor.replace(options.len()).is_some()) {
                return None;
            }
            options.push(words.to_owned());
        }
        let field = options.pop()?;
        let cursor = cursor?;
        if question.trim().is_empty() || options.len() < 2 || (cursor == options.len()) != submits {
            return None;
        }
        Some(Self {
            question,
            options,
            cursor,
            field,
        })
    }

    pub(crate) fn empty(&self) -> bool {
        self.field == PLACEHOLDER
    }

    /// The labels, without what is written under them.
    pub(crate) fn offers(&self, labels: &[String]) -> bool {
        let bare = |s: &str| s.split_whitespace().collect::<String>();
        self.options.len() == labels.len()
            && (self.options.iter().zip(labels)).all(|(o, l)| bare(o).starts_with(&bare(l)))
    }

    pub(crate) fn focused(&self) -> bool {
        self.cursor == self.options.len()
    }

    pub(crate) fn same_question(&self, other: &Self) -> bool {
        self.question == other.question && self.options == other.options
    }

    /// The same menu one row further down, its own row still untouched.
    pub(crate) fn below(&self, before: &Self) -> bool {
        self.same_question(before) && self.empty() && self.cursor == before.cursor + 1
    }

    /// `text` stands in the focused row, and nothing else does. Its line breaks and the
    /// terminal's wrapping look the same.
    pub(crate) fn echoed(&self, before: &Self, text: &str) -> bool {
        let bare = |s: &str| s.split_whitespace().collect::<String>();
        self.same_question(before) && self.focused() && bare(&self.field) == bare(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str =
        include_str!("../../tests/fixtures/screens/claude/choice-own-first-real.txt");
    const FOCUSED: &str =
        include_str!("../../tests/fixtures/screens/claude/choice-own-focused-real.txt");
    const TYPED: &str =
        include_str!("../../tests/fixtures/screens/claude/choice-own-typed-real.txt");

    #[test]
    fn the_real_menu_is_followed_to_its_own_row_and_the_echo_is_read_back() {
        let first = OwnAnswer::read(FIRST).unwrap();
        assert!(first.empty() && !first.focused());
        assert!(first.offers(&["Red".into(), "Blue".into()]));
        assert!(!first.offers(&["Red".into(), "Green".into()]));
        let own = OwnAnswer::read(FOCUSED).unwrap();
        assert!(own.empty() && own.focused() && own.same_question(&first));
        assert!(!own.below(&first), "two rows down, not one");
        let typed = OwnAnswer::read(TYPED).unwrap();
        assert!(typed.echoed(&own, "green 2. blue"));
        assert!(!typed.echoed(&own, "green"));
        assert!(!typed.empty());
    }

    #[test]
    fn a_narrow_pane_wraps_the_answer_and_the_footer() {
        let read = |s| OwnAnswer::read(s).unwrap();
        let first = read(include_str!(
            "../../tests/fixtures/screens/claude/choice-own-first-narrow-real.txt"
        ));
        let own = read(include_str!(
            "../../tests/fixtures/screens/claude/choice-own-focused-narrow-real.txt"
        ));
        let typed = read(include_str!(
            "../../tests/fixtures/screens/claude/choice-own-typed-narrow-real.txt"
        ));
        assert!(first.empty() && own.focused());
        assert!(typed.echoed(
            &own,
            "first line\nsecond 中文行 that is long enough to wrap around the row for sure"
        ));
    }

    #[test]
    fn any_other_layout_is_not_read() {
        for (from, to) in [
            ("enter to select", "enter to select · ←/→ to switch"),
            ("enter to select", "space to toggle · enter to select"),
            ("enter to select", "enter to submit"),
            ("  ❯ 1.", "    1."),
            ("    2. Blue", "    4. Blue"),
            ("    2. Blue", "  ❯ 2. Blue"),
            ("esc to cancel", ""),
        ] {
            assert_eq!(OwnAnswer::read(&FIRST.replace(from, to)), None, "{to}");
        }
        assert_eq!(OwnAnswer::read(&format!("{FIRST}\n⏺ Done.\n")), None);
        // An older or newer menu whose last row is not the one measured.
        let chat = FIRST.replace(PLACEHOLDER, "Chat about this");
        assert!(!OwnAnswer::read(&chat).unwrap().empty());
        // A pasted list never becomes options.
        let list = TYPED.replace("green 2. blue", "1. a\n       2. b");
        let own = OwnAnswer::read(FOCUSED).unwrap();
        assert!(OwnAnswer::read(&list).unwrap().echoed(&own, "1. a\n2. b"));
    }
}
