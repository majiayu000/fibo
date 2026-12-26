//! 逐个清理: one stale session at a time.
use super::overview::{quiet, solid};
use super::*;

/// What a step of the queue looks like: done, put off, dropped, the one in hand, or not yet.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Completed,
    Replied,
    Deferred,
    Abandoned,
    Current,
    Pending,
}
impl Step {
    fn fill(self) -> gpui::Hsla {
        match self {
            Self::Completed => T::color(T::secondary()),
            Self::Replied => Status::Running.colors().0,
            Self::Deferred => Status::Deferred.colors().0,
            Self::Abandoned => T::color(T::muted()).opacity(0.5),
            Self::Current => T::color(T::primary()),
            Self::Pending => T::color(T::chip()),
        }
    }
}

/// 逐个清理's buttons; each key does what its button does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum QueueAction {
    Complete,
    Continue,
    InspectChanges,
    Defer,
    Abandon,
    Reply,
}
impl QueueAction {
    /// ⏎ 完成, C 继续, L 稍后再看, ⌫ 放弃, R 回话.
    fn of_key(key: &str) -> Option<Self> {
        Some(match key {
            "enter" => Self::Complete,
            "c" => Self::Continue,
            "d" => Self::InspectChanges,
            "l" => Self::Defer,
            "backspace" => Self::Abandon,
            "r" => Self::Reply,
            _ => return None,
        })
    }
}

/// The next visible session in the given direction. The queue keeps the original steps
/// and their results even when an archived session is no longer available to open.
pub(super) fn available_step(
    w: &Workspace,
    queue: &[String],
    mut candidates: impl Iterator<Item = usize>,
) -> Option<usize> {
    candidates.find(|&i| w.agent_sessions.iter().any(|s| s.id == queue[i]))
}

impl Workbench {
    /// 逐个清理's keys, the same actions as its buttons: ⏎ 完成, C 继续, L 稍后再看,
    /// ⌫ 放弃. Only while a session is shown; anything else falls through.
    pub(super) fn cleanup_key(
        &mut self,
        key: &str,
        drawn: Option<&Edit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(s) = self
            .overview
            .cleanup
            .get(self.overview.cleanup_index)
            .and_then(|id| self.workspace.agent_sessions.iter().find(|s| &s.id == id))
            .cloned()
        else {
            return false;
        };
        let Some(action) = QueueAction::of_key(key) else {
            return false;
        };
        if matches!(action, QueueAction::InspectChanges | QueueAction::Reply)
            && !self.overview.cleanup_review
        {
            return false;
        }
        if action == QueueAction::Complete && drawn != Some(&self.queue_completion(&s)) {
            self.error = Some(t!("卡片已变化，请看过当前内容再操作").into());
            cx.notify();
            return true;
        }
        self.queue_action(action, &s, window, cx);
        true
    }
    /// What a button or its key does to the session in hand.
    fn queue_action(
        &mut self,
        action: QueueAction,
        s: &AgentSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(
            action,
            QueueAction::Continue | QueueAction::InspectChanges | QueueAction::Reply
        ) && let Some(reason) = self.queue_blocked(s)
        {
            self.error = Some(reason);
            cx.notify();
            return;
        }
        match action {
            QueueAction::Complete => self.edit(self.queue_completion(s), cx),
            QueueAction::Abandon => {
                let edit = if self.overview.cleanup_review {
                    Edit::SetOutcome {
                        seen: None,
                        id: s.id.clone(),
                        outcome: Outcome::Abandoned,
                    }
                } else {
                    Edit::CleanupSession {
                        seen: self.workspace.seen_session(s),
                        id: s.id.clone(),
                        outcome: Outcome::Abandoned,
                    }
                };
                self.edit(edit, cx);
            }
            QueueAction::Continue => self.open_session(s, window, cx),
            QueueAction::Reply => self.focus_reply(window, cx),
            QueueAction::InspectChanges => self.open_review_changes(s, window, cx),
            QueueAction::Defer => {
                self.overview.here = Some(s.id.clone());
                self.show_form(FormKind::Defer, window, cx);
                if !self.overview.cleanup_review
                    && let Some(form) = &mut self.tasks.form
                {
                    form.cleanup_session = Some((s.id.clone(), self.workspace.seen_session(s)));
                }
            }
        }
        cx.notify();
    }
    pub(super) fn skip_cleanup(&mut self) {
        let queue = &self.overview.cleanup;
        self.overview.cleanup_index = available_step(
            &self.workspace,
            queue,
            self.overview.cleanup_index.saturating_add(1)..queue.len(),
        )
        .unwrap_or(queue.len());
    }
    fn previous_cleanup(&mut self) {
        let queue = &self.overview.cleanup;
        let current = self.overview.cleanup_index.min(queue.len());
        if let Some(step) = available_step(&self.workspace, queue, (0..current).rev()) {
            self.overview.cleanup_index = step;
        }
    }
    fn cleanup_step(&self, index: usize, id: &str) -> Step {
        if index == self.overview.cleanup_index {
            return Step::Current;
        }
        match self.overview.cleanup_results.get(id) {
            Some(Outcome::Completed) => Step::Completed,
            Some(Outcome::Deferred { .. }) => Step::Deferred,
            Some(Outcome::Abandoned) => Step::Abandoned,
            _ if self.overview.reply.replied.contains(id) => Step::Replied,
            _ => Step::Pending,
        }
    }
    pub(super) fn cleanup_view(&self, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        if let Some(changes) = self.review_changes_view() {
            return div().id("review-changes").size_full().child(changes);
        }
        if let Some(output) = self.review_output_view(cx) {
            return output;
        }
        let queue = &self.overview.cleanup;
        let steps: Vec<Step> = queue
            .iter()
            .enumerate()
            .map(|(i, id)| self.cleanup_step(i, id))
            .collect();
        let count = |step: Step| steps.iter().filter(|s| **s == step).count();
        let (completed, deferred, abandoned) = (
            count(Step::Completed),
            count(Step::Deferred),
            count(Step::Abandoned),
        );
        let replied = count(Step::Replied);
        let untouched = queue.len() - completed - replied - deferred - abandoned;
        let position = (self.overview.cleanup_index + 1).min(queue.len());
        let mut bar = div()
            .flex()
            .h(px(T::CLEANUP_STEP))
            .when(queue.len() <= T::CLEANUP_STEP_GAPS, |d| d.gap(px(T::S2)));
        for step in &steps {
            bar = bar.child(
                div()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .rounded(px(T::S2))
                    .bg(step.fill()),
            );
        }
        let swatch = |step: Step, text: String| {
            div()
                .flex()
                .items_center()
                .gap(px(T::S6))
                .child(
                    div()
                        .w(px(T::SWATCH))
                        .h(px(T::CLEANUP_STEP))
                        .rounded(px(T::S2))
                        .bg(step.fill())
                        .when(step == Step::Pending, |d| {
                            d.border(px(T::BORDER_WIDTH))
                                .border_color(T::color(T::control()))
                        }),
                )
                .child(text)
        };
        let mut page = div()
            .w_full()
            .max_w(px(T::CLEANUP_PAGE_WIDTH))
            .flex()
            .flex_col()
            .gap(px(T::S16))
            .font_features(super::diagnostics::tabular())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S12))
                    .child(
                        button("cleanup-exit", t!("← 返回鸟瞰"))
                            .px(px(T::S10))
                            .text_color(T::color(T::body()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.go(Navigate::BackToBoard, cx);
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(T::FORM_TITLE))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(if self.overview.cleanup_review {
                                t!("逐个验收")
                            } else if self.overview.closed_only {
                                t!("清理已关闭的会话")
                            } else {
                                t!("清理很久没动的会话")
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        label(t!(
                            "第 {position} / {len} 个 · 剩 {untouched}",
                            position,
                            len = queue.len(),
                            untouched
                        ))
                        .text_size(px(T::SMALL))
                        .text_color(T::color(T::secondary())),
                    ),
            )
            .child(bar)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(T::S14))
                    .text_size(px(T::SMALL))
                    .text_color(T::color(T::secondary()))
                    .child(swatch(Step::Completed, t!("完成 {completed}", completed)))
                    .when(self.overview.cleanup_review, |d| {
                        d.child(swatch(Step::Replied, t!("已回话 {replied}", replied)))
                    })
                    .child(swatch(Step::Deferred, t!("稍后再看 {deferred}", deferred)))
                    .child(swatch(Step::Abandoned, t!("放弃 {abandoned}", abandoned)))
                    .child(swatch(Step::Pending, t!("还没处理 {untouched}", untouched))),
            );
        if let Some(s) = queue
            .get(self.overview.cleanup_index)
            .and_then(|id| self.workspace.agent_sessions.iter().find(|s| &s.id == id))
        {
            let now = now();
            let updated = self.session_updated(s);
            // Where this one's quiet time sits among the whole queue's, oldest at the right.
            let ages: Vec<u64> = queue
                .iter()
                .filter_map(|id| self.workspace.agent_sessions.iter().find(|s| &s.id == id))
                .map(|s| now.saturating_sub(self.session_updated(s)))
                .collect();
            let (lo, hi) = (
                ages.iter().copied().min().unwrap_or(0),
                ages.iter().copied().max().unwrap_or(0),
            );
            let share = if hi > lo {
                now.saturating_sub(updated).saturating_sub(lo) as f32 / (hi - lo) as f32
            } else {
                0.
            };
            let mut card = div()
                .px(px(T::S20))
                .py(px(T::S16))
                .rounded(px(T::POPOVER_RADIUS))
                .border(px(T::BORDER_WIDTH))
                .border_color(T::color(T::card_border()))
                .bg(T::color(T::popover()))
                .flex()
                .flex_col()
                .gap(px(T::S12))
                .child(
                    div()
                        .text_size(px(T::TITLE))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(T::color(T::primary()))
                        .child(self.session_title(s)),
                )
                .child(
                    label(format!(
                        "{} · {} · {}",
                        self.host.agent_executable(s.runtime),
                        if s.terminal.is_none() {
                            t!("外部·只读")
                        } else {
                            t!("托管")
                        },
                        s.cwd
                    ))
                    .truncate()
                    .text_size(px(T::SMALL))
                    .text_color(T::color(T::secondary())),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(T::S10))
                        .text_size(px(T::META))
                        .text_color(T::color(T::muted()))
                        .child(t!("最后活动"))
                        .child(
                            div()
                                .flex_1()
                                .h(px(T::S4))
                                .rounded(px(T::S2))
                                .bg(T::color(T::chip()))
                                .child(
                                    div().relative().h_full().w(gpui::relative(share)).child(
                                        div()
                                            .absolute()
                                            .right(px(-T::S2))
                                            .top(px(-(T::AGE_MARKER - T::S4) / 2.))
                                            .w(px(T::S2))
                                            .h(px(T::AGE_MARKER))
                                            .rounded(px(T::BORDER_WIDTH))
                                            .bg(T::color(T::primary())),
                                    ),
                                ),
                        )
                        .child(ago(updated, now)),
                );
            if let Some(h) = self.workspace.content.get(&s.id).map(|c| c.here()) {
                // The title already is the first ask when nothing better names the session.
                let title = self.session_title(s);
                // As in the 你在这里 card: no empty evidence line, no template next step.
                for (name, text) in [
                    (t!("你要它"), h.ask),
                    (t!("做成了"), h.done),
                    (t!("停在"), h.stopped),
                ]
                .into_iter()
                .filter(|(name, text)| {
                    (*name != t!("你要它") || text.trim() != title.trim())
                        && (*name != t!("做成了") || text != fibo_core::content::NO_DONE)
                }) {
                    card = card.child(
                        div()
                            .flex()
                            .gap(px(T::S14))
                            .child(
                                label(name)
                                    .w(px(T::CLEANUP_LABEL))
                                    .flex_shrink_0()
                                    .text_size(px(T::BODY_SIZE))
                                    .text_color(T::color(T::muted())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(T::color(T::body()))
                                    .child(text),
                            ),
                    );
                }
            }
            if self.overview.cleanup_review {
                card = card
                    .children(self.reply_question(s))
                    .children(self.review_test_links(s, cx))
                    .children(self.review_branch_section(s, cx));
            }
            page = page.child(card);
            if self.overview.cleanup_review {
                page = page.children(self.reply_box(s, cx));
            }
            let blocked = self.queue_blocked(s);
            if let Some(reason) = &blocked {
                page = page.child(label(reason.clone()));
            }
            let mut actions = div().flex().flex_wrap().gap(px(T::S8));
            let act =
                |id: &'static str, text: &'static str, action: QueueAction| {
                    let s = s.clone();
                    button(id, text).on_click(cx.listener(move |this, _, window, cx| {
                        this.queue_action(action, &s, window, cx)
                    }))
                };
            if blocked.is_none() {
                let edit = self.queue_completion(s);
                actions = actions
                    .child(solid(button(not_ui!("完成"), t!("完成 ⏎")).on_click(
                        cx.listener(move |this, _, _, cx| this.edit(edit.clone(), cx)),
                    )));
            }
            actions = actions.child(quiet(act(
                "cleanup-continue",
                t!("继续 C"),
                QueueAction::Continue,
            )));
            if blocked.is_none() {
                actions = actions
                    .child(quiet(act(
                        "cleanup-defer",
                        t!("稍后再看… L"),
                        QueueAction::Defer,
                    )))
                    .child(quiet(act(
                        "cleanup-abandon",
                        t!("放弃 ⌫"),
                        QueueAction::Abandon,
                    )));
            }
            if self.overview.cleanup_review {
                actions = actions.child(super::review_output::review_target(
                    "changes",
                    0,
                    cx,
                    quiet(act(
                        "review-changes-open",
                        t!("看改动 D"),
                        QueueAction::InspectChanges,
                    )),
                ));
                let parent = s.id.clone();
                actions = actions.child(super::review_output::review_target(
                    "branch",
                    0,
                    cx,
                    quiet(button("link-review-branch", t!("关联支线"))).on_click(cx.listener(
                        move |this, _, window, cx| this.open_branch_picker(&parent, window, cx),
                    )),
                ));
            }
            page = page.child(actions);
        } else {
            page = page.child(
                div()
                    .text_color(T::color(T::secondary()))
                    .child(t!("这一轮已处理完，可以返回鸟瞰。")),
            );
        }
        page = page.child(
            div()
                .flex()
                .gap(px(T::S8))
                .child(
                    button("cleanup-previous", t!("← 上一个"))
                        .text_color(T::color(T::secondary()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.previous_cleanup();
                            cx.notify();
                        })),
                )
                .child(
                    button("cleanup-skip", t!("跳过 →"))
                        .text_color(T::color(T::secondary()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.skip_cleanup();
                            cx.notify();
                        })),
                ),
        );
        div()
            .id("cleanup-page")
            .size_full()
            .bg(T::color(T::pane()))
            .text_color(T::color(T::primary()))
            .overflow_y_scroll()
            .px(px(T::S20))
            .py(px(T::S20))
            .flex()
            .flex_col()
            .items_center()
            .child(page)
    }
}

#[cfg(test)]
mod tests {
    use super::{QueueAction, available_step};

    #[test]
    fn queue_navigation_skips_archived_steps_in_both_directions() {
        let mut w = super::super::tests::fixture();
        let queue = ["done", "gone-1", "gone-2", "next"].map(str::to_owned);
        let mut session = w.agent_sessions[0].clone();
        session.terminal = None;
        session.current = false;
        w.agent_sessions = queue
            .iter()
            .map(|id| {
                let mut s = session.clone();
                s.id = id.clone();
                s
            })
            .collect();
        let range = 1..queue.len();
        assert_eq!(available_step(&w, &queue, range.clone()), Some(1));
        assert!(fibo_core::retention::leave_out(
            &mut w,
            &["gone-1".into(), "gone-2".into()].into_iter().collect(),
            &Default::default(),
        ));
        assert_eq!(available_step(&w, &queue, range.clone()), Some(3));
        assert_eq!(available_step(&w, &queue, (0..3).rev()), Some(0));
        assert!(fibo_core::retention::leave_out(
            &mut w,
            &["next".into()].into_iter().collect(),
            &Default::default(),
        ));
        assert_eq!(available_step(&w, &queue, range), None);
        assert_eq!(available_step(&w, &queue, (0..queue.len()).rev()), Some(0));
    }

    #[test]
    fn each_key_does_what_its_button_does() {
        // C goes through the same 继续 as the button, which keeps 逐个验收's place (#514).
        assert_eq!(QueueAction::of_key("c"), Some(QueueAction::Continue));
        assert_eq!(QueueAction::of_key("d"), Some(QueueAction::InspectChanges));
        assert_eq!(QueueAction::of_key("enter"), Some(QueueAction::Complete));
        assert_eq!(QueueAction::of_key("l"), Some(QueueAction::Defer));
        assert_eq!(QueueAction::of_key("backspace"), Some(QueueAction::Abandon));
        assert_eq!(QueueAction::of_key("r"), Some(QueueAction::Reply));
        assert_eq!(QueueAction::of_key("x"), None);
    }
}
