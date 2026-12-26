//! The left column: spaces, the current space's sessions and its (folded) todos.
use super::sidebar_list::Listed;
use super::sidebar_wasm::{CLOSED_SHOWN, Closed};
use super::*;
use std::cmp::Reverse;
mod space_edit;
mod space_menu;
mod todos;
mod view;

pub(super) use fibo_core::status_group::rank as sidebar_rank;
/// A closed session the sidebar still counts: no outcome yet and not gone quiet past
/// the stale days; older ones wait in the overview's 很久没动.
pub(super) fn closed_recently(w: &Workspace, s: &AgentSession) -> bool {
    s.outcome.needs_review(now()) && status_of(w, s) != Status::Stale
}

/// One machine's selection, before the layout decides how much history to show.
#[derive(Default)]
pub(super) struct SidebarSessions<'a> {
    pub pinned: Vec<Listed<'a>>,
    pub open: Vec<Listed<'a>>,
    closed: Vec<(&'a AgentSession, u64, usize)>,
}

impl<'a> SidebarSessions<'a> {
    pub fn len(&self) -> usize {
        self.pinned.len() + self.open.len()
    }

    pub fn closed_count(&self, owner: &Workbench) -> usize {
        self.closed
            .iter()
            .filter(|(s, ..)| closed_recently(&owner.workspace, s))
            .count()
    }

    /// Only the newest rows need status, but the heading counts every match.
    pub fn recent_closed(&mut self, owner: &Workbench) -> Closed<'a> {
        let total = self.closed.len();
        let order = |&(_, at, i): &(&AgentSession, u64, usize)| (Reverse(at), i);
        let head = if total > CLOSED_SHOWN {
            self.closed
                .select_nth_unstable_by_key(CLOSED_SHOWN, order)
                .0
        } else {
            &mut self.closed[..]
        };
        head.sort_unstable_by_key(order);
        Closed {
            total,
            rows: head
                .iter()
                .map(|&(s, ..)| owner.listed_session(s))
                .collect(),
        }
    }
}

impl Workbench {
    fn listed_session<'a>(&self, s: &'a AgentSession) -> Listed<'a> {
        let (g, attention) = session_status(&self.workspace, &self.attention.unseen, s);
        (s, g, attention)
    }

    /// Filter before the history cutoff, and order live rows by the time they
    /// display. A running turn's start stays still while it prints.
    pub(super) fn sidebar_sessions(&self, only: Option<&str>) -> SidebarSessions<'_> {
        let mut closed = Vec::new();
        let mut open = Vec::new();
        for (i, s) in self
            .workspace
            .agent_sessions
            .iter()
            .map(|s| &**s)
            .enumerate()
        {
            if self.session_hidden(s).is_some()
                || only.is_some_and(|id| self.workspace.session_space(s) != Some(id))
            {
                continue;
            }
            if self.session_closed(s) {
                closed.push((s, self.session_updated(s), i));
            } else if self.session_open(s) {
                open.push((self.listed_session(s), i));
            }
        }
        open.sort_by_key(|((s, g, attention), i)| {
            (
                sidebar_rank(*g, *attention),
                Reverse(self.row_time(s, *g)),
                Reverse(*i),
            )
        });
        let pins = self.pins();
        let (mut pinned, open): (Vec<_>, Vec<_>) =
            open.into_iter().map(|(l, _)| l).partition(|(s, ..)| {
                s.terminal.as_ref().is_some_and(|t| pins.contains(t))
                    && live_terminal(&self.workspace, s).is_some()
            });
        pinned.sort_by_key(|(s, g, _)| Reverse(self.row_time(s, *g)));
        SidebarSessions {
            pinned,
            open,
            closed,
        }
    }

    fn local_sidebar_space(&self) -> Option<&str> {
        if self.sidebar.preset().all_spaces() {
            self.space_filter()
        } else {
            Some(&self.nav.space)
        }
    }

    /// The closed-terminal page belongs to one workbench. Pass the column's
    /// filter explicitly: an embedded workbench's own sidebar is not visible.
    pub(super) fn show_closed(
        &mut self,
        host: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let space = match host {
            None => self.local_sidebar_space().map(str::to_owned),
            Some(host) => self
                .machine_index(host)
                .and_then(|i| self.machine_space_of(i))
                .map(|s| s.id),
        };
        if self
            .on_sidebar_owner(host, cx, |owner, cx| {
                owner.show_overview(cx);
                owner.overview.closed_only = true;
                owner.overview.changed_only = false;
                owner.overview.show_closed = false;
                owner.overview.filter_space = space.map(SpaceFilter::local);
            })
            .is_some()
        {
            self.show_sidebar_owner(host, window, cx);
        }
    }
    /// The space 会话优先 is narrowed to, while that space still exists.
    pub(super) fn space_filter(&self) -> Option<&str> {
        self.sidebar.filtered_space(None).filter(|f| {
            self.workspace.spaces.iter().any(|s| s.id == *f) && !self.workspace.space_quiet(f)
        })
    }
    /// A chip narrows its own list. On the board the same press filters cards
    /// without replacing the tab underneath. A second press clears either filter.
    pub(super) fn click_space_chip(&mut self, target: SpaceFilter, cx: &mut Context<Self>) {
        if target.host.is_none() {
            self.set_machine_scope(None);
        }
        if self.board_in_front() {
            self.filter_board_space(target, cx);
        } else if self.sidebar.toggle_filter(target.clone()) {
            self.show_space(&target, cx);
        }
        self.sidebar.motion.arrive_plain();
        cx.notify();
    }
    pub(super) fn clear_space_filter(&mut self, cx: &mut Context<Self>) {
        if self.board_in_front() {
            self.overview.filter_space = None;
        }
        self.sidebar.space_filter = None;
        cx.notify();
    }
    /// A chip and an empty board's start button open the very same tab. Peek
    /// is a preference for terminals, never a reason to leave a space unopened.
    pub(super) fn show_space(&mut self, target: &SpaceFilter, cx: &mut Context<Self>) {
        if self
            .on_sidebar_owner(target.host.as_deref(), cx, |owner, cx| {
                owner.open_space_tab(&target.id, cx);
            })
            .is_none()
        {
            return;
        }
        if let Some(host) = &target.host {
            self.draw_host(host.clone(), cx);
        }
        cx.notify();
    }
    /// A space's two colors on a round dot, as the 鸟瞰 board shows spaces.
    pub(super) fn space_dot(&self, id: &str, size: f32) -> gpui::Div {
        Self::space_dot_at(self.space_mesh(id), size)
    }
    fn space_dot_at(mesh: usize, size: f32) -> gpui::Div {
        let [from, to] = T::space_tile(mesh);
        div()
            .size(px(size))
            .flex_shrink_0()
            .rounded_full()
            .bg(gpui::linear_gradient(
                135.,
                gpui::linear_color_stop(T::color(from), 0.),
                gpui::linear_color_stop(T::color(to), 1.),
            ))
    }
    /// The row's name and color come from the same space as its chip. A
    /// filtered list already names that space above the rows.
    pub(super) fn row_space_tag<'a>(
        &'a self,
        there: Option<&'a super::sidebar_machines::MachineRow>,
        id: &str,
    ) -> Option<(&'a str, usize)> {
        let owner = match there {
            Some(r) if self.sidebar.filtered_space(Some(&r.host)) != Some(id) => r.from,
            None if self.space_filter().is_none() => self,
            _ => return None,
        };
        let space = owner.workspace.spaces.iter().find(|s| s.id == id)?;
        Some((&space.name, owner.space_mesh(id)))
    }
    pub(super) fn space_tag(mesh: usize, name: &str) -> gpui::Div {
        use crate::ui::theme::Flat as F;
        div()
            .flex_shrink_0()
            .max_w(px(F::TAG_MAX))
            .flex()
            .items_center()
            .gap(px(F::CHIP_GAP))
            .child(Self::space_dot_at(mesh, F::TAG_DOT))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(T::UI_FONT)
                    .text_size(px(F::TAG))
                    .line_height(px(F::LINE_SMALL))
                    .text_color(T::color(F::third()))
                    .child(name.to_owned()),
            )
    }

    /// Whether a space is the one shown; over the overview the spaces are its filter.
    fn space_active(&self, id: &str) -> bool {
        if self.board_in_front() {
            self.overview.local_space() == Some(id)
        } else {
            self.nav.space == id
        }
    }
    fn filter_board_space(&mut self, target: SpaceFilter, cx: &mut Context<Self>) {
        // Terminal cleanup and hidden automation remain on their own workbench.
        if target.host.is_some() {
            self.overview.closed_only = false;
            self.overview.show_hidden = false;
        }
        let again = self.overview.filter_space.as_ref() == Some(&target);
        self.overview.filter_space = (!again).then_some(target);
        self.sidebar.space_filter = self.overview.filter_space.clone();
        self.go(Navigate::Space, cx);
    }

    pub(super) fn pick_space(&mut self, id: &str, cx: &mut Context<Self>) {
        let target = SpaceFilter::local(id.into());
        if self.board_in_front() {
            self.filter_board_space(target, cx);
        } else {
            self.show_space(&target, cx);
        }
    }

    pub(super) fn open_space_tab(&mut self, id: &str, cx: &mut Context<Self>) {
        self.hosts.go = None;
        self.leave_host(cx);
        self.select_space(id);
        self.go(Navigate::ChooseTab, cx);
    }

    pub(super) fn select_space(&mut self, id: &str) {
        self.nav.space = id.to_owned();
        self.nav.tab = self
            .workspace
            .tabs
            .iter()
            .find(|t| t.space == id)
            .map(|t| t.id.clone());
    }
}
