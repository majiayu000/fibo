//! One todo's steps, in the place above the box: how far each is, who has it, and the words
//! of the one that was clicked.
use super::*;

const ROW: f32 = 30.;
const NAME: f32 = 18.;
/// Of a long todo this much shows, then it scrolls.
const MOST: f32 = 320.;

impl Workbench {
    pub(super) fn item_dock(
        &self,
        flows: &[Flow],
        at: u64,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let open = self.overview.manager.open.as_ref()?;
        let f = flows.iter().find(|f| f.task.id == *open)?;
        let note = (self.workspace.task_logs.get(open)).and_then(|log| log.notes.last());
        let steps = f.in_order();
        let count = (steps.len() > 1).then(|| format!("{} / {}", f.done(), steps.len()));
        let (title, whole) = (f.task.title.clone(), open.clone());
        Some(
            plate()
                .debug_selector(|| "manager-item".into())
                .pt(px(T::S14))
                .pr(px(T::S16))
                .pb(px(T::S12))
                .pl(px(T::S20 + T::S2))
                .gap(px(T::S4))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(T::S10))
                        .child(
                            div()
                                .id("manager-item-title")
                                .debug_selector(|| "manager-item-title".into())
                                .role(gpui::accesskit::Role::Button)
                                .aria_label(t!("打开待办 {title}", title))
                                .flex_1()
                                .min_w_0()
                                .pt(px(T::S2))
                                .text_size(px(NAME))
                                .line_height(gpui::relative(1.4))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(T::color(T::primary()))
                                .line_clamp(2)
                                .text_ellipsis()
                                .cursor_pointer()
                                .hover(|s| s.text_color(T::color(T::link())))
                                .child(title.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.go(Navigate::Task(whole.clone()), cx)
                                })),
                        )
                        .children(count.map(|count| {
                            div()
                                .h(px(ROW))
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .text_size(px(T::CARD_TITLE))
                                .font_features(T::tabular())
                                .text_color(T::color(T::secondary()))
                                .child(count)
                        }))
                        .child(
                            icon_button("manager-item-close", "icons/close.svg", t!("收起"))
                                .debug_selector(|| "manager-item-close".into())
                                .rounded(px(ROW / 2.))
                                .on_click(cx.listener(|this, _, _, cx| this.open_steps(None, cx))),
                        ),
                )
                .children(note.map(|note| {
                    div()
                        .pb(px(T::S4))
                        .text_size(px(T::S14))
                        .line_height(gpui::relative(1.6))
                        .text_color(T::color(T::secondary()))
                        .line_clamp(3)
                        .text_ellipsis()
                        .child(note.text.clone())
                }))
                .child(
                    div()
                        .id("manager-steps")
                        .max_h(px(MOST))
                        .overflow_y_scroll()
                        .mx(px(-T::S10))
                        .children(steps.iter().map(|s| self.step_row(f, s, at, cx))),
                )
                .child(
                    div()
                        .pt(px(T::S6))
                        .ml(px(-T::S10))
                        .flex()
                        .items_center()
                        .gap(px(T::S4))
                        .children((f.now().and_then(|s| s.session)).map(|s| {
                            let id = s.id.clone();
                            pill("manager-open-session", t!("打开会话").into())
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_by_id(&id, window, cx)
                                }))
                        }))
                        .child(
                            pill("manager-ask-about", t!("问一句").into())
                                .text_color(T::color(T::secondary()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.write_to_manager(
                                        &t!("「{title}」", title = title.clone()),
                                        cx,
                                    )
                                })),
                        ),
                ),
        )
    }

    fn step_row(&self, f: &Flow, step: &FlowStep, at: u64, cx: &Context<Self>) -> gpui::Div {
        let name = step.at.name.clone();
        let open = self.overview.manager.step.as_ref() == Some(&name);
        let place = format!("manager-step-{}-{name}", f.task.id);
        let later = matches!(
            step.state,
            StepState::Behind | StepState::Unassigned | StepState::Gone
        );
        let blocked = matches!(step.state, StepState::Session(s) if s.blocked());
        let state = match step.state {
            StepState::Done => String::new(),
            StepState::Behind => t!("还没轮到").into(),
            StepState::Session(Status::Running) => {
                (step.since(&self.workspace, at)).map_or(String::new(), |since| {
                    self.tick_turn(cx);
                    crate::workbench::layout::turn_clock(at.saturating_sub(since))
                })
            }
            _ => step.state.label().to_owned(),
        };
        let select = name.clone();
        div()
            .child(
                div()
                    .id(gpui::SharedString::from(place.clone()))
                    .debug_selector(move || place)
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(t!(
                        "{step}：{line}",
                        step = name,
                        line = step.line(&self.workspace)
                    ))
                    .min_h(px(ROW))
                    .px(px(T::S10))
                    .rounded(px(T::S10))
                    .flex()
                    .items_center()
                    .gap(px(T::S10))
                    .text_size(px(T::S14))
                    .text_color(T::color(if later { T::muted() } else { T::primary() }))
                    .cursor_pointer()
                    .hover(|s| s.bg(T::color(T::button_hover())))
                    .child(self.step_glyph(step.state, cx))
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .children(step.agent().map(|a| self.agent_icon(a)))
                    .when(!state.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(T::BODY_SIZE))
                                .font_features(T::tabular())
                                .text_color(match (step.state, blocked) {
                                    (StepState::Asks, _) | (_, true) => asking().1,
                                    _ => T::color(T::muted()),
                                })
                                .child(state),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let step = &mut this.overview.manager.step;
                        *step = (step.as_ref() != Some(&select)).then(|| select.clone());
                        cx.notify();
                    })),
            )
            .when(open, |d| d.child(self.step_words(f, step, at, cx)))
    }
    /// All of what is written about a step, and who has it.
    fn step_words(&self, f: &Flow, step: &FlowStep, at: u64, cx: &Context<Self>) -> gpui::Div {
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
        let line = |label: &'static str| {
            div().flex().gap(px(T::S10)).child(
                div()
                    .w(px(T::HERE_LABEL / 2. + T::S8))
                    .flex_shrink_0()
                    .text_color(T::color(T::muted()))
                    .child(label),
            )
        };
        let who = step.who(w).map(|who| {
            let listed = step.session.map(|s| s.id.clone());
            line(t!("谁在做")).child(
                div()
                    .id("manager-step-who")
                    .debug_selector(|| "manager-step-who".into())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(who)
                    .when_some(listed, |d, id| {
                        d.role(gpui::accesskit::Role::Button)
                            .cursor_pointer()
                            .text_color(T::color(T::link()))
                            .hover(|s| s.text_color(T::color(T::primary())))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_by_id(&id, window, cx)
                            }))
                    }),
            )
        });
        div()
            .debug_selector(|| "manager-step-words".into())
            .pl(px(T::S20 + T::S14))
            .pr(px(T::S10))
            .pt(px(T::S2))
            .pb(px(T::S10))
            .flex()
            .flex_col()
            .gap(px(T::S4))
            .text_size(px(T::CARD_TITLE))
            .line_height(gpui::relative(1.55))
            .text_color(T::color(T::body()))
            .children(
                words
                    .into_iter()
                    .map(|(label, text)| line(label).child(div().flex_1().min_w_0().child(text))),
            )
            .children(who)
    }
}
