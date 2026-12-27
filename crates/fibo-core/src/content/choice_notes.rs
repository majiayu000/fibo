//! What an Agent wrote under each option of its question, beside `Content::choices`.
//! They carry the labels they explain: `choices` is cleared and replaced in many places, and
//! notes whose labels are no longer the ones on offer say nothing.
use super::{Content, short};
use serde::{Deserialize, Serialize};

/// One option's words, long enough to tell it from the others. A card shows nine options,
/// so all of them together stay under 4k characters.
const NOTE_CHARS: usize = 400;
const MOST: usize = 9;

/// Behind a pointer: the host keeps a `Content` for every session it ever read, and next to
/// none of them has any (`a_card_keeps_to_its_allocation`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChoiceNotes(Option<Box<Notes>>);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Notes {
    of: Vec<String>,
    notes: Vec<String>,
}

impl ChoiceNotes {
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }
}

impl Content {
    /// `notes` are parallel to the labels in `choices` as they stand now.
    pub fn explain_choices(&mut self, notes: Vec<String>) {
        self.choice_notes = if notes.iter().all(|n| n.trim().is_empty()) {
            ChoiceNotes::default()
        } else {
            ChoiceNotes(Some(Box::new(Notes {
                of: self.choices.clone(),
                notes: (notes.iter().take(MOST))
                    .map(|n| short(n.trim(), NOTE_CHARS))
                    .collect(),
            })))
        };
    }

    /// One entry per option shown, empty where it has none; nothing at all when no option
    /// on offer has any.
    pub fn notes_for_choices(&self) -> &[String] {
        match &self.choice_notes.0 {
            Some(n) if !self.choices.is_empty() && n.of == self.choices => &n.notes,
            _ => &[],
        }
    }

    /// The question in a logged `【header】prompt（A / B）`. A hook may omit the list.
    pub fn choice_prompt(&self) -> &str {
        let suffix = format!(not_ui!("（{}）"), self.choices.join(" / "));
        let title = self.waiting.strip_suffix(&suffix).unwrap_or(&self.waiting);
        let header = title.strip_prefix('【').and_then(|s| s.split_once('】'));
        header.map_or(title, |(_, prompt)| prompt)
    }

    /// The menu on screen replaces what the log said. The log's notes stay only while it is
    /// the same question: another one may offer the same 是 and 否.
    pub fn show_choices(&mut self, title: &str, labels: Vec<String>) {
        let bare = |s: &str| s.split_whitespace().collect::<String>();
        if !self.choice_notes.is_empty()
            && (self.choices != labels || bare(self.choice_prompt()) != bare(title))
        {
            self.choice_notes = ChoiceNotes::default();
        }
        self.waiting = title.to_owned();
        self.choices = labels;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked() -> Content {
        let mut c = Content {
            waiting: "【合并】现在合并吗？（是 / 否）".into(),
            choices: vec!["是".into(), "否".into()],
            ..Default::default()
        };
        c.explain_choices(vec!["直接进主分支".into(), String::new()]);
        c
    }

    #[test]
    fn notes_leave_with_the_question_they_explain() {
        let c = asked();
        assert_eq!(c.notes_for_choices(), ["直接进主分支", ""]);
        // Cleared or replaced anywhere, without that place knowing of notes.
        let mut gone = c.clone();
        gone.choices.clear();
        assert!(gone.notes_for_choices().is_empty());
        gone.choices = vec!["A".into(), "B".into()];
        assert!(gone.notes_for_choices().is_empty());
        // The screen shows the same question, wrapped, then another with the same answers.
        let labels = c.choices.clone();
        let mut same = c.clone();
        same.show_choices("现在 合并吗？", labels.clone());
        assert_eq!(same.notes_for_choices().len(), 2);
        // The first observed screen can already be a different, shorter question.
        for title in ["删掉分支吗？", "合并吗？"] {
            let mut next = c.clone();
            next.show_choices(title, labels.clone());
            assert!(next.notes_for_choices().is_empty(), "{title}");
        }
    }

    #[test]
    fn stored_rows_keep_their_notes_and_older_rows_have_none() {
        let mut row = serde_json::to_value(asked()).unwrap();
        // The shape builds since 2026-12-24 store.
        assert_eq!(
            row["choice_notes"],
            serde_json::json!({ "of": ["是", "否"], "notes": ["直接进主分支", ""] })
        );
        let back: Content = serde_json::from_value(row.clone()).unwrap();
        assert_eq!(back.notes_for_choices(), ["直接进主分支", ""]);
        row.as_object_mut().unwrap().remove("choice_notes");
        let old: Content = serde_json::from_value(row).unwrap();
        assert_eq!(old.choices.len(), 2);
        assert!(old.notes_for_choices().is_empty());
    }

    /// macOS hands out 1280 bytes, then 1536. Two lists kept inline took every card over the
    /// edge: 1.7 MiB more for 7000 sessions, all but a few with nothing in them. A field few
    /// sessions fill goes behind a pointer, as `ChoiceNotes` does.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_card_keeps_to_its_allocation() {
        let counts = 2 * size_of::<usize>(); // An Arc's own, in front of the card.
        let card = counts + size_of::<Content>();
        assert!(card <= 1280, "a card takes {card} bytes");
    }

    #[test]
    fn a_long_note_is_kept_readable_and_bounded() {
        let mut c = Content {
            choices: (0..20).map(|n| n.to_string()).collect(),
            ..Default::default()
        };
        c.explain_choices(vec!["长".repeat(5000); 20]);
        let notes = c.notes_for_choices();
        assert_eq!(notes.len(), 9);
        assert!(
            notes
                .iter()
                .all(|n| (300..=401).contains(&n.chars().count()))
        );
    }
}
