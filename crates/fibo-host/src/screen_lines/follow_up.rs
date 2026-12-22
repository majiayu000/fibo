//! Codex's live follow-up. The preview bullets in scrollback are never controls.
//! A paste moves focus to Other without a digit. Read that field back before Enter.
use crate::agents::menus::Action;
use crate::screen_rules::{option, Hit};

pub(super) const HEADER: &str = "• Queued follow-up inputs";

pub(super) fn count(line: &str) -> Option<usize> {
    let line = match line.split_once(" · ") {
        Some((title, timer)) => {
            timer.strip_suffix('s')?.parse::<u32>().ok()?;
            title
        }
        None => line,
    };
    let (count, noun) = line.strip_prefix("? ")?.split_once(' ')?;
    match (count.parse().ok()?, noun) {
        (1, "question") => Some(1),
        (n @ 2.., "questions") => Some(n),
        _ => None,
    }
}

// Each hint can wrap onto its own row. Even a clipped menu consumes Enter.
pub(super) fn footer(tail: &str) -> Option<(&str, String)> {
    let (body, hints) = tail.rsplit_once("enter submit")?;
    let words: Vec<_> = hints.split_whitespace().collect();
    let ["⌃]", "skip", rest @ ..] = words.as_slice() else {
        return None;
    };
    let rest = match rest {
        ["option", _, rest @ ..] => rest,
        _ => rest,
    };
    let rest = match rest {
        ["⇧→", "main", "prompt", rest @ ..] | ["⇧→", "prev", "question", rest @ ..] => rest,
        _ => return None,
    };
    matches!(
        rest,
        [] | ["⇧←", "next", "question"] | ["⇧←", "queued", "messages"]
    )
    .then(|| (body, format!("enter submit {}", words.join(" "))))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Question {
    title: String,
    options: Vec<String>,
    // The cursor is absent on a plain text question.
    cursor: Option<usize>,
    field: String,
    hints: String,
}

impl Question {
    pub(crate) fn read(tail: &str) -> Option<Self> {
        let (body, hints) = footer(tail)?;
        let (prefix, panel) = body.rsplit_once(HEADER)?;
        if !prefix.rsplit('\n').next()?.trim().is_empty() || !panel.starts_with('\n') {
            return None;
        }
        let (title, answers) = panel.trim().split_once("\n\n")?;
        let title = super::logical(title).join(" ");
        if title.is_empty() || hints.contains(" skip option ") {
            return None;
        }
        // A free answer may itself be a numbered list. Only the real
        // menu cursor establishes option rows, never the user's numbers.
        let numbered = answers
            .lines()
            .any(|row| row.trim_start().starts_with("› ") && option(row.trim()).is_some());
        let mut options: Vec<String> = Vec::new();
        let mut cursor = None;
        let mut field = answers.trim().to_owned();
        if numbered {
            for row in answers.trim_end().lines() {
                // A wrapped option or a multi-line paste continues under the label.
                if row.starts_with("       ") || row.trim().is_empty() {
                    let last = options.last_mut()?;
                    last.push(' ');
                    last.push_str(row.trim());
                    continue;
                }
                let (focused, n, label) = option(row.trim())?;
                if n as usize != options.len() + 1 || label.is_empty() {
                    return None;
                }
                if focused && cursor.replace(options.len()).is_some() {
                    return None;
                }
                options.push(label.to_owned());
            }
            if cursor.is_none() || options.len() < 2 {
                return None;
            }
            field = options.pop()?;
        }
        Some(Self {
            title,
            options,
            cursor,
            field,
            hints,
        })
    }

    fn editing(&self) -> bool {
        self.cursor.is_none_or(|c| c == self.options.len())
    }

    pub(crate) fn empty(&self) -> bool {
        self.field
            == if self.options.is_empty() {
                "Type your answer"
            } else {
                "Other"
            }
    }

    pub(crate) fn hit(self, rule: usize) -> Hit {
        let action = if self.empty() {
            Action::Choices(if self.editing() {
                vec![]
            } else {
                self.options.clone()
            })
        } else {
            Action::ViewOnly
        };
        let mut evidence = vec![self.title.clone()];
        for (i, label) in self.options.iter().chain([&self.field]).enumerate() {
            if self.cursor.is_none() {
                break;
            }
            let mark = if self.cursor == Some(i) { "› " } else { "" };
            evidence.push(format!("{mark}{}. {label}", i + 1));
        }
        evidence.push(self.hints);
        Hit {
            rule,
            question: self.title,
            evidence,
            action: Some(action),
        }
    }

    pub(crate) fn echoed(&self, before: &Self, text: &str) -> bool {
        // User line breaks and terminal soft wrapping both appear as rows.
        let compact = |s: &str| s.split_whitespace().collect::<String>();
        self.editing()
            && self.title == before.title
            && self.options == before.options
            && self.hints == before.hints
            && self != before
            && compact(&self.field) == compact(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(body: &str) -> String {
        format!("{HEADER}\n\n  2 of 3\n  Compare?\n\n{body}\n\n  enter submit   ⌃] skip\n  ⇧→ prev question   ⇧← next question")
    }

    #[test]
    fn answers_that_look_like_options_remain_text() {
        let text = "1. red\n2. blue";
        for (empty, edited) in [
            ("  Type your answer", "  1. red\n  2. blue"),
            (
                "  › 1. Red\n    2. Other",
                "    1. Red\n  › 2. 1. red\n       2. blue",
            ),
        ] {
            let before = Question::read(&panel(empty)).unwrap();
            let after = Question::read(&panel(edited)).unwrap();
            assert!(before.empty());
            assert!(after.echoed(&before, text));
            assert!(!after.echoed(&before, "1. blue"));
            assert_eq!(after.hit(0).action, Some(Action::ViewOnly));
        }
    }

    #[test]
    fn only_complete_live_questions_offer_actions() {
        let body = panel("  › 1. Red\n    2. Other");
        let before = Question::read(&body).unwrap();
        assert_eq!(before.options, ["Red"]);
        assert!(Question::read(&format!("log printed {body}")).is_none());
        assert!(Question::read(&format!("{body}\n› another prompt")).is_none());
        assert!(Question::read(&body.replace("2. Other", "3. Other")).is_none());
        let other = panel("    1. Red\n  › 2. both");
        for changed in ["Compare?", "Red", "2 of 3", "prev question"] {
            assert!(!Question::read(&other.replace(changed, "changed"))
                .is_some_and(|q| q.echoed(&before, "both")));
        }
        assert_eq!(count("? 1 question · 7s"), Some(1));
        assert_eq!(count("? 2 questions · 7s"), Some(2));
        assert_eq!(count("? 0 questions"), None);
        assert_eq!(count("? 2 question"), None);
    }
}
