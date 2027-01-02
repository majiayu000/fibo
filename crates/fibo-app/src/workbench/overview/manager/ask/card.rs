//! The question as a card: what it is about, and the answers that take one click.
use super::*;

const TITLE: f32 = 22.;
const ROUND: f32 = 30.;
const BUTTON: f32 = 36.;
/// What to know before answering, before it scrolls.
const REST_MOST: f32 = 140.;

impl Workbench {
    pub(super) fn ask_card(
        &self,
        ask: &Ask,
        (place, all): (usize, usize),
        at: u64,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let ink = T::color(T::MESH_INK);
        let small = || {
            div()
                .text_size(px(T::BODY_SIZE))
                .text_color(ink.opacity(0.88))
        };
        let round = |id: &'static str, icon: &'static str, words: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .role(gpui::accesskit::Role::Button)
                .aria_label(words)
                .size(px(ROUND))
                .rounded(px(ROUND / 2.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(gpui::white().opacity(0.34)))
                .child(gpui::svg().path(icon).size(px(T::S14)).text_color(ink))
        };
        let task = ask.key.task.clone();
        let count = match all {
            1 => t!("等你定").to_owned(),
            _ => t!("等你定 {place} / {all}", place, all),
        };
        let head = div()
            .flex()
            .items_center()
            .h(px(ROUND))
            .gap(px(T::S10))
            .child(
                small()
                    .flex_shrink_0()
                    .font_features(T::tabular())
                    .child(count),
            )
            .child(
                small()
                    .id("manager-ask-todo")
                    .debug_selector(|| "manager-ask-todo".into())
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(t!("{title} 的步骤", title = ask.flow.task.title))
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .hover(|s| s.text_color(ink))
                    .child(ask.flow.task.title.clone())
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open_steps(Some(task.clone()), cx)),
                    ),
            )
            .child(
                small()
                    .flex_shrink_0()
                    .child(fibo_core::time::age_at(ask.at, at)),
            )
            .child(div().flex_1())
            .when(all > 1, |d| {
                d.child(
                    round("manager-ask-prev", "icons/chevron-left.svg", t!("上一件"))
                        .on_click(cx.listener(|this, _, _, cx| this.step_ask(false, cx))),
                )
                .child(
                    round("manager-ask-next", "icons/chevron-right.svg", t!("下一件"))
                        .on_click(cx.listener(|this, _, _, cx| this.step_ask(true, cx))),
                )
            })
            .child(
                round("manager-ask-tuck", "icons/chevron-down.svg", t!("先收起来")).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.tuck_asks();
                        cx.notify();
                    }),
                ),
            );
        let approval = ask.there.and_then(|s| self.approval_of(s));
        let approving = approval.as_ref().and_then(|a| self.approving(a));
        // Once it is read, all of it; until then what its CLI said of it.
        let about = (approving.filter(|a| a.read()).zip(approval.as_ref()))
            .map(|(a, of)| approve::subject(Some(a), of));
        let note = (ask.note.clone()).or_else(|| approving.and_then(approve::Approving::refused));
        let asked = &self.overview.manager.asks;
        let writes = ask.there.is_none()
            && (ask.ways.is_empty() || asked.writing.as_ref() == Some(&ask.key));
        mesh_plate(crate::workbench::board::mesh_index(&ask.key.task))
            .debug_selector(|| "manager-ask".into())
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(T::S6))
                    .pt(px(T::S14))
                    .pr(px(T::S16))
                    .pb(px(T::S20))
                    .pl(px(T::S20 + T::S4))
                    .text_color(ink)
                    .child(head)
                    .child(
                        div()
                            .text_size(px(TITLE))
                            .line_height(gpui::relative(1.4))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .line_clamp(3)
                            .text_ellipsis()
                            .child(ask.question.clone()),
                    )
                    .children(about.clone().map(|about| {
                        div()
                            .id("manager-ask-about")
                            .debug_selector(|| "manager-ask-about".into())
                            .mt(px(T::S4))
                            .max_h(px(REST_MOST))
                            .overflow_y_scroll()
                            .px(px(T::S12))
                            .py(px(T::S8))
                            .rounded(px(T::S10))
                            .bg(gpui::white().opacity(0.34))
                            .font_family("Menlo")
                            .text_size(px(T::MONO_SIZE))
                            .child(about)
                    }))
                    .when(about.is_none() && !ask.rest.is_empty(), |d| {
                        d.child(
                            div()
                                .id(gpui::SharedString::from(format!(
                                    "manager-rest-{}-{}",
                                    ask.key.task, ask.key.step
                                )))
                                .max_h(px(REST_MOST))
                                .overflow_y_scroll()
                                .text_size(px(T::S14))
                                .line_height(gpui::relative(1.6))
                                .text_color(ink.opacity(0.92))
                                .child(ask.rest.clone()),
                        )
                    })
                    .children(note.map(|note| {
                        small()
                            .debug_selector(|| "manager-ask-note".into())
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(ink)
                            .child(note)
                    }))
                    .child(div().mt(px(T::S8)).child(match writes {
                        true => self.ask_field(ask, cx),
                        false => self.ask_ways(ask, approving, cx),
                    })),
            )
    }
    fn ask_ways(
        &self,
        ask: &Ask,
        approving: Option<&approve::Approving>,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let row = div().flex().flex_wrap().items_center().gap(px(T::S8));
        if let Some(session) = ask.there {
            let id = session.id.clone();
            let seen = approving.is_some_and(approve::Approving::seen);
            let button = |id: &str, words: &str, solid| way(id.into(), words.into(), solid);
            return row
                .when(seen, |d| {
                    let yes = button("manager-ask-allow", t!("准"), Some(true));
                    let no = button("manager-ask-deny", t!("不准"), Some(false));
                    d.child(self.answers(yes, approving, true, cx))
                        .child(self.answers(no, approving, false, cx))
                })
                .child(
                    button("manager-ask-open", t!("打开会话"), (!seen).then_some(true)).on_click(
                        cx.listener(move |this, _, window, cx| this.open_by_id(&id, window, cx)),
                    ),
                );
        }
        let ways = ask.ways.iter().enumerate().map(|(i, words)| {
            let (key, text) = (ask.key.clone(), words.clone());
            way(format!("manager-way-{i}"), words.clone(), Some(i == 0)).on_click(
                cx.listener(move |this, _, _, cx| this.answer(key.clone(), text.clone(), cx)),
            )
        });
        row.children(ways.collect::<Vec<_>>()).child(
            way("manager-write".into(), t!("自己写").into(), None)
                .on_click(cx.listener(|this, _, window, cx| this.write_answer(window, cx))),
        )
    }
    fn ask_field(&self, ask: &Ask, cx: &Context<Self>) -> gpui::Div {
        let ink = T::color(T::MESH_INK);
        let asked = &self.overview.manager.asks;
        let field = asked.field.as_ref().map(|(field, _)| field.clone());
        let empty = (field.as_ref()).is_none_or(|f| f.read(cx).text.trim().is_empty());
        div()
            .flex()
            .items_end()
            .gap(px(T::S8))
            .child(
                div()
                    .debug_selector(|| "manager-ask-field".into())
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_end()
                    .gap(px(T::S8))
                    .pl(px(T::S16))
                    .pr(px(T::S6))
                    .py(px(T::S6))
                    .rounded(px(T::S20))
                    .bg(gpui::white().opacity(0.62))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py(px(T::S2))
                            .text_size(px(T::S14))
                            .line_height(px(FIELD_LINE))
                            .children(field),
                    )
                    .child(
                        div()
                            .id("manager-ask-send")
                            .debug_selector(|| "manager-ask-send".into())
                            .role(gpui::accesskit::Role::Button)
                            .aria_label(t!("发送"))
                            .size(px(T::S20 + T::S8))
                            .flex_shrink_0()
                            .rounded(px(T::S14))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(ink.opacity(if empty { 0.3 } else { 1. }))
                            .when(!empty, |d| d.cursor_pointer())
                            .child(
                                gpui::svg()
                                    .path("icons/arrow-up.svg")
                                    .size(px(T::S14))
                                    .text_color(gpui::white()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.answer_written(cx))),
                    ),
            )
            .when(!ask.ways.is_empty(), |d| {
                d.child(
                    way("manager-ways".into(), t!("看选项").into(), None)
                        .mb(px(T::S2))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.overview.manager.asks.stop_writing();
                            cx.notify();
                        })),
                )
            })
    }
}

/// An answer on the card: the first one solid, the others light, `None` only words.
fn way(id: String, words: String, solid: Option<bool>) -> gpui::Stateful<gpui::Div> {
    let (ink, white) = (T::color(T::MESH_INK), gpui::white());
    let (back, over) = match solid {
        Some(true) => (ink, ink.opacity(0.84)),
        Some(false) => (white.opacity(0.52), white.opacity(0.74)),
        None => (white.opacity(0.), white.opacity(0.34)),
    };
    capsule(id, words)
        .h(px(BUTTON))
        .rounded(px(BUTTON / 2.))
        .px(px(T::S16))
        .bg(back)
        .text_color(if solid == Some(true) { white } else { ink })
        .when(solid == Some(true), |d| {
            d.font_weight(gpui::FontWeight::MEDIUM)
        })
        .hover(move |s| s.bg(over))
}
/// A space avatar's gradient, as large as what is on it.
fn mesh_plate(index: usize) -> gpui::Div {
    let [a, b, c, base] = T::BOARD_MESHES[index % T::BOARD_MESHES.len()];
    let wash = |hex: u32, angle: f32, reach: f32| {
        let solid = T::color(hex);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .rounded(px(SOFT_RADIUS))
            .bg(gpui::linear_gradient(
                angle,
                gpui::linear_color_stop(solid, 0.),
                gpui::linear_color_stop(solid.opacity(0.), reach),
            ))
    };
    div()
        .relative()
        .w_full()
        .rounded(px(SOFT_RADIUS))
        .bg(T::color(base))
        .child(wash(c, 0., 0.6))
        .child(wash(b, 225., 0.58))
        .child(wash(a, 135., 0.62))
}
