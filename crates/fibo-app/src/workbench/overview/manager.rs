//! 总管's page: every todo that was cut into steps, who has each step and what waits for what,
//! with the conversation that hands the work out beside it (`talk`). It has its own way in, the
//! title row's 总管. The steps are written with `fibo step`, by that conversation
//! (docs/decisions/2026-12-25-todo-steps.md), and where each stands is
//! `fibo_core::task_flow`'s to say.
use super::*;
use fibo_core::task_flow::{self, Flow, FlowBox, FlowStep, StepState};

mod detail;
mod flow;
mod grid;
mod handover;
#[cfg(feature = "visual-test")]
#[path = "../visual/handover.rs"]
mod handover_scenes;
mod talk;
mod talk_view;

/// Beside the flow: what the todo is.
const HEAD: f32 = 256.;
const HEAD_GAP: f32 = 24.;
/// Under this the flow gets the whole width, and what the todo is stands over it.
const FLOW_MIN: f32 = 480.;
/// With more todos than this, the ones that go on without you take a line each.
const FULL: usize = 6;
const FOLDED: f32 = 42.;
const TODO_TITLE: f32 = 15.;
/// The slot of the mark and the Agent's icon before a step's words.
const SLOT: f32 = 12.;
/// A folded todo's chain says where it stands, not every column of a long one.
const CHAIN: usize = 8;
/// A line's title and marks in a column too narrow for `HEAD` beside the steps: what it says
/// needs the room more.
const HEAD_NARROW: f32 = 176.;
const CHAIN_NARROW: usize = 5;

#[derive(Default)]
pub(in crate::workbench) struct ManagerPage {
    /// This is the page in front, not the board.
    pub(in crate::workbench) on: bool,
    /// Its conversation, beside the steps.
    pub(in crate::workbench) talk: talk::Talk,
    /// The step whose words are open: todo and step name.
    selected: Option<(String, String)>,
    /// Todos whose finished first steps are shown one by one.
    unfolded: HashSet<String>,
    /// Todos opened from their one line.
    opened: HashSet<String>,
    scroll: gpui::ScrollHandle,
    /// Where each todo stands in the list, for a click that leads to another one.
    places: std::cell::RefCell<Vec<String>>,
}

impl Workbench {
    /// The host has 总管: it keeps steps. One from before has neither.
    fn has_manager(&self) -> bool {
        self.workspace.task_steps.is_some()
    }
    /// The steps are what is drawn. What needs the board (a card's drawer, a card pointed out)
    /// shows it for as long as that is open.
    pub(in crate::workbench) fn manager_shown(&self) -> bool {
        self.overview.manager.on && self.overview.drawer.is_none() && self.overview.here.is_none()
    }
    /// Esc closes the open step first. False when none was, or another page is over it.
    pub(in crate::workbench) fn close_step(&mut self) -> bool {
        self.board_on_top()
            && self.manager_shown()
            && self.overview.manager.selected.take().is_some()
    }
    /// 鸟瞰's page under the title row, or 总管's steps in its place.
    pub(in crate::workbench) fn overview_body(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        match self.manager_shown() {
            true => self.manager_page(window, cx),
            false => self.board_body_content(window, cx),
        }
    }
    /// 总管's conversation beside `page`, whichever of its pages that is.
    pub(in crate::workbench) fn beside_talk(
        &self,
        page: gpui::Stateful<gpui::Div>,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let row = div().flex_1().min_h_0().flex();
        let main = self.page_width(window);
        let talk = (self.manager_open().then(|| self.talk_width(main))).flatten();
        let Some(width) = talk else {
            return row.child(page);
        };
        let alone = width >= main;
        row.when(!alone, |d| d.child(page)).child(
            self.talk_view(alone, cx)
                .flex_shrink_0()
                .when(alone, |d| d.flex_1().min_w_0())
                .when(!alone, |d| d.w(px(width))),
        )
    }

    fn manager_page(&self, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let at = now();
        let all = task_flow::flows(&self.workspace, at);
        let anywhere = !all.is_empty();
        let flows: Vec<Flow> = (all.into_iter())
            .filter(|f| self.overview.includes_local_space(&f.task.space))
            .collect();
        *self.overview.manager.places.borrow_mut() =
            flows.iter().map(|f| f.task.id.clone()).collect();
        let main = self.page_width(window);
        let page = main - self.talk_width(main).unwrap_or(0.) - T::OVERVIEW_X * 2.;
        let beside = page - HEAD - HEAD_GAP >= FLOW_MIN;
        let room = grid::room(if beside { page - HEAD - HEAD_GAP } else { page });
        let many = flows.len() > FULL;
        let last = flows.len().saturating_sub(1);
        let bands: Vec<gpui::AnyElement> = (flows.iter().enumerate())
            .map(|(i, f)| {
                let folds = many && !f.needs_you() && !f.finished();
                let open = self.overview.manager.opened.contains(&f.task.id);
                let band = match folds && !open {
                    true => self.folded_band(f, beside, at, cx),
                    false => self.band(f, beside, room, folds, at, cx),
                };
                band.when(i < last, |d| {
                    d.border_b(px(T::BORDER_WIDTH))
                        .border_color(T::color(T::border()))
                })
                .into_any_element()
            })
            .collect();
        let empty = bands.is_empty();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.manager_header(cx))
            .children(
                flows
                    .iter()
                    .find_map(|f| self.step_detail(f, at, cx))
                    .map(|detail| {
                        div()
                            .id("manager-detail-scroll")
                            .debug_selector(|| "manager-detail".into())
                            .mx(px(T::OVERVIEW_X))
                            .max_h(px(f32::from(window.viewport_size().height) * 0.35))
                            .flex_shrink_0()
                            .overflow_y_scroll()
                            .child(detail)
                    }),
            )
            .child(
                div()
                    .id("manager-todos")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.overview.manager.scroll)
                    .px(px(T::OVERVIEW_X))
                    .pb(px(T::S20 * 2.))
                    .children(bands)
                    .when(empty, |d| d.child(self.manager_empty(anywhere)))
                    .children(self.unsplit_line(empty, at, cx)),
            )
    }

    fn manager_header(&self, cx: &Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(T::S10))
            .px(px(T::OVERVIEW_X))
            .pt(px(T::S20))
            .pb(px(T::S6))
            .child(
                div()
                    .text_size(px(T::TITLE))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(T::color(T::primary()))
                    .child(t!("进度")),
            )
            .child(div().flex_1())
            .children(self.space_scope(cx))
            .when(
                self.overview.manager.talk.hidden && self.has_manager(),
                |d| {
                    d.child(
                        button("manager-talk-again", t!("跟总管说"))
                            .debug_selector(|| "manager-talk-again".into())
                            .text_color(T::color(T::secondary()))
                            .on_click(cx.listener(|this, _, _, cx| this.hide_talk(false, cx))),
                    )
                },
            )
    }
    /// The space the sidebar narrowed 鸟瞰 to, and the way out of it.
    fn space_scope(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        let name = self.board_space_name()?;
        Some(crate::workbench::filters::track().child(self.space_segment(name, cx)))
    }

    /// The words under a page with no steps on it.
    fn manager_empty(&self, anywhere: bool) -> gpui::Div {
        let elsewhere = (self.overview.filter_space.as_ref()).is_some_and(|f| f.host.is_some());
        let words = if !self.has_manager() {
            t!("后台还是旧版，还没有总管。点标题行的「后台有更新」更新后再来。")
        } else if elsewhere {
            t!("这里只有这台电脑的待办；那台电脑上的要在那边看。")
        } else if anywhere {
            t!("这个空间还没有分成步骤的待办。")
        } else {
            t!("总管把活派出去后，每件事分成哪几步、谁在做、谁等谁，会列在这里。")
        };
        div()
            .pt(px(T::S20))
            .max_w(px(T::CLEANUP_PAGE_WIDTH))
            .text_size(px(T::CARD_TITLE))
            .line_height(gpui::relative(1.6))
            .text_color(T::color(T::secondary()))
            .child(words)
    }
    /// Todos nobody cut into steps are not lost: they are on the board.
    fn unsplit_line(&self, empty: bool, at: u64, cx: &Context<Self>) -> Option<gpui::Div> {
        let count = (fibo_core::status::unfinished_todos(&self.workspace, at).into_iter())
            .filter(|t| self.workspace.steps(&t.id).is_empty())
            .filter(|t| self.overview.includes_local_space(&t.space))
            .count();
        (count > 0).then(|| {
            div()
                .flex()
                .pt(px(if empty { T::S20 } else { T::S12 }))
                .child(
                    button(
                        "manager-unsplit",
                        t!("还有 {count} 个待办没有分成步骤，在鸟瞰里", count),
                    )
                    .px_0()
                    .text_color(T::color(T::secondary()))
                    .on_click(cx.listener(|this, _, _, cx| this.show_overview(cx))),
                )
        })
    }

    fn band(
        &self,
        f: &Flow,
        beside: bool,
        room: usize,
        folds: bool,
        at: u64,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let id = &f.task.id;
        let unfolded = self.overview.manager.unfolded.contains(id);
        let room = if f.columns.len() == 1 { 1 } else { room };
        let grid = grid::Grid::new(f, |on| task_flow::met(&self.workspace, on), room, unfolded);
        let refold = (grid.folds && unfolded).then(|| {
            let id = id.clone();
            button(format!("manager-refold-{id}"), t!("收起前面做好的"))
                .h(px(T::SEGMENT_HEIGHT))
                .px_0()
                .text_color(T::color(T::muted()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.overview.manager.unfolded.remove(&id);
                    cx.notify();
                }))
        });
        div()
            .flex()
            .when(!beside, |d| d.flex_col().gap(px(T::S12)))
            .when(beside, |d| d.gap(px(HEAD_GAP)))
            .py(px(T::S16))
            .child(
                self.band_head(f, folds, cx)
                    .when(beside, |d| d.w(px(HEAD)).flex_shrink_0()),
            )
            .child(
                div()
                    .when(beside, |d| d.flex_1())
                    .min_w_0()
                    .child(self.flow_view(f, grid, at, cx))
                    .children(refold.map(|b| div().flex().child(b)))
                    .children(self.asks_of(f, cx)),
            )
    }
    fn band_head(&self, f: &Flow, folds: bool, cx: &Context<Self>) -> gpui::Div {
        let id = f.task.id.clone();
        let space = (self.workspace.spaces.iter().find(|s| s.id == f.task.space))
            .map_or(String::new(), |s| s.name.clone());
        let note = (self.workspace.task_logs.get(&id)).and_then(|log| log.notes.last());
        let open = id.clone();
        let source = id.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(T::S4))
            .child(
                div()
                    .id(gpui::SharedString::from(format!("manager-todo-{id}")))
                    .role(gpui::accesskit::Role::Button)
                    .debug_selector({
                        let id = id.clone();
                        move || format!("manager-todo-{id}")
                    })
                    .aria_label(t!("打开待办 {title}", title = f.task.title))
                    .text_size(px(TODO_TITLE))
                    .line_height(gpui::relative(1.4))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(T::color(T::primary()))
                    .line_clamp(3)
                    .text_ellipsis()
                    .cursor_pointer()
                    .hover(|s| s.text_color(T::color(T::link())))
                    .child(f.task.title.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.go(Navigate::Task(open.clone()), cx);
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S6))
                    .text_size(px(T::SMALL))
                    .text_color(T::color(T::muted()))
                    .child(self.space_dot(&f.task.space, 8.))
                    .child(div().min_w_0().truncate().child(space))
                    // One step is all there is to see beside it.
                    .when(f.steps.len() > 1, |d| {
                        d.child("·").child(div().flex_shrink_0().child(t!(
                            "{len} 步做好 {done} 步",
                            len = f.steps.len(),
                            done = f.done()
                        )))
                    })
                    .when(folds, |d| {
                        d.child(
                            button(format!("manager-fold-{id}"), t!("收起"))
                                .h(px(T::S20))
                                .px(px(T::S4))
                                .text_color(T::color(T::muted()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.overview.manager.opened.remove(&id);
                                    cx.notify();
                                })),
                        )
                    }),
            )
            // What it came to stands with 标记完成 once every step is done.
            .children(note.filter(|_| !f.finished()).map(|note| {
                div()
                    .id(gpui::SharedString::from(format!("manager-note-{source}")))
                    .debug_selector({
                        let source = source.clone();
                        move || format!("manager-note-{source}")
                    })
                    .cursor_pointer()
                    .hover(|s| s.text_color(T::color(T::link())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.go(Navigate::Task(source.clone()), cx)
                    }))
                    .text_size(px(T::SMALL))
                    .line_height(gpui::relative(1.5))
                    .text_color(T::color(T::secondary()))
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(note.text.clone())
            }))
    }
    /// A todo that goes on by itself, when there are too many to draw whole.
    fn folded_band(&self, f: &Flow, wide: bool, at: u64, cx: &Context<Self>) -> gpui::Div {
        let (head, marks, gap) = match wide {
            true => (HEAD, CHAIN, HEAD_GAP),
            false => (HEAD_NARROW, CHAIN_NARROW, T::S12),
        };
        let id = f.task.id.clone();
        let step = f.now();
        // One width for every line, so what they say starts at one place.
        let mut chain = div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap(px(T::S4))
            .w(px(marks as f32 * (SLOT + T::S4)));
        let from = f.columns.len().saturating_sub(marks);
        for column in &f.columns[from..] {
            let states = column.iter().filter_map(|b| match b {
                FlowBox::Step(i) => Some(&f.steps[*i]),
                FlowBox::Elsewhere(_) => None,
            });
            chain = chain.children(
                task_flow::most_pressing(states).map(|step| self.step_glyph(step.state, cx)),
            );
        }
        let clock = step.and_then(|s| self.step_clock(s, at, cx));
        div().child(
            div()
                .id(gpui::SharedString::from(format!("manager-line-{id}")))
                .debug_selector({
                    let id = id.clone();
                    move || format!("manager-line-{id}")
                })
                .role(gpui::accesskit::Role::Button)
                .aria_label(t!("展开 {title}", title = f.task.title))
                .h(px(FOLDED))
                .mx(px(-T::S12))
                .px(px(T::S12))
                .rounded(px(T::SEGMENT_RADIUS))
                .flex()
                .items_center()
                .gap(px(gap))
                .cursor_pointer()
                .child(
                    div()
                        .w(px(head))
                        .flex_shrink_0()
                        .truncate()
                        .text_size(px(TODO_TITLE))
                        .text_color(T::color(T::primary()))
                        .child(f.task.title.clone()),
                )
                .child(chain)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        // GPUI measures a long Chinese line a little short of what it draws:
                        // without this the 「…」 falls outside.
                        .pr(px(T::S12))
                        .truncate()
                        .text_size(px(T::SMALL))
                        .text_color(T::color(T::secondary()))
                        .children(step.map(|s| {
                            let line = match s.behind(&self.workspace) {
                                Some(on) => t!("等「{step}」", step = on.step),
                                None => s.line(&self.workspace),
                            };
                            t!("{step}：{line}", step = s.at.name, line = line)
                        })),
                )
                .children(clock)
                .hover(|s| s.bg(T::color(T::button_hover())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.overview.manager.opened.insert(id.clone());
                    cx.notify();
                })),
        )
    }

    fn toggle_step(&mut self, step: &(String, String), cx: &mut Context<Self>) {
        let selected = &mut self.overview.manager.selected;
        *selected = (selected.as_ref() != Some(step)).then(|| step.clone());
        cx.notify();
    }

    /// Opens a conversation by id, as the host lists it now.
    fn open_by_id(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.workspace.agent_sessions.iter().find(|s| s.id == id);
        if let Some(session) = session.cloned() {
            self.open_session(&session, window, cx);
        }
    }
    /// Leads to a step, which may be in another todo further down or folded.
    fn select_step(&mut self, task: &str, step: Option<&str>, cx: &mut Context<Self>) {
        let page = &mut self.overview.manager;
        page.opened.insert(task.to_owned());
        page.selected = step.map(|step| (task.to_owned(), step.to_owned()));
        let place = page.places.borrow().iter().position(|id| id == task);
        if let Some(place) = place {
            page.scroll.scroll_to_item(place);
        }
        cx.notify();
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub fn visual_manager(&mut self, step: Option<(&str, &str)>, cx: &mut Context<Self>) {
        self.show_manager(cx);
        self.overview.manager.selected = step.map(|(t, s)| (t.to_owned(), s.to_owned()));
        cx.notify();
    }
}

#[cfg(all(test, feature = "visual-test"))]
mod tests;
