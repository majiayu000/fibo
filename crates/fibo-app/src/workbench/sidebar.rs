//! The left column: spaces, the current space's sessions and its (folded) todos.
use super::*;
mod listed;
pub(super) use listed::SidebarRows;
#[cfg(all(test, feature = "visual-test"))]
mod scope_tests;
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
    /// A remote overflow belongs to that host's overview, including its space filter.
    pub(super) fn remote_overview_link(
        &self,
        host: &str,
        count: usize,
        closed: bool,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let owner = self.sidebar_source(Some(host), cx);
        let instance = owner
            .and_then(|w| w.store.workspace_instance())
            .map(str::to_owned);
        let space = self
            .machine_index(host)
            .and_then(|index| self.machine_space_of(index))
            .map(|space| space.id);
        let label = if closed {
            t!("还有 {count} 个已关闭 · 在鸟瞰里找", count)
        } else {
            t!("另有 {more} 个 · 鸟瞰全部", more = count)
        };
        let name = super::sidebar_machines::machine_label(host);
        let host = host.to_owned();
        button(
            gpui::SharedString::from(format!("more-{host}-{closed}")),
            format!("{name} · {label}"),
        )
        .border_0()
        .justify_start()
        .text_size(px(T::META))
        .text_color(T::color(T::muted()))
        .when_some(instance, |d, instance| {
            d.on_click(cx.listener(move |this, _, window, cx| {
                if this.remote_overflow(&host, &instance, space.clone(), closed, cx) {
                    this.show_sidebar_owner(Some(&host), window, cx);
                }
            }))
        })
        .into_any_element()
    }
    fn remote_overflow(
        &mut self,
        host: &str,
        instance: &str,
        space: Option<String>,
        closed: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        self.on_sidebar_owner(Some(host), cx, |w, cx| {
            if w.store.workspace_instance() != Some(instance) {
                return false;
            }
            w.sidebar_overview(space, closed, cx);
            true
        }) == Some(true)
    }
    /// A sidebar overflow opens its own list, not the board's last search.
    fn sidebar_overview(&mut self, space: Option<String>, closed: bool, cx: &mut Context<Self>) {
        self.show_overview(cx);
        self.overview.closed_only = closed;
        self.overview.changed_only = false;
        self.overview.show_closed = false;
        self.overview.show_hidden = false;
        self.overview.agent = None;
        self.overview.filter_space = space.map(SpaceFilter::local);
    }
    fn local_list_space(&self) -> Option<&str> {
        if self.sidebar.preset().all_spaces() {
            self.space_filter()
        } else {
            Some(&self.nav.space)
        }
    }
    fn local_overflow(&mut self, closed: bool, cx: &mut Context<Self>) {
        self.sidebar_overview(self.local_list_space().map(str::to_owned), closed, cx);
    }
    pub(super) fn show_closed(
        &mut self,
        host: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = host else {
            self.local_overflow(true, cx);
            return;
        };
        let space = self
            .machine_index(host)
            .and_then(|i| self.machine_space_of(i))
            .map(|s| s.id);
        if self
            .on_sidebar_owner(Some(host), cx, |owner, cx| {
                owner.sidebar_overview(space, true, cx)
            })
            .is_some()
        {
            self.show_sidebar_owner(Some(host), window, cx);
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
