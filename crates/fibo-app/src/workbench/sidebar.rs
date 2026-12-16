//! The left column: spaces, the current space's sessions and its (folded) todos.
use super::*;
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

impl Workbench {
    /// 鸟瞰 narrowed to the closed sessions the column counted, ready to resume.
    pub(super) fn show_closed(&mut self, cx: &mut Context<Self>) {
        self.show_overview(cx);
        self.overview.closed_only = true;
        self.overview.changed_only = false;
        self.overview.filter_space = if self.sidebar.preset().all_spaces() {
            self.space_filter()
                .map(|s| SpaceFilter::local(s.to_owned()))
        } else {
            Some(SpaceFilter::local(self.nav.space.clone()))
        };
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
        let [from, to] = T::space_tile(self.space_mesh(id));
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
    /// A session row's space: its dot and name, quiet, at the row's end.
    pub(super) fn space_tag(&self, id: &str, name: &str) -> gpui::Div {
        use crate::ui::theme::Flat as F;
        div()
            .flex_shrink_0()
            .max_w(px(F::TAG_MAX))
            .flex()
            .items_center()
            .gap(px(F::CHIP_GAP))
            .child(self.space_dot(id, F::TAG_DOT))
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
