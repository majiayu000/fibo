//! What a step asks the user, cut for a card: the question in one line, what to know before
//! answering it, and the answers that take one click. A question is written with
//! `fibo step set --ask`, as one paragraph that often carries a whole draft.
use crate::model::{StepMark, TaskStep};

/// More answers than this are a list to read, not buttons.
pub const WAYS_LIMIT: usize = 4;
pub const WAY_CHARS: usize = 16;
/// A question this short (「准不准？」) says nothing without the sentence before it.
const BARE: usize = 9;

fn sentences(text: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut from = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let next = chars.peek().map(|(_, c)| *c);
        let ends = match c {
            '。' | '？' | '！' | '\n' | '；' => true,
            // `1.5` and `fibo.page` are not two sentences.
            '?' | '!' | '.' => next.is_none_or(char::is_whitespace),
            _ => false,
        };
        // A closing quote belongs to what it closes.
        let quoted = matches!(next, Some('」' | '”' | '）' | '"'));
        if ends && !quoted {
            let to = i + c.len_utf8();
            out.push(&text[from..to]);
            from = to;
        }
    }
    out.push(&text[from..]);
    out.retain(|s| !s.trim().is_empty());
    out
}
fn asks(sentence: &str) -> bool {
    sentence.trim_end().ends_with(['？', '?'])
}

/// The question, and everything else in the order it was written.
pub fn parts(text: &str) -> (String, String) {
    let all = sentences(text.trim());
    let Some(first) = all.first() else {
        return Default::default();
    };
    let at = all.iter().position(|s| asks(s)).unwrap_or(0);
    let bare = at > 0 && all[at].trim().chars().count() < BARE;
    let from = if bare { at - 1 } else { at };
    let head = match at {
        0 => first.trim().to_owned(),
        _ => all[from..=at].concat().trim().to_owned(),
    };
    let rest = (all[..from].iter().chain(&all[at + 1..])).copied();
    (head, rest.collect::<String>().trim().to_owned())
}

/// Answers a yes-or-no question already names, for one written without `--way`.
const NAMED: [(&str, [&str; 2]); 8] = [
    (not_ui!("准不准"), [not_ui!("准"), not_ui!("不准")]),
    (not_ui!("准吗"), [not_ui!("准"), not_ui!("不准")]),
    (not_ui!("行不行"), [not_ui!("行"), not_ui!("不行")]),
    (not_ui!("行吗"), [not_ui!("行"), not_ui!("不行")]),
    (not_ui!("可以吗"), [not_ui!("可以"), not_ui!("不可以")]),
    (not_ui!("同意吗"), [not_ui!("同意"), not_ui!("不同意")]),
    (not_ui!("要不要"), [not_ui!("要"), not_ui!("不要")]),
    (not_ui!("合不合"), [not_ui!("合"), not_ui!("先不合")]),
];

impl TaskStep {
    /// The answers its question offers; none when it can only be answered in words.
    pub fn answers(&self) -> Vec<String> {
        let StepMark::Asks(text) = &self.mark else {
            return vec![];
        };
        if !self.ways.is_empty() {
            return self.ways.clone();
        }
        let question = parts(text).0;
        // 「要不要先问他准不准」 names two; nobody can say which one the buttons would answer.
        let mut found = NAMED.iter().filter(|(words, _)| question.contains(words));
        match (found.next(), found.next()) {
            (Some((_, answers)), None) => answers.map(str::to_owned).to_vec(),
            _ => vec![],
        }
    }
}

/// The answers written with a question: short, different, and few enough for one row.
pub(crate) fn checked(ways: Vec<String>, mark: &StepMark) -> Result<Vec<String>, String> {
    let ways: Vec<String> = ways.iter().map(|w| w.trim().to_owned()).collect();
    if ways.is_empty() {
        return Ok(ways);
    }
    if !matches!(mark, StepMark::Asks(_)) {
        return Err(t!("--way 要和 --ask 一起写").into());
    }
    if ways.len() > WAYS_LIMIT {
        return Err(t!("最多给 {limit} 个选项", limit = WAYS_LIMIT));
    }
    for (i, way) in ways.iter().enumerate() {
        if way.is_empty() || way.chars().count() > WAY_CHARS || way.contains('\n') {
            return Err(t!(
                "选项要写成不超过 {limit} 个字的一句回答：{way}",
                limit = WAY_CHARS,
                way
            ));
        }
        if ways[..i].contains(way) {
            return Err(t!("选项重复了：{way}", way));
        }
    }
    Ok(ways)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str) -> (String, String) {
        parts(text)
    }
    fn pair(head: &str, rest: &str) -> (String, String) {
        (head.into(), rest.into())
    }

    #[test]
    fn the_question_is_the_title_wherever_it_stands() {
        assert_eq!(
            cut("准不准发群里？全文：下载按钮还没有，说明先上了。建议不等二期。"),
            pair(
                "准不准发群里？",
                "全文：下载按钮还没有，说明先上了。建议不等二期。"
            )
        );
        assert_eq!(
            cut("今天封版，发生产会重启。今天发，还是等上线后？它建议再等等。"),
            pair(
                "今天发，还是等上线后？",
                "今天封版，发生产会重启。它建议再等等。"
            )
        );
        // Too short to mean anything alone.
        assert_eq!(
            cut("证据齐了。问三句要花最多 30 积分。准不准？"),
            pair("问三句要花最多 30 积分。准不准？", "证据齐了。")
        );
        // Nothing in it is a question: the first sentence says what it is about.
        assert_eq!(
            cut("等你找运维要凭证。拿到后告诉我。"),
            pair("等你找运维要凭证。", "拿到后告诉我。")
        );
        assert_eq!(cut("  "), pair("", ""));
    }

    #[test]
    fn a_dot_inside_a_number_or_an_address_ends_nothing() {
        assert_eq!(
            cut("Ship v1.5 on fibo.page today? It restarts the host."),
            pair("Ship v1.5 on fibo.page today?", "It restarts the host.")
        );
        assert_eq!(
            cut("他问「好了吗？」要回吗？").0,
            "他问「好了吗？」要回吗？"
        );
    }

    fn asking(text: &str, ways: &[&str]) -> TaskStep {
        TaskStep {
            name: "s".into(),
            by: None,
            after: vec![],
            mark: StepMark::Asks(text.into()),
            ways: ways.iter().map(|w| (*w).to_owned()).collect(),
            from: None,
            at: 1,
        }
    }

    #[test]
    fn a_yes_or_no_question_has_its_two_answers_and_written_ones_win() {
        assert_eq!(asking("发到群里，准不准？", &[]).answers(), ["准", "不准"]);
        assert_eq!(
            asking("发到群里，准不准？", &["今晚发", "周一发"]).answers(),
            ["今晚发", "周一发"]
        );
        assert!(asking("找谁改？", &[]).answers().is_empty());
        // The words are in what to know, not in what is asked.
        assert!(asking("找谁改？他说行吗。", &[]).answers().is_empty());
        assert!(asking("要不要先问他准不准？", &[]).answers().is_empty());
    }

    #[test]
    fn written_answers_are_few_short_and_different() {
        let asks = StepMark::Asks("？".into());
        let some = |ways: &[&str], mark| checked(ways.iter().map(|w| (*w).into()).collect(), mark);
        assert_eq!(some(&[" 准 ", "不准"], &asks).unwrap(), ["准", "不准"]);
        assert!(some(&["准"], &StepMark::Open).is_err());
        assert!(some(&["准", "准"], &asks).is_err());
        assert!(some(&["", "准"], &asks).is_err());
        assert!(some(&["a", "b", "c", "d", "e"], &asks).is_err());
        assert!(some(&["这一句回答写得太长了放不进一个按钮里"], &asks).is_err());
        assert!(some(&[], &StepMark::Open).unwrap().is_empty());
    }
}
