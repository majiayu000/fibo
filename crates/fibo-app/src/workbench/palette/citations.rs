//! Preserve the URL as the message recorded it. A branch or tag is a moving reference.
#[derive(Clone)]
pub(super) struct Citation {
    pub(super) url: String,
    pub(super) commit: Option<String>,
}

pub(super) fn recorded_citations(text: &str) -> Vec<Citation> {
    let mut hits: Vec<Citation> = Vec::new();
    for (at, _) in text.match_indices("https://") {
        let end = text[at..].find(|ch: char| {
            ch.is_whitespace()
                || matches!(ch, ')' | ']' | '"' | '\'' | '<' | '>' | '`' | '，' | '。')
        });
        let url = &text[at..end.map_or(text.len(), |n| at + n)];
        let url = url.trim_end_matches(['.', ',', ';']);
        if url.len() <= "https://".len() || hits.iter().any(|hit| hit.url == url) {
            continue;
        }
        let commit = url.strip_prefix("https://github.com/").and_then(|rest| {
            let mut parts = rest.split('/');
            parts.next()?;
            parts.next()?;
            if parts.next()? != "blob" {
                return None;
            }
            let hash = parts.next()?;
            let path = parts.next()?;
            (!path.is_empty() && hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| hash.to_owned())
        });
        hits.push(Citation {
            url: url.to_owned(),
            commit,
        });
        if hits.len() == 12 {
            break;
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_references_keep_immutable_links_and_do_not_pin_branch_links() {
        let pin = "6e614d2ce4a63507b3020ac92b9c1a279b4056b7";
        let pinned = format!("https://github.com/o/r/blob/{pin}/docs/plan.md#L19");
        let heads = "https://github.com/o/r/blob/main/docs/plan.md";
        let citations = recorded_citations(&format!("[原始方案]({pinned}) 和 <{heads}>。{pinned}"));
        assert_eq!(citations.len(), 2);
        assert_eq!(citations[0].url, pinned);
        assert_eq!(citations[0].commit.as_deref(), Some(pin));
        assert_eq!(citations[1].url, heads);
        assert_eq!(citations[1].commit, None);
    }
}
