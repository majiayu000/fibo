//! Meaning colors for everything that is not a session: a form error, a used-up quota,
//! the host link, a phone's connection, a plugin's line. They never borrow a session
//! status color, so recoloring 在跑 or 等你回答 leaves them alone (Keepline repo,
//! specs/status-model).
use super::theme::{Theme, hsla, tone_of};
use gpui::Hsla;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Fine: connected, within limits, succeeded.
    Ok = 0,
    /// Worth a look: near a limit, missing something optional.
    Warn = 1,
    /// Failed or blocked.
    Danger = 2,
}
impl Tone {
    pub const ALL: [Self; 3] = [Self::Ok, Self::Warn, Self::Danger];
    pub fn key(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Danger => "danger",
        }
    }
    /// The raw hue, for drawings that are not text or chrome (a preview's window buttons).
    pub fn hue(self) -> u32 {
        super::status_colors::tone(self)
    }
    /// Dot, ink and wash, by the same formula as the status colors.
    pub fn colors(self) -> (Hsla, Hsla, Hsla) {
        let (dot, ink, wash) = tone_of(self.hue(), Theme::palette());
        (hsla(dot), hsla(ink), hsla(wash))
    }
    pub fn dot(self) -> Hsla {
        self.colors().0
    }
    /// Text in this tone, readable on the pane.
    pub fn ink(self) -> Hsla {
        self.colors().1
    }
    pub fn wash(self) -> Hsla {
        self.colors().2
    }
}

#[cfg(test)]
mod tests {
    use crate::ui::theme::Status;
    use std::path::{Path, PathBuf};

    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    /// Product code before an inline test module; out-of-line test declarations
    /// leave the following product code visible (same rule as the core guards).
    fn product_code() -> Vec<(String, String)> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![];
        sources(&root, &mut files);
        files
            .into_iter()
            .filter_map(|path| {
                let name = path.strip_prefix(&root).unwrap().display().to_string();
                let test_only = name.ends_with("tests.rs")
                    || name.ends_with("_evidence.rs")
                    || ["harness", "workbench/visual"]
                        .iter()
                        .any(|m| name == format!("{m}.rs") || name.starts_with(&format!("{m}/")));
                if test_only {
                    return None;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let code = product_prefix(&text).to_owned();
                Some((name, code))
            })
            .collect()
    }

    /// An out-of-line test module does not hide the product code after it. Inline test
    /// modules are at the end of their file, as in the i18n scanner.
    fn product_prefix(text: &str) -> &str {
        let mut from = 0;
        while let Some(i) = text[from..].find("#[cfg(test)]") {
            let at = from + i;
            let rest = text[at + 12..].trim_start();
            let inline = rest
                .strip_prefix("mod ")
                .and_then(|r| r.find(['{', ';']).map(|j| r.as_bytes()[j] == b'{'))
                .unwrap_or(false);
            if inline {
                return &text[..at];
            }
            from = at + 12;
        }
        text
    }

    /// One judgment (Keepline repo, specs/status-model): what a session is doing is
    /// decided in `fibo_core::status`, so no view reads the turn and decides for itself.
    #[test]
    fn views_never_judge_a_turn_themselves() {
        for (name, code) in product_code() {
            assert!(
                !code.contains("Turn::"),
                "{name} reads a Turn; ask status_of / session_status instead"
            );
        }
    }

    /// Status colors are for sessions. A file outside this list that wants "fine",
    /// "careful" or "failed" takes a Tone; one that draws a session's state takes it
    /// from that session, not from a named status.
    #[test]
    fn named_status_colors_stay_where_sessions_are_drawn() {
        const DRAWS_SESSIONS: [&str; 13] = [
            // A step's mark on 总管's page: its session at work, or asking you.
            "workbench/overview/manager.rs",
            // A session's subagents under its sidebar row: each one an agent at work.
            "workbench/sidebar_subagents.rs",
            // Column icons, the 在跑 sweep and 做完了 marks on the board.
            "workbench/board.rs",
            // The 做完了 mark on a session's card there.
            "workbench/board/card.rs",
            // The same marks on another machine's cards there.
            "workbench/board/remote.rs",
            // The 很久没动 age chart.
            "workbench/overview/card.rs",
            // A deferred step in the cleanup walk.
            "workbench/cleanup.rs",
            // 「N 工作中」「N 等你」 counts.
            "workbench/statusbar.rs",
            // The sidebar's 很久没动 summary row.
            "workbench/sidebar.rs",
            // The count of what needs you on a space's or a machine's chip.
            "workbench/sidebar_spaces.rs",
            "workbench/sidebar_machine_views.rs",
            "ui/theme.rs",
            "ui/status_colors.rs",
        ];
        let named: Vec<String> = Status::ALL
            .iter()
            .flat_map(|s| {
                let v = format!("Status::{s:?}");
                [
                    format!("{v}.colors()"),
                    format!("{v}.hue()"),
                    format!("dot({v})"),
                    format!("glyph({v})"),
                ]
            })
            .collect();
        for (name, code) in product_code() {
            if DRAWS_SESSIONS.contains(&name.as_str()) {
                continue;
            }
            for n in &named {
                assert!(!code.contains(n.as_str()), "{name} borrows {n}; use a Tone");
            }
        }
    }
}
