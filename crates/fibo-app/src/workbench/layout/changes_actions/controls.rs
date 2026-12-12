//! The action bar is also present when the last Git change was just removed.
//! The modal consumes keyboard input and requires an explicit confirmation click.
use super::*;
use crate::ui::tone::Tone;
use fibo_core::protocol::revert::Status as FileStatus;

fn status_text(status: &FileStatus) -> String {
    match status {
        FileStatus::Restore => t!("将还原"),
        FileStatus::Trash => t!("将移到废纸篓"),
        FileStatus::Conflict => t!("冲突，文件未动"),
        FileStatus::Staged => t!("有暂存改动，已跳过"),
        FileStatus::Unsupported => t!("无法安全核对，已跳过"),
        FileStatus::Unchanged => t!("内容未变"),
        FileStatus::RestoredWithWarning(note) => return t!("已还原，{note}", note),
        FileStatus::UndoneWithWarning(note) => return t!("已撤回还原，{note}", note),
        FileStatus::Restored => t!("已还原"),
        FileStatus::Trashed => t!("已移到废纸篓"),
        FileStatus::Undone => t!("已撤回还原"),
        FileStatus::Failed(reason) => return t!("未能还原（{reason}）", reason),
    }
    .to_owned()
}

fn action_button(id: &'static str, text: &'static str) -> gpui::Stateful<gpui::Div> {
    let action = button(id, text);
    #[cfg(feature = "visual-test")]
    let action = super::super::git_changes::record_test_button(action, id);
    action
}

fn small(id: &'static str, text: &'static str) -> gpui::Stateful<gpui::Div> {
    action_button(id, text)
        .h(px(T::PANE_ACTION))
        .px(px(T::S8))
        .flex_shrink_0()
}

impl ChangesPanel {
    pub(in crate::workbench::layout) fn action_bar(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if !matches!(self.load, Load::Ready(_)) {
            return None;
        }
        let git = self.git_snapshot().is_some();
        let selected = self.git_file(self.selected);
        let exclusion = self.git_exclusion();
        let flag = self.actions.reviews.at(self.selected);
        let preview = !self.actions.scope.is_empty()
            && (self.actions.key.is_some() || (selected.is_some() && exclusion.is_none()));
        if !git && !preview && self.actions.note.is_none() && self.actions.undo.is_none() {
            return None;
        }
        let note = self.actions.note.clone().unwrap_or_else(|| {
            if let Some(reason) = exclusion {
                reason.to_owned()
            } else if git {
                t!("看过标记仅保存在这台设备").to_owned()
            } else {
                t!("只还原编辑工具记录的改动").to_owned()
            }
        });
        Some(
            div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .gap(px(T::S4))
                .px(px(T::S8))
                .py(px(T::S4))
                .border_b(px(T::BORDER_WIDTH))
                .border_color(T::color(T::border()))
                .when_some(flag, |d, seen| {
                    d.child(
                        small(
                            "changes-reviewed",
                            if seen {
                                t!("✓ 看过")
                            } else {
                                t!("标为看过")
                            },
                        )
                        .when(seen, |d| d.bg(Tone::Ok.wash()).text_color(Tone::Ok.ink()))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_seen(cx))),
                    )
                })
                .child(label(note).flex_1().min_w_0().truncate())
                .when_some(self.actions.undo.clone(), |d, id| {
                    d.child(
                        small("changes-undo", t!("撤回这次还原"))
                            .text_color(T::color(T::link()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.submit(Action::Undo(id.clone()), cx)
                            })),
                    )
                })
                .when(preview, |d| {
                    d.child(
                        small(
                            "changes-preview",
                            if git {
                                t!("撤销此文件的改动…")
                            } else {
                                t!("还原这一轮…")
                            },
                        )
                        .border(px(T::BORDER_WIDTH))
                        .border_color(T::color(T::control()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(target) = this.preview() {
                                this.submit(Action::Preview(target), cx);
                            }
                        })),
                    )
                })
                .when(git, |d| {
                    d.child(
                        small("changes-refresh", t!("刷新改动"))
                            .on_click(cx.listener(|this, _, _, cx| this.read_again(cx))),
                    )
                }),
        )
    }

    pub(in crate::workbench::layout) fn action_overlay(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let dialog = self.actions.dialog.as_ref()?;
        let overlay = div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(T::surface(T::pane()))
            .p(px(T::S14))
            .flex()
            .flex_col()
            .gap(px(T::S8))
            .text_size(px(T::SMALL))
            .text_color(T::color(T::primary()));
        let (title, report, confirming) = match dialog {
            Dialog::Busy => {
                return Some(
                    overlay
                        .items_center()
                        .justify_center()
                        .child(t!("正在核对文件…")),
                );
            }
            Dialog::Error(message) => (message.clone(), None, false),
            Dialog::Preview(report) => {
                let title = if report.ticket.is_none() {
                    t!("没有可以安全还原的文件")
                } else if matches!(&self.source, Source::Git(_)) {
                    t!("撤销这个文件的未暂存改动？")
                } else {
                    t!("还原这一轮的工具改动？")
                };
                (title.to_owned(), Some(report), true)
            }
            Dialog::Results(report) => (t!("文件处理结果").to_owned(), Some(report), false),
        };
        let ticket = report.and_then(|r| r.ticket.clone());
        let mut rows = div()
            .id("changes-operation-files")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if let Some(report) = report {
            for file in &report.files {
                let color = match &file.status {
                    FileStatus::Restore => T::color(T::secondary()),
                    FileStatus::Restored | FileStatus::Trashed | FileStatus::Undone => {
                        Tone::Ok.ink()
                    }
                    FileStatus::Trash | FileStatus::Failed(_) => Tone::Danger.ink(),
                    _ => Tone::Warn.ink(),
                };
                rows = rows.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(T::S8))
                        .py(px(T::S4))
                        .border_b(px(T::BORDER_WIDTH))
                        .border_color(T::color(T::border()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font(T::mono(cx))
                                .child(file.path.clone()),
                        )
                        .child(div().text_color(color).child(status_text(&file.status))),
                );
            }
        }
        let submitting = confirming && ticket.is_some();
        Some(
            overlay
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                .when(submitting, |d| {
                    d.child(label(t!(
                        "先备份再还原，15 分钟内可撤回。文件若又有改动，会保留原样。"
                    )))
                })
                .child(rows)
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .justify_end()
                        .gap(px(T::S8))
                        .child(
                            action_button(
                                "changes-cancel",
                                if submitting {
                                    t!("取消")
                                } else {
                                    t!("返回改动")
                                },
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_action(cx))),
                        )
                        .when_some(ticket, |d, id| {
                            d.child(
                                action_button(
                                    "changes-apply",
                                    if confirming {
                                        t!("确认还原")
                                    } else {
                                        t!("撤回这次还原")
                                    },
                                )
                                .when(confirming, |b| {
                                    b.bg(Tone::Danger.wash()).text_color(Tone::Danger.ink())
                                })
                                .when(!confirming, |b| b.text_color(T::color(T::link())))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        let action = if confirming {
                                            Action::Confirm(id.clone())
                                        } else {
                                            Action::Undo(id.clone())
                                        };
                                        this.submit(action, cx);
                                    },
                                )),
                            )
                        }),
                ),
        )
    }
}
