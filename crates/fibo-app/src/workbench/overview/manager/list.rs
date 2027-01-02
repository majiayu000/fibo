//! What 总管 keeps, one todo a line: what waits for the user first, as the question itself,
//! then what is being worked on, what stopped, and what is ready to be marked done.
use super::*;

const WIDTH: f32 = 312.;
const LINE: f32 = 34.;
const HEAD: f32 = 32.;
const BETWEEN: f32 = 22.;
const ROW_RADIUS: f32 = 12.;
const ROW_TEXT: f32 = 14.;
const AGE: f32 = 12.5;
/// A line's row of steps.
const CHAIN: f32 = 44.;
const CHAIN_H: f32 = 3.;
/// More marks than this in `CHAIN` are specks: the steps are drawn in shares instead.
const CHAIN_MOST: usize = 8;
/// A group longer than this shows its first ones, and how many more there are.
const ASKS: usize = 4;
const STOPPED: usize = 3;
const OTHERS: usize = 8;

impl Workbench {
    pub(super) fn progress_list(
        &self,
        flows: &[Flow],
        asks: &[ask::Ask],
        wide: bool,
        at: u64,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let room = match wide {
            true => WIDTH,
            false => self.page_width(window),
        } - T::S8
            - T::S16
            - T::S12 * 2.;
        let of = |stand| (flows.iter()).filter(move |f| self.stands(f, asks) == stand);
        let page = &self.overview.manager;
        let shown = (page.open.is_none() && !page.talk.terminal)
            .then(|| self.ask_shown(asks))
            .flatten();
        let ask_rows: Vec<_> = (asks.iter())
            .map(|ask| {
                let on = shown.is_some_and(|s| s.key == ask.key);
                self.ask_row(ask, on, at, (room, window), cx)
            })
            .collect();
        let groups = [
            self.group(Stand::NeedsYou, t!("等你定"), ask_rows, ASKS, cx),
            self.group(
                Stand::Moving,
                t!("在做"),
                of(Stand::Moving).map(|f| self.todo_row(f, Stand::Moving, at, cx)),
                OTHERS,
                cx,
            ),
            self.group(
                Stand::Stopped,
                t!("停住了"),
                of(Stand::Stopped).map(|f| self.todo_row(f, Stand::Stopped, at, cx)),
                STOPPED,
                cx,
            ),
            self.group(
                Stand::Finished,
                t!("都做好了"),
                of(Stand::Finished).map(|f| self.todo_row(f, Stand::Finished, at, cx)),
                OTHERS,
                cx,
            ),
        ];
        let empty = groups.iter().all(Option::is_none);
        div()
            .id("manager-list")
            .debug_selector(|| "manager-list".into())
            .when(wide, |d| d.w(px(WIDTH)).flex_shrink_0())
            .when(!wide, |d| d.flex_1().min_w_0())
            .h_full()
            .overflow_y_scroll()
            .pt(px(T::S8))
            .pl(px(T::S8))
            .pr(px(T::S16))
            .pb(px(T::S20 + T::S8))
            .flex()
            .flex_col()
            .gap(px(BETWEEN))
            .children(self.space_scope(cx))
            .children(groups.into_iter().flatten())
            .when(empty, |d| {
                d.child(
                    div()
                        .px(px(T::S12))
                        .text_size(px(T::CARD_TITLE))
                        .line_height(gpui::relative(1.6))
                        .text_color(T::color(T::secondary()))
                        .child(self.nothing_kept()),
                )
            })
            .children(self.unsplit_line(at, cx))
            .into_any_element()
    }
    /// The space the sidebar narrowed 鸟瞰 to, and the way out of it.
    fn space_scope(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        let name = self.board_space_name()?;
        Some(
            div()
                .pl(px(T::S12))
                .flex()
                .child(crate::workbench::filters::track().child(self.space_segment(name, cx))),
        )
    }
    fn nothing_kept(&self) -> &'static str {
        let elsewhere = (self.overview.filter_space.as_ref()).is_some_and(|f| f.host.is_some());
        if elsewhere {
            t!("这里只有这台电脑的待办；那台电脑上的要在那边看。")
        } else if self.overview.filter_space.is_some() {
            t!("这个空间还没有分成步骤的待办。")
        } else {
            t!("总管把活派出去后，每件事做到哪了会列在这里。")
        }
    }
    /// Todos nobody cut into steps are not lost: they are on the board.
    fn unsplit_line(&self, at: u64, cx: &Context<Self>) -> Option<gpui::Div> {
        let count = (fibo_core::status::unfinished_todos(&self.workspace, at).into_iter())
            .filter(|t| self.workspace.steps(&t.id).is_empty())
            .filter(|t| self.overview.includes_local_space(&t.space))
            .count();
        (count > 0).then(|| {
            div().child(
                line("manager-unsplit".into())
                    .text_size(px(T::CARD_TITLE))
                    .text_color(T::color(T::muted()))
                    .child(t!("鸟瞰里还有 {count} 个没分步骤的", count))
                    .on_click(cx.listener(|this, _, _, cx| this.show_overview(cx))),
            )
        })
    }

    fn group(
        &self,
        stand: Stand,
        name: &'static str,
        rows: impl IntoIterator<Item = gpui::AnyElement>,
        most: usize,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let mut rows: Vec<_> = rows.into_iter().collect();
        let count = rows.len();
        if count == 0 {
            return None;
        }
        let whole = self.overview.manager.whole.contains(&stand);
        // 「还有 1 件」 would take the line that one needs.
        let cut = !whole && count > most + 1;
        if cut {
            rows.truncate(most);
        }
        Some(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(px(HEAD))
                        .pl(px(T::S12))
                        .flex()
                        .items_center()
                        .gap(px(T::S8))
                        .text_size(px(T::CARD_TITLE))
                        .child(self.stand_glyph(stand, true, cx))
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(T::color(T::primary()))
                                .child(name),
                        )
                        .child(
                            div()
                                .text_color(T::color(T::muted()))
                                .child(count.to_string()),
                        ),
                )
                .children(rows)
                .when(cut || whole && count > most + 1, |d| {
                    let words = match whole {
                        true => t!("收起").to_owned(),
                        false => t!("还有 {n} 件", n = count - most),
                    };
                    d.child(
                        line(format!("manager-more-{stand:?}"))
                            .text_size(px(T::CARD_TITLE))
                            .text_color(T::color(T::muted()))
                            .child(words)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let whole = &mut this.overview.manager.whole;
                                if !whole.remove(&stand) {
                                    whole.insert(stand);
                                }
                                cx.notify();
                            })),
                    )
                }),
        )
    }

    fn ask_row(
        &self,
        ask: &ask::Ask,
        on: bool,
        at: u64,
        (room, window): (f32, &Window),
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let key = ask.key.clone();
        let age = fibo_core::time::age_at(ask.at, at);
        let room = room - T::S12 - f32::from(drawn(&age, AGE, window).width());
        line(format!("manager-ask-{}-{}", ask.key.task, ask.key.step))
            .aria_label(t!(
                "{title}：{question}",
                title = ask.flow.task.title,
                question = ask.question
            ))
            .when(on, |d| d.bg(soft()))
            .child(words(cut(&ask.question, room, window)))
            .child(aside(age))
            .on_click(cx.listener(move |this, _, _, cx| this.show_ask(Some(key.clone()), cx)))
            .into_any_element()
    }
    fn todo_row(&self, f: &Flow, stand: Stand, at: u64, cx: &Context<Self>) -> gpui::AnyElement {
        let id = f.task.id.clone();
        let on = self.overview.manager.open.as_ref() == Some(&id);
        let last = f.steps.iter().map(|s| s.at.at).max().unwrap_or(at);
        let ended = id.clone();
        line(format!("manager-todo-{id}"))
            .aria_label(t!("{title} 的步骤", title = f.task.title))
            .when(on, |d| d.bg(soft()))
            .when(stand != Stand::Moving, |d| {
                d.text_color(T::color(T::secondary()))
            })
            .child(words(f.task.title.clone()))
            .map(|d| match stand {
                Stand::Finished => d.child(
                    div().mr(px(-T::S8)).child(
                        pill(format!("manager-complete-{id}"), t!("完成").into())
                            .h(px(T::S20 + T::S6))
                            .px(px(T::S8))
                            .text_size(px(T::BODY_SIZE))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.complete_todo(&ended, cx);
                                cx.notify();
                            })),
                    ),
                ),
                Stand::Stopped => d.child(aside(fibo_core::time::age_at(last, at))),
                _ => d.child(chain(f)),
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                let again = this.overview.manager.open.as_ref() == Some(&id);
                this.open_steps((!again).then(|| id.clone()), cx);
            }))
            .into_any_element()
    }
}

fn line(id: String) -> gpui::Stateful<gpui::Div> {
    let place = id.clone();
    div()
        .id(gpui::SharedString::from(id))
        .debug_selector(move || place)
        .role(gpui::accesskit::Role::Button)
        .h(px(LINE))
        .w_full()
        .flex_shrink_0()
        .px(px(T::S12))
        .rounded(px(ROW_RADIUS))
        .flex()
        .items_center()
        .gap(px(T::S12))
        .text_size(px(ROW_TEXT))
        .text_color(T::color(T::primary()))
        .cursor_pointer()
        .hover(|s| s.bg(T::color(T::button_hover()).opacity(0.7)))
}
fn drawn(text: &str, size: f32, window: &Window) -> gpui::ShapedLine {
    let run = gpui::TextRun {
        len: text.len(),
        font: gpui::font(T::UI_FONT),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let system = window.text_system();
    system.shape_line(text.to_owned().into(), px(size), &[run], None)
}
/// A question to fit `room`. `truncate` goes by each character's width alone, where
/// full-width punctuation is narrower than in a line, and then its 「…」 is what gets cut off.
fn cut(text: &str, room: f32, window: &Window) -> String {
    let line = drawn(text, ROW_TEXT, window);
    if line.width() <= px(room) {
        return text.to_owned();
    }
    let room = px(room) - drawn("…", ROW_TEXT, window).width();
    let at = line.index_for_x(room).unwrap_or(text.len());
    format!("{}…", text[..at].trim_end())
}
fn words(text: String) -> gpui::Div {
    div().flex_1().min_w_0().truncate().child(text)
}
fn aside(text: String) -> gpui::Div {
    div()
        .flex_shrink_0()
        .text_size(px(AGE))
        .font_features(T::tabular())
        .text_color(T::color(T::muted()))
        .child(text)
}

fn hue(state: StepState) -> gpui::Hsla {
    match state {
        StepState::Done => T::color(T::secondary()),
        StepState::Asks => asking().0,
        StepState::Session(s) if s.blocked() || s.moving() => s.colors().0,
        _ => T::color(T::control()),
    }
}
/// The steps as dashes; a long todo's as shares of done, moving and left.
fn chain(f: &Flow) -> gpui::Div {
    let row = div()
        .w(px(CHAIN))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(CHAIN_H));
    let dash = |share: f32, hue| {
        div()
            .h(px(CHAIN_H))
            .flex_basis(px(0.))
            .flex_grow(share)
            .rounded(px(CHAIN_H / 2.))
            .bg(hue)
    };
    let steps = f.in_order();
    if steps.len() <= CHAIN_MOST {
        return row.children(steps.iter().map(|s| dash(1., hue(s.state))));
    }
    let lead = f.now().map_or(StepState::Behind, |s| s.state);
    let (done, all) = (f.done(), steps.len());
    row.when(done > 0, |d| {
        d.child(dash(done as f32, hue(StepState::Done)))
    })
    .child(dash((all as f32 / 8.).max(1.), hue(lead)))
    .child(dash((all - done) as f32, hue(StepState::Behind)))
}
