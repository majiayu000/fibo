//! 总管's conversation as chat. A view of its own: it is drawn again when a message arrives or
//! the user opens one, not on every frame of the window, and only the rows in sight are laid
//! out. What it shows is fetched by `load`; what is said from here is sent by `compose`.
use crate::ui::markdown;
use crate::ui::theme::Theme as T;
use crate::ui::widgets::{label, soft};
use gpui::{AnyElement, Context, ListAlignment, ListState, Render, Window, div, prelude::*, px};
use std::collections::HashSet;

mod load;
mod rows;
use rows::{Row, Segment, Turn};

pub(super) const WIDTH: f32 = 720.;
pub(super) const TEXT: f32 = 15.;
const INSET: f32 = 22.;
const BETWEEN: f32 = 22.;
const HEAD: f32 = 26.;
const ICON: f32 = 19.;
const ICON_SLOT: f32 = 22.;
/// A paste of the user's own shows its beginning.
const LONG: usize = 600;
const LONG_LINES: usize = 8;
/// Kept laid out above and below what is in sight.
const SPARE: f32 = 400.;

/// Something said from here, until the conversation's log has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workbench) struct Outgoing {
    pub(in crate::workbench) id: u64,
    pub(in crate::workbench) text: String,
    pub(in crate::workbench) at: u64,
    pub(in crate::workbench) state: Going,
    /// The conversation it was typed into; None before one of its own was known.
    pub(in crate::workbench) to: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workbench) enum Going {
    /// Its conversation is not there yet.
    Waiting,
    Sending,
    /// In its terminal. `queued`: it was working, and reads it when that is done.
    Sent {
        queued: bool,
    },
    /// Why it did not go.
    Refused(String),
    /// Nothing was typed: these words nobody sent are in its box.
    Held {
        words: String,
        instance: String,
    },
    /// It may have arrived; sending it again could say it twice.
    Unsure(String),
}

pub(in crate::workbench) enum ChatEvent {
    /// The top of what is loaded is in sight.
    Older,
    Again(u64),
    /// With the words already in its box.
    Join(u64),
    /// Back into the box.
    Rewrite(u64),
    Terminal,
}
impl gpui::EventEmitter<ChatEvent> for ManagerChat {}

pub(in crate::workbench) struct ManagerChat {
    /// Oldest first; the last is the conversation there is now.
    segments: Vec<Segment>,
    outgoing: Vec<Outgoing>,
    /// How many were sent from here, for their ids.
    sent: u64,
    rows: Vec<Row>,
    list: ListState,
    /// Turns whose work is shown, and long messages shown whole.
    opened: HashSet<String>,
    /// The day it was last drawn for: 今天 is another day tomorrow.
    day: i64,
    /// Where loading stands (`load`).
    loading: load::Loading,
}

impl ManagerChat {
    pub(in crate::workbench) fn new(cx: &mut Context<Self>) -> Self {
        let list = ListState::new(0, ListAlignment::Bottom, px(SPARE));
        let view = cx.weak_entity();
        list.set_scroll_handler(move |event, _, cx| {
            if event.visible_range.start < 3 {
                view.update(cx, |_, cx| cx.emit(ChatEvent::Older)).ok();
            }
        });
        Self {
            segments: vec![],
            outgoing: vec![],
            sent: 0,
            rows: vec![],
            list,
            opened: HashSet::new(),
            day: fibo_core::time::day(fibo_core::time::now()),
            loading: Default::default(),
        }
    }
    /// After anything it shows changed.
    fn lay(&mut self, cx: &mut Context<Self>) {
        self.segments.iter_mut().for_each(Segment::read_new);
        let rows = rows::rows(&self.segments, &self.outgoing, fibo_core::time::day);
        if let Some((gone, new)) = rows::changed(&self.rows, &rows) {
            self.list.splice(gone, new);
            self.rows = rows;
            cx.notify();
        }
    }
    pub(in crate::workbench) fn outgoing(&self) -> &[Outgoing] {
        &self.outgoing
    }
    /// Something more to say, sent by `say`.
    pub(super) fn send(&mut self, text: String, at: u64, cx: &mut Context<Self>) {
        self.sent += 1;
        self.outgoing.push(Outgoing {
            id: self.sent,
            text,
            at,
            state: Going::Waiting,
            to: None,
        });
        self.lay(cx);
    }
    /// What became of one of them.
    pub(super) fn settle(
        &mut self,
        id: u64,
        change: impl FnOnce(&mut Outgoing),
        cx: &mut Context<Self>,
    ) {
        if let Some(out) = self.outgoing.iter_mut().find(|o| o.id == id) {
            change(out);
            self.lay(cx);
        }
    }
    /// One of them back, to be written again.
    pub(super) fn take(&mut self, id: u64, cx: &mut Context<Self>) -> Option<Outgoing> {
        let at = self.outgoing.iter().position(|o| o.id == id)?;
        let out = self.outgoing.remove(at);
        self.lay(cx);
        Some(out)
    }
    pub(in crate::workbench) fn show_last(&mut self) {
        self.list.scroll_to_end();
    }
    fn toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.opened.remove(key) {
            self.opened.insert(key.to_owned());
        }
        if let Some(at) = self.rows.iter().position(|r| r.key() == Some(key)) {
            self.list.splice(at..at + 1, 1);
        }
        cx.notify();
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(at) else {
            return div().into_any_element();
        };
        let shown = match row {
            Row::Day(at) => between(day_word(*at)),
            Row::Fresh(_) => between(t!("从这里开始是新的对话").into()),
            Row::Mine { key, text } => self.mine(key, text, cx),
            Row::Auto {
                key,
                tag,
                text,
                whole,
                at,
            } => self.auto(key, (tag, text), whole.as_deref(), *at, cx),
            Row::Turn(turn) => self.turn_row(turn, cx),
            Row::Sending(out) => sending(out, cx),
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(WIDTH))
                    .px(px(INSET))
                    .pb(px(BETWEEN))
                    .when(at == 0, |d| d.pt(px(T::S12)))
                    .child(shown),
            )
            .into_any_element()
    }
    fn mine(&self, key: &str, text: &str, cx: &mut Context<Self>) -> gpui::Div {
        let long = text.chars().count() > LONG || text.lines().count() > LONG_LINES * 2;
        let whole = self.opened.contains(key);
        let id = key.to_owned();
        bubble(text.to_owned(), long && !whole).when(long, |d| {
            let words = if whole { t!("收起") } else { t!("展开") };
            d.child(
                small(format!("chat-long-{key}"), words)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(&id, cx))),
            )
        })
    }
    /// A program's words, a line across; the rest of them under it once clicked.
    fn auto(
        &self,
        key: &str,
        (tag, text): (&str, &str),
        whole: Option<&str>,
        at: u64,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let line = auto(tag, text, at);
        let Some(whole) = whole else {
            return line;
        };
        let (id, open) = (key.to_owned(), self.opened.contains(key));
        div()
            .flex()
            .flex_col()
            .gap(px(T::S8))
            .child(
                line.id(gpui::SharedString::from(format!("chat-auto-{key}")))
                    .debug_selector(|| "manager-chat-auto".into())
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(format!("{tag} {text}"))
                    .cursor_pointer()
                    .hover(|s| s.text_color(T::color(T::secondary())))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(&id, cx))),
            )
            .when(open, |d| d.child(aside().child(whole.to_owned())))
    }
    fn turn_row(&self, turn: &Turn, cx: &mut Context<Self>) -> gpui::Div {
        let open = self.opened.contains(&turn.key);
        let (id, source) = (turn.key.clone(), turn.source.clone());
        let group = gpui::SharedString::from(format!("chat-turn-{}", turn.key));
        let hue = turn.agent.brand_color().map(T::color);
        let mark = crate::workbench::board::agent_mark_in(
            turn.agent,
            &turn.name,
            hue.unwrap_or(T::color(T::secondary())),
            ICON,
        );
        div()
            .group(group.clone())
            .flex()
            .gap(px(T::S14))
            .child(
                div()
                    .w(px(ICON_SLOT))
                    .h(px(HEAD))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(mark),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(T::S8))
                    .child(
                        div()
                            .h(px(HEAD))
                            .mb(px(-T::S6))
                            .flex()
                            .items_center()
                            .gap(px(T::S8))
                            .text_size(px(T::BODY_SIZE))
                            .text_color(T::color(T::secondary()))
                            .child(turn.name.clone())
                            .child(
                                div()
                                    .text_color(T::color(T::muted()))
                                    .child(fibo_core::time::hour(turn.at)),
                            )
                            .child(div().flex_1())
                            .when(!source.is_empty(), |d| {
                                d.child(
                                    div().invisible().group_hover(group, |s| s.visible()).child(
                                        small(format!("chat-copy-{id}"), t!("复制")).on_click(
                                            move |_, _, cx| {
                                                cx.write_to_clipboard(
                                                    gpui::ClipboardItem::new_string(source.clone()),
                                                );
                                            },
                                        ),
                                    ),
                                )
                            }),
                    )
                    .when(!turn.work.is_empty(), |d| {
                        d.child(self.work(turn, open, cx))
                            .when(open, |d| d.child(notes(&turn.work.notes)))
                    })
                    .children(turn.said.iter().enumerate().map(|(i, blocks)| {
                        markdown::view::view(blocks, &format!("{}-{i}", turn.key), TEXT)
                    }))
                    .when(turn.stopped, |d| {
                        d.child(label(t!("你让它停在了这里")).text_size(px(T::BODY_SIZE)))
                    }),
            )
    }
    /// What it did before it answered, in a line; a click shows what it said meanwhile.
    fn work(&self, turn: &Turn, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = turn.key.clone();
        let folds = !turn.work.notes.is_empty();
        let took = (turn.work.took > 0).then(|| fibo_core::time::span_label(turn.work.took));
        let line = div()
            .h(px(HEAD))
            .flex()
            .items_center()
            .gap(px(T::S8))
            .text_size(px(T::BODY_SIZE))
            .text_color(T::color(T::muted()))
            .child(turn.work.line())
            .children(took);
        if !folds {
            return line.into_any_element();
        }
        div()
            .flex()
            .child(
                line.id(gpui::SharedString::from(format!("chat-work-{id}")))
                    .debug_selector(|| "manager-chat-work".into())
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(turn.work.line())
                    .ml(px(-T::S10))
                    .px(px(T::S10))
                    .rounded(px(HEAD / 2.))
                    .cursor_pointer()
                    .hover(|s| s.bg(T::color(T::button_hover())))
                    .child(
                        gpui::svg()
                            .path(if open {
                                "icons/chevron-down.svg"
                            } else {
                                "icons/chevron-right.svg"
                            })
                            .size(px(T::S10))
                            .text_color(T::color(T::muted())),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(&id, cx))),
            )
            .into_any_element()
    }
}
impl Row {
    fn key(&self) -> Option<&str> {
        match self {
            Self::Mine { key, .. } | Self::Auto { key, .. } => Some(key),
            Self::Turn(turn) => Some(&turn.key),
            Self::Day(_) | Self::Fresh(_) | Self::Sending(_) => None,
        }
    }
}

fn day_word(at: u64) -> String {
    fibo_core::time::day_label(at, fibo_core::time::now())
}
fn between(text: String) -> gpui::Div {
    div()
        .flex()
        .justify_center()
        .child(label(text).text_color(T::color(T::muted())))
}
fn small(id: String, text: &'static str) -> gpui::Stateful<gpui::Div> {
    crate::ui::widgets::button(gpui::SharedString::from(id), text)
        .h(px(T::S20 + T::S2))
        .px(px(T::S6))
        .text_color(T::color(T::secondary()))
}
fn bubble(text: String, cut: bool) -> gpui::Div {
    div().flex().flex_col().items_end().gap(px(T::S4)).child(
        div()
            .max_w(gpui::relative(0.78))
            .min_w_0()
            .px(px(T::S16))
            .py(px(T::S8))
            .rounded(px(T::S20))
            .bg(soft())
            .text_size(px(TEXT))
            .line_height(gpui::relative(1.6))
            .text_color(T::color(T::primary()))
            .when(cut, |d| d.line_clamp(LONG_LINES).text_ellipsis())
            .child(text),
    )
}
/// A program's words: a line across, its tag first.
fn auto(tag: &str, text: &str, at: u64) -> gpui::Div {
    let line = || {
        div()
            .flex_1()
            .min_w(px(T::S20))
            .h(px(T::BORDER_WIDTH))
            .bg(T::color(T::border()))
    };
    div()
        .flex()
        .items_center()
        .gap(px(T::S8))
        .text_size(px(T::MONO_SIZE))
        .text_color(T::color(T::muted()))
        .child(line())
        .child(
            div()
                .flex_shrink_0()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(T::color(T::secondary()))
                .child(tag.to_owned()),
        )
        .child(div().min_w_0().truncate().child(text.to_owned()))
        .child(div().flex_shrink_0().child(fibo_core::time::hour(at)))
        .child(line())
}
fn aside() -> gpui::Div {
    div()
        .ml(px(T::S2))
        .pl(px(T::S14))
        .border_l(px(T::S2))
        .border_color(T::color(T::border()))
        .flex()
        .flex_col()
        .gap(px(T::S4))
        .text_size(px(T::CARD_TITLE))
        .line_height(gpui::relative(1.55))
        .text_color(T::color(T::secondary()))
}
fn notes(notes: &[String]) -> gpui::Div {
    aside().children(notes.iter().map(|note| {
        div()
            .min_w_0()
            .child(markdown::words(&markdown::parse(note)))
    }))
}
fn sending(out: &Outgoing, cx: &mut Context<ManagerChat>) -> gpui::Div {
    let id = out.id;
    let under = |text: String| {
        label(text)
            .text_size(px(T::MONO_SIZE))
            .text_color(T::color(T::muted()))
    };
    let does = |key: &'static str, text: &'static str, event: fn(u64) -> ChatEvent| {
        small(format!("chat-{key}-{id}"), text)
            .debug_selector(move || format!("manager-chat-{key}"))
            .text_color(T::color(T::primary()))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(event(id))))
    };
    let row = || {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(T::S6))
    };
    let note = match &out.state {
        Going::Waiting => row().child(under(t!("它准备好就发").into())),
        Going::Sending => row().child(under(t!("正在发送…").into())),
        Going::Sent { queued: true } => row().child(under(t!("排着，它做完手上这步就看").into())),
        Going::Sent { queued: false } => row(),
        Going::Refused(why) => row()
            .child(under(why.clone()).text_color(crate::ui::tone::Tone::Danger.ink()))
            .child(does("again", t!("再发"), ChatEvent::Again))
            .child(does("rewrite", t!("改写"), ChatEvent::Rewrite)),
        Going::Held { words, .. } => {
            let words = fibo_core::content::short(words, 24);
            row()
                .child(under(t!("终端里还有没发的「{words}」", words)))
                .child(does("join", t!("接在后面一起发"), ChatEvent::Join))
                .child(does("look", t!("看终端"), |_| ChatEvent::Terminal))
        }
        Going::Unsure(why) => row()
            .child(under(why.clone()).text_color(crate::ui::tone::Tone::Warn.ink()))
            .child(does("look", t!("看终端"), |_| ChatEvent::Terminal))
            .child(does("rewrite", t!("改写"), ChatEvent::Rewrite)),
    };
    bubble(out.text.clone(), false).child(note)
}

impl Render for ManagerChat {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Past midnight every 今天 above is wrong.
        let today = fibo_core::time::day(fibo_core::time::now());
        if std::mem::replace(&mut self.day, today) != today {
            self.list.remeasure();
        }
        div()
            .size_full()
            .debug_selector(|| "manager-chat".into())
            .child(
                gpui::list(
                    self.list.clone(),
                    cx.processor(|this, at, _, cx| this.row(at, cx)),
                )
                .size_full(),
            )
    }
}
