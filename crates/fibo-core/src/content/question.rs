//! Whether a finished reply ends by asking the user for a word. Read from the reply itself,
//! so it only orders 逐个验收 and marks a card: it is never a state.
use super::{Content, Turn, short};
use regex::Regex;
use std::sync::LazyLock;

/// What a card keeps of a reply (`last_reply`); a longer one ends in `…`.
const KEPT: usize = 1400;
const SHOWN: usize = 240;
/// Paragraphs from the end that may hold the question; items of a list after it (the
/// choices) do not count.
const CLOSING: usize = 4;

/// Links and code carry question marks that ask nothing.
static QUOTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`[^`]*`|\]\([^)]*\)|https?://\S+").unwrap());
static ASKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        not_ui!(r"(?i)[?？]|要不要|需要我|要我(?:现在|继续|先|来|把)|你(?:来定|来选|决定|拍板)|你定(?:[。.，,:：]|$)"),
        not_ui!(r"|(?:等|请)你?(?:确认|决定|批准|同意|选择|点头|回复|一句话)|说一声|回(?:我)?一句"),
        r"|\blet me know\b|\bwant me to\b|\bshould i\b|\bshall i\b|\bwould you like\b|\byour call\b",
    ))
    .unwrap()
});
static ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(not_ui!(r"^(?:[-*•]|\d+[.、)）])\s")).unwrap());

/// The line near the end of `reply` that asks the user something.
pub fn closing_question(reply: &str) -> Option<String> {
    let mut fenced = false;
    let mut lines = Vec::new();
    for line in reply.lines().map(str::trim) {
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced && !line.is_empty() && !line.starts_with(['>', '|', '#']) {
            lines.push(line);
        }
    }
    let mut passed = 0;
    for line in lines.into_iter().rev() {
        if ASKS.is_match(&QUOTED.replace_all(line, "")) {
            return Some(short(line, SHOWN));
        }
        passed += usize::from(!ITEM.is_match(line));
        if passed == CLOSING {
            break;
        }
    }
    None
}

impl Content {
    /// Keep what a card's excerpt would cut off the end of a long reply.
    pub fn remember_question(&mut self, reply: &str) {
        self.long_reply_question = (reply.chars().count() > KEPT)
            .then(|| closing_question(reply))
            .flatten()
            .unwrap_or_default();
    }

    /// The question the finished turn's reply ends with. A long reply read before this was
    /// kept has only its beginning here, which says nothing about its end.
    pub fn asks_back(&self) -> Option<String> {
        if self.turn != Turn::Completed || self.progress_at.is_some() {
            return None;
        }
        if !self.long_reply_question.is_empty() {
            return Some(self.long_reply_question.clone());
        }
        (self.last_reply.chars().count() <= KEPT)
            .then(|| closing_question(&self.last_reply))
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_that_waits_for_a_word_is_told_from_a_report() {
        for asks in [
            "改好了，测试通过。\n\n要我现在合并吗？",
            "两种做法：\n\n先做哪个？\n\n1. 改队列\n2. 改输入框\n3. 都做",
            "分支已推送。等你确认后再部署。",
            "Tests pass. Let me know if I should merge.",
            "写好了草稿。\n\n要不要发，你定。\n\n已验：渲染。\n\n没验：真机。",
        ] {
            assert!(closing_question(asks).is_some(), "{asks}");
        }
        for reports in [
            "已修复，测试全部通过。",
            "见 [记录](https://example.com/a?page=2)，已合并。",
            "加了 `a ? b : c`。\n\n```\nwhat?\n```",
            "### 为什么会这样？\n\n旧缓存没清。已修复。",
            "要不要改？\n\n我先查了。\n\n不用改。\n\n原因写在记录里。\n\n已归档。",
        ] {
            assert_eq!(closing_question(reports), None, "{reports}");
        }
    }

    #[test]
    fn a_long_reply_keeps_the_question_its_excerpt_cuts_off() {
        let reply = format!("{}\n\n要我继续吗？", "查到的情况。".repeat(400));
        let mut card = Content {
            turn: Turn::Completed,
            last_reply: short(&reply, KEPT),
            ..Default::default()
        };
        assert_eq!(
            card.asks_back(),
            None,
            "a card read before the question was kept"
        );
        card.remember_question(&reply);
        assert_eq!(card.asks_back().as_deref(), Some("要我继续吗？"));
        // The next, short reply asks nothing: the old question goes.
        card.last_reply = "做完了。".into();
        card.remember_question("做完了。");
        assert_eq!(card.asks_back(), None);
        // While the next turn runs nothing asks.
        card.last_reply = "要我继续吗？".into();
        assert!(card.asks_back().is_some());
        card.turn = Turn::Running;
        assert_eq!(card.asks_back(), None);
    }
}
