//! 总管's page: its conversation in the middle, where you hand out work and ask how it goes,
//! and beside it every todo it keeps, which can be put away. What waits for the user stands
//! just above the box they write in (`ask`), one at a time; a todo's steps open in the same
//! place (`item`). The steps are written with `fibo step`, by that conversation
//! (docs/decisions/2026-12-25-todo-steps.md), and where each stands is
//! `fibo_core::task_flow`'s to say. How the page came to look like this:
//! docs/decisions/2027-01-02-manager-chat-page.md.
use super::*;
use crate::ui::field::FieldEvent;
use crate::ui::widgets::soft;
use crate::workbench::layout::PaneAction;
use fibo_core::model::Manager;
use fibo_core::task_flow::{self, Flow, FlowStep, Stand, StepState};
use gpui::KeyDownEvent;
use std::time::{Duration, Instant};

mod approve;
mod ask;
mod chat;
mod compose;
mod item;
mod list;
mod notice;
mod say;
mod talk;
#[cfg(feature = "visual-test")]
mod visual;

const BAR: f32 = 44.;
/// Under this the page shows its conversation or the list, not both.
const BOTH: f32 = 820.;
/// What stands above the box, and the box.
const SOFT_RADIUS: f32 = 26.;
/// The same edge on both sides of a conversation narrower than its page.
const SIDE: f32 = 20.;

#[derive(Default)]
pub(in crate::workbench) struct ManagerPage {
    /// This is the page in front, not the board.
    pub(in crate::workbench) on: bool,
    pub(in crate::workbench) talk: talk::Talk,
    /// Made when first needed, and kept: what was read in and scrolled to stays.
    chat: Option<(Entity<chat::ManagerChat>, gpui::Subscription)>,
    compose: compose::Compose,
    asks: ask::Asks,
    /// The todo whose steps are open.
    open: Option<String>,
    /// The step of it whose words are open.
    step: Option<String>,
    /// In a window too narrow for both, the list is what shows.
    peek: bool,
    /// Groups of the list shown whole.
    whole: HashSet<Stand>,
    /// What is waited to be allowed, by terminal.
    approvals: HashMap<String, approve::Approving>,
    went_to: Option<WentTo>,
}

/// The conversation opened from here last and what it left open, until the user is back.
struct WentTo {
    session: String,
    open: Option<String>,
    step: Option<String>,
}

impl ManagerPage {
    fn chat(&self) -> Option<Entity<chat::ManagerChat>> {
        self.chat.as_ref().map(|(chat, _)| chat.clone())
    }
}

impl Workbench {
    /// The host has 总管: it keeps steps. One from before has neither.
    fn has_manager(&self) -> bool {
        self.workspace.task_steps.is_some()
    }
    /// 总管's page is what is in front, whatever it has to show.
    pub(in crate::workbench) fn manager_open(&self) -> bool {
        self.overview.manager.on
            && self.nav.overview()
            && self.tasks.form.is_none()
            && self.overview.cleanup.is_empty()
    }
    /// What needs the board (a card's drawer, a card pointed out) shows it for as long as
    /// that is open.
    pub(in crate::workbench) fn manager_shown(&self) -> bool {
        self.overview.manager.on && self.overview.drawer.is_none() && self.overview.here.is_none()
    }
    /// Nothing else of 鸟瞰 (a todo's own page, a list of what ended) is over it.
    pub(in crate::workbench) fn manager_in_front(&self) -> bool {
        self.manager_open() && self.manager_shown() && self.board_on_top()
    }
    /// The main column's width.
    fn page_width(&self, window: &Window) -> f32 {
        let sidebar = if self.hosts.embedded {
            self.hosts.beside.unwrap_or(0.)
        } else if self.sidebar.collapsed {
            0.
        } else {
            self.sidebar_width()
        };
        f32::from(window.viewport_size().width) - sidebar
    }
    /// Every todo it keeps, of the space the sidebar narrowed 鸟瞰 to when it did.
    fn manager_flows(&self, at: u64) -> Vec<Flow<'_>> {
        (task_flow::flows(&self.workspace, at).into_iter())
            .filter(|f| self.overview.includes_local_space(&f.task.space))
            .collect()
    }

    pub(in crate::workbench) fn manager_page(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let at = now();
        let flows = self.manager_flows(at);
        let asks = self.ask_queue(&flows, at);
        let wide = self.page_width(window) >= BOTH;
        let list = match wide {
            true => !self.sidebar.progress_folded,
            false => self.overview.manager.peek,
        };
        // Nothing to list yet: the first words have the page to themselves.
        let list = list && !(flows.is_empty() && self.talk_first());
        div()
            .id("manager-page")
            .debug_selector(|| "manager-page".into())
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .bg(T::surface(T::pane()))
            .track_focus(&self.overview.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                if key.key == "escape" && !key.modifiers.modified() {
                    this.step_back(cx);
                    cx.stop_propagation();
                }
            }))
            .child(self.manager_bar(&flows, &asks, (wide, list), cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(wide || !list, |d| {
                        d.child(self.talk_column(&flows, &asks, at, cx))
                    })
                    .when(list, |d| {
                        d.child(self.progress_list(&flows, &asks, wide, at, window, cx))
                    }),
            )
            .children(self.menu_backdrop(cx))
            .into_any_element()
    }

    /// Esc, here or in the box: closes what is open, then leaves. What was written stays.
    pub(in crate::workbench) fn step_back(&mut self, cx: &mut Context<Self>) {
        let page = &mut self.overview.manager;
        if page.compose.menu.take().is_some()
            || page.talk.again.take().is_some()
            || self.search.is_open()
        {
        } else if std::mem::take(&mut page.peek) {
            self.nav.pending_focus = true;
        } else if page.open.take().is_some() {
            page.step = None;
        } else if page.asks.stop_writing() {
            self.nav.pending_focus = true;
        } else if page.talk.terminal {
            self.show_talk_terminal(false, cx);
        } else {
            self.leave_overview(cx);
        }
        cx.notify();
    }

    fn manager_bar(
        &self,
        flows: &[Flow],
        asks: &[ask::Ask],
        (wide, list): (bool, bool),
        cx: &Context<Self>,
    ) -> gpui::Div {
        let moving = (flows.iter())
            .filter(|f| self.stands(f, asks) == Stand::Moving)
            .count();
        // Put away, the list still says whether to look.
        let counts = (!list).then_some([(Stand::NeedsYou, asks.len()), (Stand::Moving, moving)]);
        let counts = counts.into_iter().flatten().filter(|(_, n)| *n > 0);
        let word = match (list, wide) {
            (true, true) => t!("收起进度"),
            (true, false) => t!("看对话"),
            _ => t!("进度"),
        };
        div()
            .h(px(BAR))
            .flex_shrink_0()
            .relative()
            .flex()
            .items_center()
            .gap(px(T::S4))
            .pl(px(SIDE))
            .pr(px(T::S12))
            .text_size(px(T::BODY_SIZE))
            .child(
                div()
                    .text_size(px(chat::TEXT))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(T::color(T::primary()))
                    .child(self.manager_name(cx)),
            )
            .child(
                icon_button("manager-more", "icons/more.svg", t!("更多"))
                    .debug_selector(|| "manager-more".into())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.overview.manager.compose.toggle(compose::Menu::More);
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .when(
                !flows.is_empty() || self.overview.filter_space.is_some(),
                |d| {
                    d.child(
                        pill("manager-progress", String::new())
                            .aria_label(word)
                            .gap(px(T::S8))
                            .text_size(px(T::BODY_SIZE))
                            .children(counts.map(|(stand, n)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(T::S4))
                                    .child(self.stand_glyph(stand, false, cx))
                                    .child(n.to_string())
                            }))
                            .child(word)
                            .child(
                                gpui::svg()
                                    .path("icons/side-right.svg")
                                    .size(px(T::S14))
                                    .text_color(T::color(T::secondary())),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.show_progress(!list, wide, cx)
                            })),
                    )
                },
            )
            .children(self.more_menu(cx))
    }
    /// Its tab's name when it is another computer's, which this one only links to.
    fn manager_name(&self, cx: &Context<Self>) -> String {
        (self.workspace.tabs.iter().rev())
            .find(|tab| tab.space == MANAGER_SPACE && self.linked_manager())
            .map(|tab| self.tab_name(tab, cx))
            .unwrap_or_else(|| t!("总管").to_owned())
    }
    fn show_progress(&mut self, shown: bool, wide: bool, cx: &mut Context<Self>) {
        match wide {
            true => {
                self.sidebar.progress_folded = !shown;
                self.sidebar.save_progress();
            }
            false => self.overview.manager.peek = shown,
        }
        cx.notify();
    }
    /// A todo's steps in place of what waits for the user; None puts them away.
    fn open_steps(&mut self, task: Option<String>, cx: &mut Context<Self>) {
        let page = &mut self.overview.manager;
        (page.open, page.step, page.peek) = (task, None, false);
        // Both stand over the box, which its terminal has the place of.
        if page.talk.terminal {
            self.show_talk_terminal(false, cx);
        }
        cx.notify();
    }
    /// Opens a conversation by id, as the host lists it now.
    fn open_by_id(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.workspace.agent_sessions.iter().find(|s| s.id == id);
        if let Some(session) = session.cloned() {
            let page = &mut self.overview.manager;
            page.went_to = Some(WentTo {
                session: session.id.clone(),
                open: page.open.clone(),
                step: page.step.clone(),
            });
            self.open_session(&session, window, cx);
        }
    }
    /// On the pane of the conversation opened from here: the way back.
    pub(in crate::workbench) fn back_to_manager(
        &self,
        session: Option<&AgentSession>,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let from = self.overview.manager.went_to.as_ref()?;
        if session.is_none_or(|s| s.id != from.session) {
            return None;
        }
        let key = crate::keymap::current(cx)
            .chords(crate::keymap::Action::Manager)
            .first()
            .map(|c| c.display());
        let words = match key {
            Some(key) => format!("{}  {key}", t!("回到总管")),
            None => t!("回到总管").to_owned(),
        };
        Some(
            button("back-to-manager", t!("← 总管"))
                .debug_selector(|| "back-to-manager".into())
                .aria_label(words.clone())
                .flex_shrink_0()
                .pane_action()
                .bg(T::color(T::selection()))
                .text_color(T::color(T::primary()))
                .tooltip(diagnostics::tip(vec![words]))
                // Beside what the pane is dragged by.
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, _, cx| this.show_manager(cx))),
        )
    }

    /// Where a todo stands here. One just answered, or written to in the turn 总管 is in
    /// now, is being seen to, though nobody works on a step of it yet.
    fn stands(&self, f: &Flow, asks: &[ask::Ask]) -> Stand {
        let told = || {
            let w = &self.workspace;
            let Manager::Up {
                session: Some(s), ..
            } = w.manager()
            else {
                return false;
            };
            let turn = (w.content.get(&s.id)).filter(|_| status_of(w, s).moving());
            turn.is_some_and(|c| f.steps.iter().any(|s| s.at.at >= c.turn_started_at()))
        };
        match f.stand() {
            Stand::NeedsYou if asks.iter().all(|a| a.key.task != f.task.id) => Stand::Moving,
            Stand::Stopped if told() => Stand::Moving,
            stand => stand,
        }
    }
    /// The mark of a group of todos.
    fn stand_glyph(&self, stand: Stand, turns: bool, cx: &Context<Self>) -> gpui::AnyElement {
        match stand {
            Stand::NeedsYou => self.step_glyph(StepState::Asks, cx),
            Stand::Moving => self.running_glyph(turns, cx),
            Stand::Stopped => mark("icons/half.svg", T::color(T::muted())),
            Stand::Finished => self.step_glyph(StepState::Done, cx),
        }
    }
    fn step_glyph(&self, state: StepState, cx: &Context<Self>) -> gpui::AnyElement {
        match state {
            StepState::Done => mark("icons/disc-check.svg", T::color(T::muted())),
            StepState::Behind | StepState::Unassigned => {
                mark("icons/dashed.svg", T::color(T::muted()))
            }
            StepState::Waits => mark("icons/clock.svg", T::color(T::secondary())),
            StepState::Gone => mark("icons/half.svg", T::color(T::muted())),
            StepState::Asks => mark("icons/target.svg", asking().0),
            StepState::Session(s) if s.blocked() && s != Status::Error => {
                mark("icons/target.svg", s.colors().0)
            }
            StepState::Session(Status::Running) => self.running_glyph(true, cx),
            StepState::Session(s) => div()
                .size(px(GLYPH))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(dot(s))
                .into_any_element(),
        }
    }
    fn running_glyph(&self, turns: bool, cx: &Context<Self>) -> gpui::AnyElement {
        const ARC: &str = "icons/arc-thin.svg";
        let hue = Status::Running.colors().0;
        let layer = crate::workbench::redraw::Layer::Frame;
        let arc = (turns.then(|| self.turning_mark(Status::Running, ARC, GLYPH, layer, cx)))
            .flatten()
            .unwrap_or_else(|| mark(ARC, hue));
        div()
            .relative()
            .size(px(GLYPH))
            .flex_shrink_0()
            .child(mark("icons/ring.svg", hue.opacity(0.25)))
            .child(div().absolute().top_0().left_0().child(arc))
            .into_any_element()
    }
}

/// Dot and ink of what asks the user something: the color a session that asks has.
fn asking() -> (gpui::Hsla, gpui::Hsla) {
    let (dot, ink, _) = Status::Waiting.colors();
    (dot, ink)
}

const GLYPH: f32 = 14.;
fn mark(icon: &'static str, hue: gpui::Hsla) -> gpui::AnyElement {
    gpui::svg()
        .path(icon)
        .size(px(GLYPH))
        .flex_shrink_0()
        .text_color(hue)
        .into_any_element()
}
/// A rounded button with words in it, quiet until the pointer is over it.
fn pill(id: impl Into<gpui::SharedString>, text: String) -> gpui::Stateful<gpui::Div> {
    capsule(id, text).hover(|s| s.bg(T::color(T::button_hover())))
}
/// `pill` without what the pointer does to it, which can be said once.
fn capsule(id: impl Into<gpui::SharedString>, text: String) -> gpui::Stateful<gpui::Div> {
    let id: gpui::SharedString = id.into();
    let place = id.to_string();
    div()
        .id(id)
        .debug_selector(move || place)
        .role(gpui::accesskit::Role::Button)
        .h(px(T::ROW + T::S4))
        .px(px(T::S10))
        .flex_shrink_0()
        .flex()
        .items_center()
        .rounded(px((T::ROW + T::S4) / 2.))
        .text_size(px(T::CARD_TITLE))
        .text_color(T::color(T::primary()))
        .cursor_pointer()
        .when(!text.is_empty(), |d| d.aria_label(text.clone()).child(text))
}
/// `pill` as the one thing to do here.
fn strong(id: &'static str, text: &str) -> gpui::Stateful<gpui::Div> {
    capsule(id, text.into())
        .px(px(T::S16))
        .bg(T::color(T::accent()))
        .text_color(T::color(T::on_accent()))
        .font_weight(gpui::FontWeight::MEDIUM)
        .hover(|s| s.bg(T::color(T::accent()).opacity(0.86)))
}
/// The gray plate everything above the box stands on, but what waits for the user.
fn plate() -> gpui::Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .rounded(px(SOFT_RADIUS))
        .bg(soft())
}

#[cfg(all(test, feature = "visual-test"))]
mod tests;
