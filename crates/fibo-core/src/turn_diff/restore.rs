//! Authorizing a write needs more than the lines the viewer happens to know.
//! Replay every edit against a *complete* candidate original and require byte
//! equality with the whole disk file, including the parts outside the hunks.
use super::{Edit, RawHunk, hunk_header};

#[derive(Debug, PartialEq, Eq)]
pub enum Restore<'a> {
    Replace(&'a str),
    Trash,
    Unchanged,
}

/// None means the log or its proposed baseline cannot account for the current file.
/// The only evidence for removing a file is a logged creation with its full content.
pub fn reverse<'a>(
    original: Option<&'a str>,
    edits: &[Edit],
    current: &str,
) -> Option<Restore<'a>> {
    let (initial, patches) = match (original, edits) {
        (None, [Edit::Created(text), rest @ ..]) => (text.as_str(), rest),
        (Some(text), [Edit::Patched(_), ..]) => (text, edits),
        _ => return None,
    };
    if initial.contains('\0') || current.contains('\0') {
        return None;
    }
    if patches.is_empty() {
        return (initial == current).then_some(Restore::Trash);
    }

    // The display parser may suppress line-ending markers. For writes we require
    // a single convention, preserved unchanged through the edit sequence.
    let ending = if initial.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    if initial
        .split_inclusive('\n')
        .any(|s| s.strip_suffix(ending).unwrap_or(s).contains(['\r', '\n']))
    {
        return None;
    }
    let mut lines: Vec<_> = initial.lines().collect();
    for edit in patches {
        let Edit::Patched(hunks) = edit else {
            return None;
        };
        let mut after = Vec::new();
        let mut cursor = 0;
        for h in hunks {
            let before = h.lines.iter().any(|s| !s.starts_with('+'));
            let next = h.lines.iter().any(|s| !s.starts_with('-'));
            let old = h.old_start.checked_sub(usize::from(before))?;
            let new = h.new_start.checked_sub(usize::from(next))?;
            after.extend_from_slice(lines.get(cursor..old)?);
            if h.lines.is_empty() || after.len() != new {
                return None;
            }
            cursor = old;
            for signed in &h.lines {
                let body = signed.get(1..)?;
                if !matches!(signed.as_bytes().first(), Some(b' ' | b'-' | b'+'))
                    || body.contains(['\n', '\r', '\0'])
                {
                    return None;
                }
                if !signed.starts_with('+') {
                    if *lines.get(cursor)? != body {
                        return None;
                    }
                    cursor += 1;
                }
                if !signed.starts_with('-') {
                    after.push(body);
                }
            }
        }
        after.extend_from_slice(lines.get(cursor..)?);
        lines = after;
    }
    let mut expected = lines.join(ending);
    if !lines.is_empty() && (initial.is_empty() || initial.ends_with('\n')) {
        expected.push_str(ending);
    }
    if current != expected {
        return None;
    }
    Some(match original {
        None => Restore::Trash,
        Some(s) if s == current => Restore::Unchanged,
        Some(s) => Restore::Replace(s),
    })
}

/// A malformed or shortened diff is fine to display but must never drive a write.
/// Require complete hunk bodies, exact counts, and no unsupported trailing data.
pub fn checked_patch(text: &str) -> Option<Vec<RawHunk>> {
    let mut input = text.lines().peekable();
    if input.peek()?.starts_with("--- ") {
        input.next();
        input.next()?.strip_prefix("+++ ")?;
    }
    let mut hunks = Vec::new();
    while let Some(header) = input.next() {
        let (old_start, mut old, new_start, mut new) = hunk_header(header)?;
        let mut lines = Vec::new();
        while old > 0 || new > 0 {
            let line = input.next()?;
            match line.as_bytes().first() {
                Some(b'-') => old = old.checked_sub(1)?,
                Some(b'+') => new = new.checked_sub(1)?,
                Some(b' ') => {
                    old = old.checked_sub(1)?;
                    new = new.checked_sub(1)?;
                }
                _ => return None,
            }
            lines.push(line.to_owned());
        }
        if lines.is_empty() {
            return None;
        }
        hunks.push(RawHunk {
            old_start,
            new_start,
            lines,
        });
    }
    (!hunks.is_empty()).then_some(hunks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(diff: &str) -> Edit {
        Edit::Patched(checked_patch(diff).unwrap())
    }

    #[test]
    fn only_an_exact_end_state_allows_replacing_the_complete_original() {
        let original = "kept\r\na\r\nkept too\r\n";
        let edits = [
            change("@@ -2 +2 @@\n-a\n+b\n"),
            change("@@ -0,0 +1 @@\n+first\n@@ -2 +3 @@\n-b\n+c\n"),
        ];
        let current = "first\r\nkept\r\nc\r\nkept too\r\n";
        assert_eq!(
            reverse(Some(original), &edits, current),
            Some(Restore::Replace(original))
        );
        for altered in [
            "first\r\nkept\r\nc\r\nmanual\r\n",
            "first\r\nkept\r\nmanual\r\nkept too\r\n",
            "first\r\nkept\r\nc\r\nkept too",
            "first\nkept\nc\nkept too\n",
        ] {
            assert_eq!(
                reverse(Some(original), &edits, altered),
                None,
                "{altered:?}"
            );
        }
        assert_eq!(
            reverse(Some("kept\r\nx\r\nkept too\r\n"), &edits, current),
            None
        );
        assert_eq!(reverse(None, &edits, current), None);
    }

    #[test]
    fn only_a_whole_creation_can_be_trashed() {
        let made = [
            Edit::Created("a\nb\n".into()),
            change("@@ -2 +2,0 @@\n-b\n"),
        ];
        assert_eq!(reverse(None, &made, "a\n"), None, "wrong deletion position");
        let made = [
            Edit::Created("a\nb\n".into()),
            change("@@ -2 +1,0 @@\n-b\n"),
        ];
        assert_eq!(reverse(None, &made, "a\n"), Some(Restore::Trash));
        assert_eq!(reverse(None, &made, "a\nextra\n"), None);
        assert_eq!(reverse(Some(""), &made, "a\n"), None);
        assert_eq!(reverse(None, &made[..1], "a\nb"), None);
        assert_eq!(reverse(None, &made[..1], "a\nb\n"), Some(Restore::Trash));
        let undone = [
            change("@@ -1 +1 @@\n-a\n+b\n"),
            change("@@ -1 +1 @@\n-b\n+a\n"),
        ];
        assert_eq!(reverse(Some("a"), &undone, "a"), Some(Restore::Unchanged));
    }

    #[test]
    fn shortened_malformed_and_ambiguous_records_cannot_authorize_writes() {
        assert_eq!(
            checked_patch("--- a\n+++ b\n@@ -1,2 +1 @@\n same\n-old\n"),
            Some(vec![RawHunk {
                old_start: 1,
                new_start: 1,
                lines: vec![" same".into(), "-old".into()]
            }])
        );
        for invalid in [
            "",
            "@@ -1 +1 @@\n-old\n",
            "@@ -1 +1 @@\n-old\n-old2\n+new\n",
            "@@ -1 +1 @@\n?a\n",
            "@@ -1 +1 @@\n-a\n+b\ntruncated",
            "@@ -1 +1 @@\n-a\n+b\n\\ No newline at end of file\n",
            "@@ -1,0 +1,0 @@\n",
            "--- a\n+++ b\n",
        ] {
            assert_eq!(checked_patch(invalid), None, "{invalid:?}");
        }
        let overlap = change("@@ -1 +1 @@\n-a\n+b\n@@ -1 +2 @@\n-a\n+c\n");
        assert_eq!(reverse(Some("a"), &[overlap], "b\nc"), None);
    }
}
