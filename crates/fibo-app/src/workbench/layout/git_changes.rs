//! Show the worktree's Git changes in the same panel as the turn's log.
use super::changes_panel::{COVERS, ChangesPanel, Source};
use super::*;
use fibo_core::turn_diff::{
    DiffLine, FileSummary, Hunk, LineKind, TurnChanges, TurnFile, parse_unified,
};
use fibo_remote::protocol::{Diff, DiffFile};

impl Workbench {
    pub(super) fn git_changes_button(
        &self,
        terminal: &str,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let id = terminal.to_owned();
        let shown = self
            .layout
            .changes
            .get(terminal)
            .is_some_and(|s| s.open && s.key.is_none());
        let button = button(
            gpui::SharedString::from(format!("git-changes-{terminal}")),
            t!("Git 改动"),
        )
        .pane_action()
        .when(shown, |d| d.bg(T::color(T::selection())))
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, window, cx| {
            this.toggle_git_changes(&id, window, cx);
        }));
        #[cfg(feature = "visual-test")]
        let button = record_test_button(button, terminal);
        button
    }

    fn toggle_git_changes(&mut self, terminal: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .layout
            .changes
            .get(terminal)
            .is_some_and(|s| s.open && s.key.is_none())
        {
            return self.close_changes(terminal, window, cx);
        }
        let Some(pane) = self.layout.panes.get(terminal).cloned() else {
            return;
        };
        let below = pane.read(cx).cursor_depth().is_some_and(|d| d < COVERS);
        let workbench = cx.entity().downgrade();
        let asked = self.store.send(Request::GitReview {
            terminal: terminal.to_owned(),
        });
        let view = cx.new(|cx| {
            let mut panel = ChangesPanel::new(
                workbench,
                terminal.to_owned(),
                Source::Git(None),
                Some(pane),
                cx,
            );
            panel.read(asked, cx);
            panel
        });
        self.show_changes(terminal, None, below, view, window, cx);
    }
}

impl ChangesPanel {
    pub(super) fn git_snapshot(&self) -> Option<&Diff> {
        match &self.source {
            Source::Git(snapshot) => snapshot.as_ref(),
            Source::Turn(_) => None,
        }
    }

    pub(super) fn git_file(&self, index: usize) -> Option<&DiffFile> {
        self.git_snapshot()?.files.get(index)
    }

    pub(super) fn source_label(&self) -> &'static str {
        match &self.source {
            Source::Turn(_) => t!("看改动"),
            Source::Git(_) => t!("未提交的改动"),
        }
    }

    pub(super) fn failure_label(&self) -> &'static str {
        match &self.source {
            Source::Turn(_) => t!("读不到这一轮的会话记录"),
            Source::Git(_) => t!("读不到 Git 改动"),
        }
    }

    pub(super) fn empty_label(&self) -> &'static str {
        match &self.source {
            Source::Turn(_) => t!("这一轮没有文件改动"),
            Source::Git(_) => t!("没有未提交的改动"),
        }
    }

    pub(super) fn footer_label(&self) -> &'static str {
        match &self.source {
            Source::Turn(_) => t!("用命令或脚本改的文件不在这里"),
            Source::Git(_) => self.source_label(),
        }
    }

    pub(super) fn detail_empty_words(
        &self,
        summary: &FileSummary,
        file: Option<&TurnFile>,
    ) -> Option<&'static str> {
        match &self.source {
            Source::Turn(_) => super::changes_rows::empty_words(summary, file),
            Source::Git(_) => file
                .filter(|f| f.hunks.is_empty())
                .map(|_| t!("没有可显示的文本差异")),
        }
    }
}

fn created(file: &DiffFile) -> bool {
    matches!(file.status.as_str(), "A" | "?")
}

pub(super) fn summaries(diff: &Diff) -> TurnChanges {
    TurnChanges {
        log: 0,
        record_digest: None,
        files: diff
            .files
            .iter()
            .map(|file| FileSummary {
                path: file.path.clone(),
                created: created(file),
                edits: 1,
                added: file.added,
                removed: file.removed,
                lines: Vec::new(),
            })
            .collect(),
    }
}

/// Git already compared HEAD and the worktree. Keep its hunk order, signs and positions.
pub(super) fn file(file: DiffFile) -> TurnFile {
    let hunks = parse_unified(&file.patch)
        .into_iter()
        .map(|raw| {
            let (mut old, mut new) = (raw.old_start.max(1) as u32, raw.new_start.max(1) as u32);
            let lines = raw
                .lines
                .into_iter()
                .map(|line| {
                    let (kind, left, right) = match line.as_bytes().first() {
                        Some(b'-') => (LineKind::Removed, old, 0),
                        Some(b'+') => (LineKind::Added, 0, new),
                        _ => (LineKind::Same, old, new),
                    };
                    old += u32::from(left > 0);
                    new += u32::from(right > 0);
                    DiffLine {
                        kind,
                        old: left,
                        new: right,
                        text: line.get(1..).unwrap_or(&line).to_owned(),
                    }
                })
                .collect();
            Hunk { lines }
        })
        .collect();
    TurnFile {
        created: created(&file),
        path: file.path,
        added: file.added,
        removed: file.removed,
        edits: 1,
        hunks,
        cut: file.truncated,
        ..Default::default()
    }
}

#[cfg(feature = "visual-test")]
thread_local! {
    static BUTTONS: std::cell::RefCell<HashMap<String, gpui::Point<gpui::Pixels>>> = Default::default();
}

#[cfg(feature = "visual-test")]
pub(super) fn record_test_button(
    button: gpui::Stateful<gpui::Div>,
    terminal: &str,
) -> gpui::Stateful<gpui::Div> {
    static RECORD: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        matches!(
            std::env::var("MOORING_REVIEW_QUEUE_EVIDENCE").as_deref(),
            Ok("git-changes" | "git-revert")
        )
    });
    button.when(*RECORD, |button| {
        let terminal = terminal.to_owned();
        button.relative().child(
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, _, _| {
                    BUTTONS.with(|buttons| buttons.borrow_mut().insert(terminal, bounds.center()));
                },
            )
            .absolute()
            .size_full(),
        )
    })
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub(in crate::workbench) fn visual_take_git_button(
        terminal: &str,
    ) -> Option<gpui::Point<gpui::Pixels>> {
        BUTTONS.with(|buttons| buttons.borrow_mut().remove(terminal))
    }

    pub(in crate::workbench) fn visual_git_location(
        &self,
        terminal: &str,
        cx: &gpui::App,
    ) -> Option<Option<String>> {
        let slot = self
            .layout
            .changes
            .get(terminal)
            .filter(|s| s.open && s.key.is_none())?;
        let panel = slot.view.read(cx);
        match &panel.load {
            super::changes_panel::Load::OutsideGit => Some(None),
            super::changes_panel::Load::Ready(_) => {
                panel.git_snapshot().map(|diff| Some(diff.cwd.clone()))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_hunks_keep_their_positions_and_authoritative_counts() {
        let rendered = file(DiffFile {
            path: "example.txt".into(),
            added: 2,
            removed: 1,
            status: "M".into(),
            patch: "@@ -3,2 +3,2 @@\n untouched\n-old\n+new\n@@ -9,0 +10 @@\n+later\n".into(),
            truncated: true,
            note: None,
        });
        let lines: Vec<_> = rendered
            .hunks
            .iter()
            .flat_map(|h| &h.lines)
            .map(|line| (line.kind, line.old, line.new, line.text.as_str()))
            .collect();
        assert_eq!(
            lines,
            [
                (LineKind::Same, 3, 3, "untouched"),
                (LineKind::Removed, 4, 0, "old"),
                (LineKind::Added, 0, 4, "new"),
                (LineKind::Added, 0, 10, "later"),
            ]
        );
        assert_eq!(
            (rendered.added, rendered.removed, rendered.cut),
            (2, 1, true)
        );
    }
}
