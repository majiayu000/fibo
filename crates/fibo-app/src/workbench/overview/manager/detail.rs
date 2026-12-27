//! Under a flow: what stops it, in full, and the words of the step that was clicked.
use super::*;

impl Workbench {
    /// One line for each step that waits for the user or for somebody else, and one once
    /// every step is done.
    pub(super) fn asks_of(&self, f: &Flow, cx: &Context<Self>) -> Vec<gpui::AnyElement> {
        let mut lines: Vec<gpui::AnyElement> = (f.steps.iter())
            .filter_map(|step| self.ask_line(f, step, cx))
            .collect();
        if f.finished() {
            lines.push(self.finished_line(f, cx));
        }
        lines
    }
    fn line_under(&self, glyph: gpui::AnyElement, text: String, quiet: bool) -> gpui::Div {
        div()
            .mt(px(T::S10))
            .pl(px(T::S10))
            .flex()
            .items_start()
            .gap(px(T::S6))
            .text_size(px(T::CARD_TITLE))
            .line_height(px(T::S20 + T::S2))
            .child(
                div()
                    .w(px(SLOT))
                    .h(px(T::S20 + T::S2))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_clamp(4)
                    .text_ellipsis()
                    .text_color(T::color(if quiet { T::secondary() } else { T::primary() }))
                    .child(text),
            )
    }
    fn ask_line(&self, f: &Flow, step: &FlowStep, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let text = match (&step.at.mark, step.state) {
            (StepMark::Asks(text), StepState::Asks) | (StepMark::Waits(text), StepState::Waits) => {
                text.clone()
            }
            (_, StepState::Session(s)) if s.blocked() => {
                sessions::session_line_in(&self.workspace, step.session?)
            }
            _ => return None,
        };
        // Which step says it, when more than one has something to say.
        let several = (f.steps.iter())
            .filter(|s| s.state.needs_you() || s.state == StepState::Waits)
            .count()
            > 1;
        let text = match several {
            true => t!("{step}：{line}", step = step.at.name, line = text),
            false => text,
        };
        let line = self.line_under(
            self.step_glyph(step.state, cx),
            text,
            step.state == StepState::Waits,
        );
        let select = (f.task.id.clone(), step.at.name.clone());
        let row = format!("manager-question-{}-{}", f.task.id, step.at.name);
        Some(
            line.id(gpui::SharedString::from(row.clone()))
                .debug_selector(move || row)
                .cursor_pointer()
                .rounded(px(T::CONTROL_RADIUS))
                .hover(|s| s.bg(T::color(T::button_hover())))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_step(&select, cx)))
                .children(self.step_action(f, step, false, cx))
                .into_any_element(),
        )
    }
    fn step_action(
        &self,
        f: &Flow,
        step: &FlowStep,
        detail: bool,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        // A question written down is answered where it was written; a conversation's own, in it.
        let listed = |id: &String| self.workspace.agent_sessions.iter().any(|s| s.id == *id);
        let answer = match step.state {
            StepState::Asks => (step.at.from.clone().filter(listed))
                .or_else(|| step.session.map(|s| s.id.clone()))
                .map(|id| (id, t!("去回答"))),
            _ if detail || matches!(step.state, StepState::Session(_)) => {
                step.session.map(|s| (s.id.clone(), t!("打开会话")))
            }
            _ => None,
        };
        let target = (f.task.id.clone(), step.at.name.clone());
        let key = if detail {
            "manager-detail-answer".to_owned()
        } else {
            format!("manager-answer-{}-{}", f.task.id, step.at.name)
        };
        answer.map(|(id, label)| {
            quiet(button(key.clone(), label))
                .debug_selector(move || key)
                .h(px(T::SEGMENT_HEIGHT))
                .mt(px(-T::S2))
                .flex_shrink_0()
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if let Manager::Up {
                        session: Some(s), ..
                    } = this.workspace.manager()
                        && s.id == id
                    {
                        this.overview.manager.talk.answering = Some(target.clone());
                        this.hide_talk(false, cx);
                    } else {
                        this.open_by_id(&id, window, cx);
                    }
                }))
                .into_any_element()
        })
    }
    /// The todo is done when the user says so; the note is what they go by.
    fn finished_line(&self, f: &Flow, cx: &Context<Self>) -> gpui::AnyElement {
        let id = f.task.id.clone();
        let note = (self.workspace.task_logs.get(&id)).and_then(|log| log.notes.last());
        let text = note.map_or(t!("每一步都做好了").into(), |n| n.text.clone());
        let glyph = self.step_glyph(StepState::Session(Status::Review), cx);
        self.line_under(glyph, text, false)
            .child(
                quiet(button(format!("manager-complete-{id}"), t!("标记完成")))
                    .h(px(T::SEGMENT_HEIGHT))
                    .mt(px(-T::S2))
                    .flex_shrink_0()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.complete_todo(&id, cx);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// The step that was clicked: all of what its box and the lines above cut short.
    pub(super) fn step_detail(&self, f: &Flow, at: u64, cx: &Context<Self>) -> Option<gpui::Div> {
        let (task, name) = self.overview.manager.selected.as_ref()?;
        let step = (*task == f.task.id)
            .then(|| f.steps.iter().find(|s| s.at.name == *name))
            .flatten()?;
        let w = &self.workspace;
        let mut words: Vec<(&'static str, String)> = vec![];
        match (&step.at.mark, step.state) {
            (StepMark::Asks(text), StepState::Asks) | (StepMark::Waits(text), StepState::Waits) => {
                words.push((step.state.label(), text.clone()));
            }
            (StepMark::Done { said, left }, _) => {
                words.push((t!("结果"), said.clone()));
                words.extend(left.iter().map(|left| (t!("没做到"), left.clone())));
            }
            (_, StepState::Behind) => {
                let waits: Vec<String> = (step.at.after.iter())
                    .filter(|on| !task_flow::met(w, on))
                    .map(|on| match on.task == f.task.id {
                        true => on.step.clone(),
                        false => (w.tasks.iter().find(|t| t.id == on.task))
                            .map_or(on.step.clone(), |t| {
                                t!("{title} 的「{step}」", title = t.title, step = on.step)
                            }),
                    })
                    .collect();
                words.push((t!("要先做好"), waits.join(t!("、"))));
            }
            _ => {}
        }
        if let (Some(session), StepState::Session(status)) = (step.session, step.state) {
            let label = match status.moving() {
                true => t!("交代的"),
                false => t!("最后说"),
            };
            words.push((label, sessions::session_line_in(w, session)));
        }
        words.push((t!("记录于"), fibo_core::time::ago(step.at.at, at)));
        let agent = step.agent();
        let who = step.who(w);
        Some(
            div()
                .mb(px(T::S8))
                .p(px(T::S12))
                .rounded(px(T::CARD_RADIUS))
                .bg(T::color(T::raised()))
                .flex()
                .flex_col()
                .gap(px(T::S6))
                .text_size(px(T::BODY_SIZE))
                .child(
                    div()
                        .text_size(px(T::SMALL))
                        .text_color(T::color(T::secondary()))
                        .child(f.task.title.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(T::S8))
                        .children(
                            agent.map(|a| {
                                crate::workbench::board::agent_mark(a, T::color(T::muted()))
                            }),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(T::color(T::primary()))
                                .child(step.at.name.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(T::SMALL))
                                .text_color(T::color(T::secondary()))
                                .child(
                                    who.unwrap_or_else(|| StepState::Unassigned.label().to_owned()),
                                ),
                        )
                        .children(self.step_action(f, step, true, cx))
                        .child(
                            button("manager-close-step", t!("收起"))
                                .h(px(T::SEGMENT_HEIGHT))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.overview.manager.selected = None;
                                    cx.notify();
                                })),
                        ),
                )
                .children(words.into_iter().map(|(label, text)| {
                    div()
                        .flex()
                        .gap(px(T::S10))
                        .line_height(gpui::relative(1.5))
                        .child(
                            div()
                                .w(px(T::HERE_LABEL / 2. + T::S8))
                                .flex_shrink_0()
                                .text_color(T::color(T::muted()))
                                .child(label),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(T::color(T::body()))
                                .child(text),
                        )
                })),
        )
    }
}
