//! Case-insensitive substring matching for saved messages and search result highlights.
use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
use std::{borrow::Cow, ops::Range};
use unicode_segmentation::UnicodeSegmentation;

const NFC: ComposingNormalizerBorrowed<'static> = ComposingNormalizerBorrowed::new_nfc();

/// A query shared across the titles and messages checked by one search.
pub struct SearchQuery {
    needle: Vec<char>,
    exact: Option<String>,
    // An ASCII query preserves the same literal matching as the Host's byte fast path.
    normalize: bool,
}

impl SearchQuery {
    pub fn new(query: &str) -> Self {
        let normalize = !query.is_ascii();
        let query = if normalize {
            NFC.normalize(query)
        } else {
            Cow::Borrowed(query)
        };
        Self {
            needle: query.chars().flat_map(char::to_lowercase).collect(),
            exact: (!query.is_empty() && query.chars().all(caseless)).then(|| query.into_owned()),
            normalize,
        }
    }

    pub fn matches(&self, text: &str) -> bool {
        self.find(&self.normalized(text)).is_some()
    }

    /// The first match's character offset, for consumers that take substrings by character.
    pub fn position(&self, text: &str) -> Option<usize> {
        let matched = match self.normalized(text) {
            Cow::Borrowed(text) => self.find(text)?,
            Cow::Owned(normalized) => {
                let found = self.find(&normalized)?;
                original_ranges(text, std::iter::once(found)).next()?
            }
        };
        Some(text[..matched.start].chars().count())
    }

    /// The decomposed spelling can need more source characters than the query.
    pub fn excerpt_match_width(&self) -> usize {
        if self.normalize {
            DecomposingNormalizerBorrowed::new_nfd()
                .normalize_iter(self.needle.iter().copied())
                .count()
        } else {
            self.needle.len()
        }
    }

    fn normalized<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if self.normalize {
            NFC.normalize(text)
        } else {
            Cow::Borrowed(text)
        }
    }

    fn find(&self, text: &str) -> Option<Range<usize>> {
        let (&first, rest) = self.needle.split_first()?;
        if let Some(exact) = &self.exact {
            return text.find(exact).map(|at| at..at + exact.len());
        }
        if caseless(first) {
            return text.match_indices(first).find_map(|(at, matched)| {
                let next = at + matched.len();
                Some(at..next + matching_prefix(rest, &text[next..])?)
            });
        }
        text.char_indices().find_map(|(at, c)| {
            // Most start positions do not match. Only scan the tail after
            // consuming the first source character's entire lowercase mapping.
            let rest = strip_lowercase(&self.needle, c)?;
            let next = at + c.len_utf8();
            Some(at..next + matching_prefix(rest, &text[next..])?)
        })
    }

    fn matches_in<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        let mut offset = 0;
        std::iter::from_fn(move || {
            let found = self.find(&text[offset..])?;
            let matched = offset + found.start..offset + found.end;
            offset = matched.end;
            Some(matched)
        })
    }
}

fn caseless(c: char) -> bool {
    !c.is_lowercase()
        && !c.is_uppercase()
        && c.to_lowercase().eq(std::iter::once(c))
        && c.to_uppercase().eq(std::iter::once(c))
}

fn strip_lowercase(mut needle: &[char], c: char) -> Option<&[char]> {
    if c.is_ascii() {
        let (&first, rest) = needle.split_first()?;
        return (c.to_ascii_lowercase() == first).then_some(rest);
    }
    for lowered in c.to_lowercase() {
        let (&first, rest) = needle.split_first()?;
        if lowered != first {
            return None;
        }
        needle = rest;
    }
    Some(needle)
}

fn matching_prefix(mut needle: &[char], text: &str) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    for (at, c) in text.char_indices() {
        needle = strip_lowercase(needle, c)?;
        if needle.is_empty() {
            return Some(at + c.len_utf8());
        }
    }
    None
}

// NFC only changes how a grapheme is encoded. When it changes the spelling,
// the whole original grapheme is the source range for its normalized characters.
fn original_ranges<'a>(
    text: &'a str,
    matches: impl Iterator<Item = Range<usize>> + 'a,
) -> impl Iterator<Item = Range<usize>> + 'a {
    let mut graphemes = text
        .grapheme_indices(true)
        .scan(0, |at, (start, original)| {
            let normalized = NFC.normalize(original);
            let span = *at..*at + normalized.len();
            *at = span.end;
            Some((span, start..start + original.len(), normalized == original))
        })
        .peekable();
    matches.map(move |range| {
        while graphemes
            .peek()
            .is_some_and(|(span, ..)| span.end <= range.start)
        {
            graphemes.next();
        }
        let (span, original, unchanged) =
            graphemes.peek().expect("normalized range starts in text");
        let start = if *unchanged {
            original.start + range.start - span.start
        } else {
            original.start
        };
        while graphemes
            .peek()
            .is_some_and(|(span, ..)| span.end < range.end)
        {
            graphemes.next();
        }
        let (span, original, unchanged) = graphemes.peek().expect("normalized range ends in text");
        let end = if *unchanged {
            original.start + range.end - span.start
        } else {
            original.end
        };
        start..end
    })
}

/// Byte ranges of every case-insensitive, non-overlapping match of `query` in `text`.
pub fn match_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    let query = SearchQuery::new(query);
    match query.normalized(text) {
        Cow::Borrowed(text) => query.matches_in(text).collect(),
        Cow::Owned(normalized) => {
            let mut out: Vec<Range<usize>> = Vec::new();
            for range in original_ranges(text, query.matches_in(&normalized)) {
                if let Some(previous) = out.last_mut()
                    && range.start < previous.end
                {
                    previous.end = previous.end.max(range.end);
                } else {
                    out.push(range);
                }
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_unicode_returns_the_original_byte_ranges() {
        for (text, query, original) in [
            (
                "前 İSTANBUL / i\u{307}stanbul",
                "İSTANBUL",
                ["İSTANBUL", "i\u{307}stanbul"],
            ),
            (
                "🙂 E\u{301}te\u{301} / Été",
                "été",
                ["E\u{301}te\u{301}", "Été"],
            ),
            ("前 É / E\u{301}", "E\u{301}", ["É", "E\u{301}"]),
            ("🙂 가 / 가", "가", ["가", "가"]),
            (
                "前 a\u{315}\u{300} / à\u{315}",
                "à\u{315}",
                ["a\u{315}\u{300}", "à\u{315}"],
            ),
        ] {
            let ranges = match_ranges(text, query);
            assert_eq!(SearchQuery::new(query).position(text), Some(2));
            assert_eq!(
                ranges
                    .into_iter()
                    .map(|range| &text[range])
                    .collect::<Vec<_>>(),
                original
            );
        }
    }

    #[test]
    fn matching_does_not_split_a_lowercase_expansion() {
        assert!(!SearchQuery::new("i").matches("İ"));
        assert!(match_ranges("İ", "\u{307}").is_empty());
        assert_eq!(SearchQuery::new("ide").position("前IDe"), Some(1));
        assert_eq!(match_ranges("Ée\u{301}", "e"), vec![2..3]);
    }
}
