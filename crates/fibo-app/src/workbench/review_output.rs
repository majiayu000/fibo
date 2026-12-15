//! Inspect the output behind a failed test and carry one line into a follow-up draft.
use super::overview::{quiet, solid};
use super::*;
use fibo_core::content::{Evidence, Source};

pub(super) struct ReviewOutput {
    session: String,
    turn_key: String,
    source: Source,
    summary: String,
    result: Option<Result<(String, bool), ()>>,
    instruction: Entity<Field>,
    quote: Option<(usize, String)>,
    scroll: gpui::ScrollHandle,
    show_draft: bool,
    open: bool,
}

impl Workbench {
    fn current_review_output(&self) -> Option<&ReviewOutput> {
        let output = self.overview.review_output.as_ref()?;
        (self.overview.cleanup_review
            && self.overview.cleanup.get(self.overview.cleanup_index) == Some(&output.session)
            && self.workspace.current_turn(&output.session) == Some(output.turn_key.as_str()))
        .then_some(output)
    }

    pub(super) fn review_output_open(&self) -> bool {
        self.current_review_output()
            .is_some_and(|output| output.open)
    }

    pub(super) fn close_review_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(output) = &mut self.overview.review_output {
            output.open = false;
        }
        window.focus(&self.overview.focus, cx);
        cx.notify();
    }

    fn open_review_output(
        &mut self,
        session: &str,
        turn: &str,
        record: &Evidence,
        cx: &mut Context<Self>,
    ) {
        if self
            .overview
            .cleanup
            .get(self.overview.cleanup_index)
            .map(String::as_str)
            != Some(session)
            || self.workspace.current_turn(session) != Some(turn)
        {
            return;
        }
        if let Some(output) = self.overview.review_output.as_mut()
            && output.session == session
            && output.turn_key == turn
            && output.source == record.source
            && !matches!(output.result, Some(Err(())))
        {
            output.open = true;
            cx.notify();
            return;
        }
        let instruction = cx.new(|cx| {
            Field::new(
                t!("跟进要求"),
                t!("请根据这条测试输出定位失败原因，并重新运行测试。"),
                cx,
            )
        });
        let read = cx.background_spawn(self.store.send(Request::ReadTestOutput {
            session: session.to_owned(),
            turn: turn.to_owned(),
            source: record.source.clone(),
        }));
        self.overview.review_output = Some(ReviewOutput {
            session: session.to_owned(),
            turn_key: turn.to_owned(),
            source: record.source.clone(),
            summary: record.summary.clone(),
            result: None,
            instruction: instruction.clone(),
            quote: None,
            scroll: gpui::ScrollHandle::new(),
            show_draft: false,
            open: true,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = match read.await {
                Ok(Reply::TestOutput { text, truncated }) => Ok((text, truncated)),
                _ => Err(()),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(output) = &mut this.overview.review_output
                    && output.instruction == instruction
                {
                    output.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn review_test_links(
        &self,
        s: &AgentSession,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let turn = self.workspace.current_turn(&s.id)?;
        let card = self.workspace.content.get(&s.id)?;
        let mut tests = card
            .failed_tests()
            .rev()
            .filter(|record| record.source.path == s.transcript)
            .peekable();
        tests.peek()?;
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(T::S8))
                .children(tests.map(|test| {
                    let session = s.id.clone();
                    let turn = turn.to_owned();
                    let record = test.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap(px(T::S8))
                        .child(review_target(
                            "output",
                            0,
                            cx,
                            quiet(button(
                                gpui::ElementId::Name(
                                    format!("failed-test-{}", record.source.offset).into(),
                                ),
                                t!("查看失败输出"),
                            ))
                            .flex_none()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.open_review_output(&session, &turn, &record, cx);
                                },
                            )),
                        ))
                        .child(label(test.summary.clone()).min_w_0().truncate())
                })),
        )
    }

    fn copy_review_draft(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(output) = self
            .current_review_output()
            .filter(|output| output.open && output.show_draft)
        else {
            return false;
        };
        let Some((_, quote)) = &output.quote else {
            return false;
        };
        let instruction = output.instruction.read(cx).text.trim();
        let source = t!("测试来源");
        let text = format!("{instruction}\n\n{source}\n{}\n> {quote}", output.summary);
        self.copy_text("copy-review-draft", text, cx);
        true
    }

    pub(super) fn review_output_view(
        &self,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let output = self.current_review_output().filter(|output| output.open)?;
        let mut page = div()
            .id("review-test-output")
            .size_full()
            .bg(T::surface(T::pane()))
            .text_color(T::color(T::body()))
            .px(px(T::S20))
            .py(px(T::S20))
            .flex()
            .flex_col()
            .gap(px(T::S12))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S12))
                    .child(
                        quiet(button("close-review-output", t!("返回验收"))).on_click(
                            cx.listener(|this, _, window, cx| this.close_review_output(window, cx)),
                        ),
                    )
                    .child(
                        div()
                            .text_size(px(T::FORM_TITLE))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(if output.show_draft {
                                t!("跟进草稿")
                            } else {
                                t!("失败测试输出")
                            }),
                    ),
            )
            .child(label(output.summary.clone()).text_color(T::color(T::secondary())));

        if let Some((_, quote)) = output.quote.as_ref().filter(|_| output.show_draft) {
            let source = quiet(button("review-draft-source", t!("查看引用原文"))).on_click(
                cx.listener(|this, _, window, cx| {
                    if let Some(output) = &mut this.overview.review_output {
                        output.show_draft = false;
                        if let Some((index, _)) = output.quote.as_ref() {
                            output.scroll.scroll_to_item(*index);
                        }
                    }
                    window.focus(&this.overview.focus, cx);
                    cx.notify();
                }),
            );
            let copy = quiet(button(
                "copy-review-draft",
                self.copy_label("copy-review-draft", t!("复制跟进草稿")),
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                this.copy_review_draft(cx);
            }));
            let open = solid(button("open-review-draft-session", t!("复制并打开会话"))).on_click(
                cx.listener(|this, _, window, cx| {
                    if this.copy_review_draft(cx) {
                        this.cleanup_key("c", None, window, cx);
                    }
                }),
            );
            return Some(
                page.child(output.instruction.clone())
                    .child(
                        div()
                            .id("review-draft-quote")
                            .min_h_0()
                            .overflow_y_scroll()
                            .p(px(T::S12))
                            .rounded(px(T::S6))
                            .bg(T::color(T::popover()))
                            .whitespace_normal()
                            .child(quote.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(T::S8))
                            .child(review_target("output", 2, cx, source))
                            .child(review_target("output", 3, cx, copy))
                            .child(review_target("output", 4, cx, open)),
                    ),
            );
        }

        let (text, truncated) = match &output.result {
            None => return Some(page.child(label(t!("正在读取测试输出…")))),
            Some(Err(())) => return Some(page.child(label(t!("找不到这次测试的原始输出")))),
            Some(Ok((text, _))) if text.trim().is_empty() => {
                return Some(page.child(label(t!("这次测试没有留下文本输出"))));
            }
            Some(Ok((text, truncated))) => (text, *truncated),
        };
        page = page.child(label(t!("点选一行，写进跟进草稿")).text_color(T::color(T::muted())));
        let mut lines = div()
            .id("review-output-lines")
            .track_scroll(&output.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .rounded(px(T::S6))
            .bg(T::color(T::popover()))
            .p(px(T::S8));
        const SHOWN_LINES: usize = 160;
        for (index, line) in text.lines().take(SHOWN_LINES).enumerate() {
            if line.trim().is_empty() {
                lines = lines.child(div().h(px(T::S12)));
                continue;
            }
            let quote = line.to_owned();
            let mut row = div()
                .id(("review-output-line", index))
                .w_full()
                .px(px(T::S8))
                .py(px(T::S4))
                .rounded(px(T::S4))
                .cursor_pointer()
                .role(gpui::accesskit::Role::Button)
                .aria_label(line.to_owned())
                .hover(|d| d.bg(T::color(T::chip())))
                .text_size(px(T::SMALL))
                .whitespace_normal()
                .child(line.to_owned())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.review_output_open()
                        && let Some(output) = &mut this.overview.review_output
                    {
                        output.quote = Some((index, quote.clone()));
                        output.show_draft = true;
                        window.focus(&output.instruction.focus_handle(cx), cx);
                        cx.notify();
                    }
                }));
            if output
                .quote
                .as_ref()
                .is_some_and(|(selected, _)| *selected == index)
            {
                row = row.bg(T::color(T::chip()));
            }
            if index == 0 {
                row = review_target("output", 1, cx, row);
            }
            lines = lines.child(row);
        }
        if truncated || text.lines().count() > SHOWN_LINES {
            page = page.child(label(t!("输出较长，这里显示开头")));
        }
        Some(page.child(lines))
    }
}

pub(super) fn review_target(
    _walk: &str,
    _index: usize,
    _cx: &Context<Workbench>,
    row: gpui::Stateful<gpui::Div>,
) -> gpui::Stateful<gpui::Div> {
    #[cfg(feature = "visual-test")]
    {
        if std::env::var("MOORING_REVIEW_QUEUE_EVIDENCE").as_deref() == Ok(_walk) {
            let entity = _cx.entity();
            return row.relative().child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, _, cx| {
                        entity.update(cx, |view, _| {
                            view.overview.review_output_points[_index] = Some(bounds.center())
                        });
                    },
                )
                .absolute()
                .left_0()
                .top_0()
                .size_full(),
            );
        }
    }
    row
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub fn visual_review_output_point(&self, index: usize) -> Option<gpui::Point<gpui::Pixels>> {
        self.overview.review_output_points[index]
    }

    pub fn visual_review_output_status(&self, cx: &Context<Self>) -> String {
        let Some(state) = self.current_review_output().filter(|o| o.open) else {
            return String::new();
        };
        if state.show_draft {
            return format!(
                "draft={:?} quote={:?}",
                state.instruction.read(cx).text,
                state.quote
            );
        }
        match &state.result {
            None => "loading".to_owned(),
            Some(Err(())) => "missing".to_owned(),
            Some(Ok((text, _))) => text.clone(),
        }
    }
}
