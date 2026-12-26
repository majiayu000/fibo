//! 鸟瞰 as a board (Keepline repo, specs/overview-kanban/kanban.html): one column per
//! thing you might do next, left to right in the order work moves; what waits on you or
//! failed has its own column, 要你处理 (decided 11-02: five columns, the inbox variant is
//! not done). Each card carries one colored mark, its space's gradient; everything else
//! stays neutral so the status colors read first.
use super::*;
use crate::ui::icons::agent_icon;
use fibo_core::model::Agent;
use gpui::{
    Animation, AnimationExt, Hsla, Transformation, linear_color_stop, linear_gradient, relative,
    svg,
};
use std::time::Duration;

mod composer;
pub(super) use composer::{BoardQuick, FreshTodo};
mod card;
mod column;
pub(super) mod heading;
mod motion;
mod order;
pub(in crate::workbench) use motion::{BoardBodyView, BoardMarks, BoardMotionView};
use order::{card_tier, order_indexed};
mod pill;
pub(super) mod remote;
use pill::{name_pill, pill};

use fibo_core::status_group::needs_order;
pub(super) use fibo_core::status_group::{Column, column as column_of};

pub(super) fn history_title() -> &'static str {
    t!("稍后再看与已结束")
}

/// Output changes the subtitle, never the position of a running turn. A turn
/// without a known start stays below timed turns until its start is known.
fn board_time(w: &Workspace, s: &AgentSession, column: Column) -> u64 {
    if column == Column::Running {
        w.content
            .get(&s.id)
            .and_then(|c| c.running_since())
            .unwrap_or(0)
    } else {
        w.session_updated(s)
    }
}

/// Each column keeps GPUI's measured item heights and its own scroll anchor.
pub(super) struct ColumnList {
    pub(super) state: gpui::ListState,
    ids: Vec<String>,
    revision: u64,
}
impl ColumnList {
    fn sync(&mut self, ids: &[String], revision: u64) {
        let prefix = self.ids.iter().zip(ids).take_while(|(a, b)| a == b).count();
        let suffix = self.ids[prefix..]
            .iter()
            .rev()
            .zip(ids[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        if prefix + suffix != self.ids.len() || self.ids.len() != ids.len() {
            // A list at its top stays there: a splice moves the top along with its first
            // item, which would leave a card that just arrived above the view.
            let top = self.state.logical_scroll_top();
            let at_top = top.item_ix == 0 && top.offset_in_item == px(0.);
            self.state
                .splice(prefix..self.ids.len() - suffix, ids.len() - prefix - suffix);
            if at_top {
                self.state.scroll_to(gpui::ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
            }
            self.ids = ids.to_vec();
        }
        if self.revision != revision {
            self.state.remeasure_items(0..self.state.item_count());
            self.revision = revision;
        }
    }
}
/// Four-color gradients for a space's avatar, picked by its id so a space keeps its look.
/// No pure red or orange as a base: those belong to 出错 and 等你回答.
pub(super) fn mesh_index(seed: &str) -> usize {
    seed.bytes().fold(2166136261u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(16777619)
    }) as usize
        % T::BOARD_MESHES.len()
}
/// A round avatar in the space's gradient: three fading washes over a base, each layer
/// rounded itself since content masks are square.
pub(super) fn mesh(index: usize, size: f32) -> gpui::Div {
    let [a, b, c, base] = T::BOARD_MESHES[index % T::BOARD_MESHES.len()];
    let wash = |hex: u32, angle: f32, reach: f32| {
        let solid = T::color(hex);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .rounded_full()
            .bg(linear_gradient(
                angle,
                linear_color_stop(solid, 0.),
                linear_color_stop(solid.opacity(0.), reach),
            ))
    };
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .rounded_full()
        .bg(T::color(base))
        .child(wash(a, 135., 0.62))
        .child(wash(b, 225., 0.58))
        .child(wash(c, 0., 0.6))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded_full()
                .border(px(T::BORDER_WIDTH))
                .border_color(gpui::white().opacity(0.12)),
        )
}

/// A branch's kind from its prefix, colored like a label: feat, fix, perf, docs...
fn branch_hue(branch: &str) -> Option<u32> {
    Some(match branch.split('/').next()? {
        "feat" | "feature" => T::BRANCH_FEAT,
        "fix" | "hotfix" | "bugfix" => T::BRANCH_FIX,
        "perf" => T::BRANCH_PERF,
        "docs" | "copy" | "style" => T::BRANCH_DOCS,
        "ops" | "ci" | "chore" | "build" => T::BRANCH_OPS,
        "refactor" | "test" | "db" => T::BRANCH_REFACTOR,
        _ => return None,
    })
}

const PILL: f32 = T::BOARD_PILL;
const COLUMN_MIN: f32 = T::BOARD_COLUMN_MIN;
const CARD_GAP: f32 = T::BOARD_CARD_SPACING;
const AVATAR: f32 = T::BOARD_AVATAR;
const MARK: f32 = T::BOARD_MARK;
const HEAD_ICON: f32 = T::BOARD_HEAD_ICON;

/// The CLI's mark: in its own color when it has one (`Agent::brand_color`), else in
/// `color`; its initial when it has no mark.
pub(super) fn agent_mark(agent: Agent, color: Hsla) -> gpui::AnyElement {
    named_mark(agent, agent.name(), color)
}
pub(super) fn named_mark(agent: Agent, name: &str, color: Hsla) -> gpui::AnyElement {
    let color = agent.brand_color().map(T::color).unwrap_or(color);
    agent_mark_in(agent, name, color, MARK)
}

/// The CLI's mark at `size`, all in `color`, its own color or not.
pub(super) fn agent_mark_in(agent: Agent, name: &str, color: Hsla, size: f32) -> gpui::AnyElement {
    match agent_icon(agent) {
        Some(path) => svg()
            .path(path)
            .size(px(size))
            .flex_shrink_0()
            .text_color(color)
            .into_any_element(),
        None => div()
            .min_w(px(size))
            .flex()
            .justify_center()
            .text_size(px(T::CHIP_SIZE))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color)
            .child(name.chars().next().unwrap_or('?').to_string())
            .into_any_element(),
    }
}

/// How long it has waited, as four rising bars that fill and warm up with the wait.
fn wait_bars(waited: u64, hue: Hsla) -> gpui::Div {
    let filled = match waited {
        0..300 => 1,
        300..1800 => 2,
        1800..3600 => 3,
        _ => 4,
    };
    let lit = if filled >= 3 {
        hue
    } else {
        T::color(T::secondary())
    };
    div()
        .size(px(PILL))
        .flex_shrink_0()
        .flex()
        .items_end()
        .justify_center()
        .gap(px(T::BOARD_BAR_GAP))
        .pb(px(T::BOARD_BAR_INSET))
        .rounded(px(T::BOARD_BAR_FRAME_RADIUS))
        .border(px(T::BORDER_WIDTH))
        .border_color(T::color(T::card_border()))
        .children((0..4).map(|i| {
            div()
                .w(px(T::BOARD_BAR_WIDTH))
                .h(px(T::BOARD_BAR_BASE + T::BOARD_BAR_STEP * i as f32))
                .rounded(px(T::BOARD_BAR_RADIUS))
                .bg(if i < filled {
                    lit
                } else {
                    T::color(T::border())
                })
        }))
}

impl Workbench {
    pub(super) fn column_icon(
        &self,
        column: Column,
        animate: bool,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        if column == Column::Running
            && animate
            && let Some(arc) = self.turning_mark(
                Status::Running,
                "icons/arc.svg",
                HEAD_ICON,
                crate::workbench::redraw::Layer::Frame,
                cx,
            )
        {
            return div()
                .relative()
                .size(px(HEAD_ICON))
                .flex_shrink_0()
                .child(
                    svg()
                        .path("icons/ring.svg")
                        .size(px(HEAD_ICON))
                        .text_color(Status::Running.colors().0.opacity(0.25)),
                )
                .child(div().absolute().top_0().left_0().child(arc))
                .into_any_element();
        }
        if column == Column::Needs
            && animate
            && let Some(probe) = self.halo_probe(Status::Waiting.colors().0)
        {
            return div()
                .relative()
                .size(px(HEAD_ICON))
                .flex_shrink_0()
                .child(probe)
                .child(
                    svg()
                        .path("icons/target.svg")
                        .size(px(HEAD_ICON))
                        .text_color(Status::Waiting.colors().0),
                )
                .into_any_element();
        }
        animated_column_icon(column, animate)
    }
}
fn animated_column_icon(column: Column, animate: bool) -> gpui::AnyElement {
    let icon =
        |path: &'static str, color: Hsla| svg().path(path).size(px(HEAD_ICON)).text_color(color);
    let frame = || div().relative().size(px(HEAD_ICON)).flex_shrink_0();
    let overlay = |e: gpui::AnyElement| div().absolute().top_0().left_0().child(e);
    if column == Column::Running {
        return frame()
            .child(icon(
                "icons/ring.svg",
                Status::Running.colors().0.opacity(0.25),
            ))
            .child(overlay(
                icon("icons/arc.svg", Status::Running.colors().0).into_any_element(),
            ))
            .into_any_element();
    }
    if !animate && column == Column::Needs {
        return icon("icons/target.svg", Status::Waiting.colors().0).into_any_element();
    }
    match column {
        Column::Todo => icon("icons/dashed.svg", T::color(T::muted())).into_any_element(),
        Column::Stale => icon("icons/dashed.svg", Status::Stale.colors().0).into_any_element(),
        Column::Review => icon("icons/half.svg", Status::Paused.colors().0).into_any_element(),
        Column::Running => unreachable!("handled above"),
        Column::Needs => {
            // A halo that grows from the target and fades, once per HALO.
            let hue = Status::Waiting.colors().0;
            let t = super::pace::phase(HALO);
            let k = 0.7 + 0.8 * t;
            frame()
                .child(overlay(
                    icon("icons/ring.svg", hue.opacity(0.7 * (1. - t)))
                        .with_transformation(Transformation::scale(gpui::size(k, k)))
                        .into_any_element(),
                ))
                .child(icon("icons/target.svg", hue))
                .into_any_element()
        }
        Column::Done => frame()
            .rounded_full()
            .bg(Status::Closed.colors().0)
            .flex()
            .items_center()
            .justify_center()
            .child(icon("icons/check.svg", T::color(T::terminal_bg())))
            .into_any_element(),
    }
}

impl Workbench {
    /// Spaces take the gradients in their sidebar order, so the first six never share one;
    /// a session outside every space hashes its key.
    pub(super) fn space_mesh(&self, space: &str) -> usize {
        self.workspace
            .spaces
            .iter()
            .position(|s| s.id == space)
            .unwrap_or_else(|| mesh_index(space))
    }
    pub(super) fn board_sessions(&self, now: u64) -> Vec<(Column, &AgentSession)> {
        heading::board_sessions_in(&self.workspace, now, |s| {
            self.matches_filter(s) && self.overview.agent.is_none_or(|a| a == s.runtime)
        })
    }
    fn board_todos(&self) -> Vec<&Task> {
        // A todo belongs to no Agent, so filtering by one leaves it in place.
        (fibo_core::status::unfinished_todos(&self.workspace, now()).into_iter())
            .filter(|t| self.overview.includes_local_space(&t.space) && !self.overview.changed_only)
            .collect()
    }
    /// One column's sessions in board order.
    pub(super) fn column_sessions(&self, c: Column, at: u64) -> Vec<&AgentSession> {
        let mut list: Vec<_> = self
            .board_sessions(at)
            .into_iter()
            .filter(|(col, _)| *col == c)
            .map(|(_, s)| s)
            .collect();
        self.sort_column(c, &mut list);
        list
    }
    pub(super) fn sort_column(&self, c: Column, list: &mut [&AgentSession]) {
        // What blocks an Agent comes before a finished turn to check, then what has waited
        // longest; elsewhere the latest comes first.
        if c == Column::Needs {
            list.sort_by_key(|s| {
                (
                    needs_order(status_of(&self.workspace, s)),
                    self.session_updated(s),
                )
            });
        } else {
            list.sort_by_key(|s| {
                (
                    std::cmp::Reverse(board_time(&self.workspace, s, c)),
                    (c == Column::Running).then_some(&s.id),
                )
            });
        }
    }
    pub(super) fn board_view(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        // Isolate 20 Hz board motion from the board body, sidebar, and tab strip (R8).
        // When `running_spin` is enabled, the body renders uncached so `Layer::Frame`
        // turning marks re-register on each `Turning` step.
        let (body, motion) = match self.board_views() {
            Some((body_view, motion_view)) => {
                let body = if crate::ui::running_spin::current(cx) {
                    div().size_full().child(body_view).into_any_element()
                } else {
                    body_view
                        .cached(gpui::StyleRefinement::default().size_full())
                        .into_any_element()
                };
                (body, Some(motion_view.into_any_element()))
            }
            None => (self.board_body_content(window, cx).into_any_element(), None),
        };
        div()
            .id("overview-scroll")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(body)
            .children(motion)
            .children(self.lift_view(cx))
            .children(self.drawer_view(cx))
            .children(self.ci_fix_view(cx))
            .children(self.toast_view(cx))
    }

    pub(super) fn board_body_content(&self, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let at = now();
        // One pass over all sessions collects both the header's Agent filter counts and
        // each board column's local sessions without rescanning 2000 sessions twice.
        // A selected Agent remains clickable even when the new space has no matches.
        let mut agent_counts: Vec<_> = self
            .overview
            .agent
            .into_iter()
            .map(|a| (a, 0usize))
            .collect();
        let mut count_agent = |agent| match agent_counts.iter_mut().find(|(a, _)| *a == agent) {
            Some((_, n)) => *n += 1,
            None => agent_counts.push((agent, 1)),
        };
        let mut sessions: Vec<(Column, &AgentSession)> = Vec::new();
        let mut grouped: HashMap<Column, Vec<(usize, &AgentSession)>> = HashMap::new();
        let mut stale = 0usize;
        for (idx, s) in self.workspace.agent_sessions.iter().enumerate() {
            let s = &**s;
            if !self.matches_filter(s) || self.session_hidden(s).is_some() {
                continue;
            }
            if s.outcome.needs_review(at) {
                count_agent(s.runtime);
            }
            if self.overview.agent.is_none_or(|a| a == s.runtime)
                && let Some(col) = column_of(&self.workspace, s, at)
            {
                if col == Column::Stale {
                    stale += 1;
                }
                sessions.push((col, s));
                grouped.entry(col).or_default().push((idx, s));
            }
        }
        let todos = self.board_todos();
        let remote = self.remote_cards(cx, count_agent);
        let open = heading::unfinished_on(&sessions, &remote);
        stale += remote.iter().filter(|r| r.column == Column::Stale).count();
        let empty = sessions.is_empty()
            && remote.is_empty()
            && todos.is_empty()
            && self.workspace.quiet_spaces.is_empty();
        let task_indices: rustc_hash::FxHashMap<&str, usize> = self
            .workspace
            .tasks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id.as_str(), i))
            .collect();
        let todo_ids: Vec<String> = todos.iter().map(|t| t.id.clone()).collect();
        let todo_indices: Vec<Option<usize>> = todos
            .iter()
            .map(|t| task_indices.get(t.id.as_str()).copied())
            .collect();
        let mut columns = vec![
            self.column(
                Column::Todo,
                todo_ids.len(),
                self.card_list(Column::Todo, todo_ids, todo_indices, cx),
                None,
                crate::ui::window_active(window),
                cx,
            )
            .into_any_element(),
        ];
        let mut shown = vec![Column::Running, Column::Needs, Column::Review, Column::Done];
        if self.overview.show_stale {
            shown.push(Column::Stale);
        }
        for c in shown {
            let list = grouped.remove(&c).unwrap_or_default();
            if c == Column::Running && !list.is_empty() {
                self.tick_turn(cx);
            }
            let (mut ids, mut indices, active) = self.mixed_ids_indexed(c, &list, &remote);
            if c == Column::Done {
                let mut done: Vec<(usize, &Task)> = self
                    .workspace
                    .tasks
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, t)| {
                        self.workspace.task_outcomes.get(&t.id) == Some(&Outcome::Completed)
                            && self.overview.includes_local_space(&t.space)
                    })
                    .collect();
                done.sort_by_key(|(_, t)| {
                    let log = self.workspace.task_logs.get(&t.id);
                    std::cmp::Reverse(log.and_then(|l| l.closed).unwrap_or(0))
                });
                let done_len = done.len();
                let mut next_ids = Vec::with_capacity(done_len + ids.len());
                let mut next_indices = Vec::with_capacity(done_len + indices.len());
                for (ws_idx, t) in done {
                    next_ids.push(format!("todo:{}", t.id));
                    next_indices.push(Some(ws_idx));
                }
                next_ids.append(&mut ids);
                next_indices.append(&mut indices);
                ids = next_ids;
                indices = next_indices;
            }
            // Only this column's own sessions are read, on frames that already draw them.
            let review = (c == Column::Needs).then(|| {
                (
                    list.iter().any(|(_, s)| self.session_reviewable(s)),
                    remote.as_slice(),
                )
            });
            let count = match c {
                Column::Running | Column::Needs => active,
                _ => ids.len(),
            };
            let column = self.column(
                c,
                count,
                self.card_list(c, ids, indices, cx),
                review,
                crate::ui::window_active(window),
                cx,
            );
            columns.push(self.shaking(c, column));
        }
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .font_features(super::diagnostics::tabular())
            .children(self.board_top(open, stale, empty, agent_counts, cx))
            .when_some(self.error.clone(), |d, error| {
                d.child(
                    div()
                        .px(px(T::OVERVIEW_X))
                        .pb(px(T::S8))
                        .text_color(Tone::Danger.ink())
                        .child(error),
                )
            })
            .child({
                let spot = self.overview.spots.board.clone();
                gpui::canvas(move |bounds, _, _| spot.set(bounds), |_, _, _, _| ())
                    .absolute()
                    .size_full()
            })
            .child(
                div()
                    .id("board")
                    .on_drop(
                        cx.listener(|this, _: &super::board_drawer::DraggedCard, _, cx| {
                            this.drop_off_board(cx)
                        }),
                    )
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(T::S14))
                    .px(px(T::OVERVIEW_X))
                    .pb(px(T::S16))
                    .overflow_x_scroll()
                    .track_scroll(&self.overview.column_scroll)
                    .children(columns),
            )
    }
    /// A filtered empty board offers the selected space's Agent. Without a filter
    /// it offers the Agent of the workbench Esc would return to.
    fn board_agent(&self, cx: &gpui::App) -> Option<(Agent, String)> {
        let host = match &self.overview.filter_space {
            Some(space) => space.host.as_deref(),
            None => self.hosts.behind_board.as_deref(),
        };
        let owner = self.sidebar_source(host, cx)?;
        let first = owner.first_agent();
        owner
            .host
            .has_agent(first)
            .then(|| (first, owner.host.agent_name(first)))
    }

    pub(crate) fn enter_board_start_space(&mut self, cx: &mut Context<Self>) -> Option<Agent> {
        let (first, _) = self.board_agent(cx)?;
        if let Some(space) = self.overview.filter_space.clone() {
            self.show_space(&space, cx);
        } else {
            self.leave_overview(cx);
        }
        Some(first)
    }

    fn board_header(
        &self,
        open: heading::Unfinished,
        stale: usize,
        empty: bool,
        agents: Vec<(Agent, usize)>,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let chips = self
            .agent_filters(agents, cx)
            .into_iter()
            .map(|(agent, n, name)| {
                let on = self.overview.agent == Some(agent);
                let dim = self.overview.agent.is_some() && !on;
                div()
                    .id(gpui::SharedString::from(format!(
                        "agent-filter-{}",
                        agent.key()
                    )))
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(gpui::SharedString::from(t!("只看 {name}", name)))
                    .h(px(T::SEGMENT_HEIGHT))
                    .pl(px(T::S6))
                    .pr(px(T::S8))
                    .flex()
                    .items_center()
                    .gap(px(T::S6))
                    .rounded(px(T::SEGMENT_RADIUS))
                    .border(px(T::BORDER_WIDTH))
                    .border_color(T::color(if on { T::control() } else { T::card_border() }))
                    .when(on, |d| d.bg(T::color(T::raised())))
                    .when(dim, |d| d.opacity(0.5))
                    .text_size(px(T::SMALL))
                    .text_color(T::color(if on { T::primary() } else { T::body() }))
                    .cursor_pointer()
                    .hover(|s| s.border_color(T::color(T::control())))
                    .child(named_mark(agent, &name, T::color(T::secondary())))
                    .child(name)
                    .child(div().text_color(T::color(T::muted())).child(n.to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.overview.agent = if this.overview.agent == Some(agent) {
                            None
                        } else {
                            Some(agent)
                        };
                        cx.notify();
                    }))
            });
        let link = |id: &'static str, text: String| {
            button(id, text)
                .h(px(T::SEGMENT_HEIGHT))
                .px(px(T::S8))
                .text_color(T::color(T::secondary()))
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(T::S10))
            .px(px(T::OVERVIEW_X))
            .pt(px(T::S20))
            .pb(px(T::S14))
            .child(
                div()
                    .text_size(px(T::TITLE))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(T::color(T::primary()))
                    .child(if self.overview.welcome {
                        t!("欢迎回来")
                    } else {
                        t!("鸟瞰全部")
                    }),
            )
            .child(
                // An empty board says what lands in these columns, not just 「0 个」.
                label(if empty {
                    t!("还没有会话：在终端里运行 claude 或 codex，它们会按进度出现在下面几列 · Esc 回到工作区").to_owned()
                } else {
                    heading::heading_words(open)
                })
                .text_color(T::color(T::muted())),
            )
            .when_some(empty.then(|| self.board_agent(cx)).flatten(), |d, (_, name)| {
                d.child(div().w(px(T::S8))).child(
                    link(
                        "board-start",
                        t!("开一个 {name}", name),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let Some(first) = this.enter_board_start_space(cx) else { return; };
                        this.on_shown(cx, |w, cx| {
                            if w.agent_missing(first) {
                                w.say_not_installed(first, cx);
                            } else {
                                w.run_agent_here(first, cx);
                            }
                        });
                    })),
                )
            })
            .child(div().w(px(T::S8)))
            .children(chips)
            .child(div().flex_1())
            .when(stale > 0 || self.overview.show_stale, |d| {
                d.child(
                    link(
                        "board-stale",
                        if self.overview.show_stale {
                            t!("收起很久没动 {stale}", stale)
                        } else {
                            t!("很久没动 {stale}", stale)
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.overview.show_stale = !this.overview.show_stale;
                        cx.notify();
                    })),
                )
            })
            .child(
                link("board-closed", history_title().into()).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.overview.show_closed = true;
                        cx.notify();
                    },
                )),
            )
            .child(self.navigation_filters(cx))
    }
}

fn card_frame(id: gpui::SharedString) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(gpui::accesskit::Role::Button)
        .relative()
        .flex_shrink_0()
        .px(px(T::S12))
        .py(px(T::S10))
        .rounded(px(T::CARD_RADIUS))
        .bg(T::color(T::popover()))
        .border(px(T::BORDER_WIDTH))
        .border_color(T::color(T::card_border()))
        .flex()
        .flex_col()
        .gap(px(T::BOARD_CARD_GAP))
        .cursor_pointer()
        .hover(|s| s.border_color(T::color(T::control())))
}
fn card_title(text: impl Into<gpui::SharedString>) -> gpui::Div {
    div()
        .text_size(px(T::CARD_TITLE))
        .line_height(relative(1.4))
        .text_color(T::color(T::primary()))
        .line_clamp(2)
        .text_ellipsis()
        .child(text.into())
}
/// A card's one line of what it waits on.
fn card_quote(text: impl Into<gpui::SharedString>) -> gpui::Div {
    div()
        .text_size(px(T::SMALL))
        .text_color(T::color(T::secondary()))
        .line_clamp(1)
        .text_ellipsis()
        .child(text.into())
}
/// A long update stays one line tall. Read the rest without opening the session.
fn session_quote(column: Column, text: String) -> gpui::AnyElement {
    if column != Column::Running || text == t!("等待进度更新") {
        return card_quote(text).into_any_element();
    }
    let detail = fibo_core::content::short(&text, 240);
    card_quote(text)
        .id("running-progress")
        .tooltip(diagnostics::tip_lines(vec![diagnostics::TipLine::Text(
            detail,
        )]))
        .into_any_element()
}

/// One turn of the running column's arc, and one pass of a working card's comet.
pub(super) const SWEEP: Duration = Duration::from_millis(2400);
/// One pulse of 要你处理's halo.
pub(super) const HALO: Duration = Duration::from_millis(2000);
/// The board's motion advances 20 times a second in its own overlay view (`board/motion.rs`),
/// leaving the cached board body, sidebar, and tab strip untouched on each tick.
pub(super) const MOTION_STEP: Duration = Duration::from_millis(50);
pub(super) static MOTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
mod tests;

/// The terminal style draws the board on the window's gray, the standard one on white.
fn app_style(cx: &gpui::App) -> bool {
    crate::ui::style::current(cx) == crate::ui::style::Style::Terminal
}
fn board_surface(terminal: bool) -> fn() -> u32 {
    if terminal { T::app } else { T::pane }
}
