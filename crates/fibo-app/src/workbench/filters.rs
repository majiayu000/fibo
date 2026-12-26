//! The overview's space and "only changed" filters.
use super::*;

/// Space ids are unique only within their own workspace. The alias survives reordering.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SpaceFilter {
    pub(super) host: Option<String>,
    pub(super) id: String,
}

impl SpaceFilter {
    pub(super) fn new(host: Option<&str>, id: &str) -> Self {
        Self {
            host: host.map(str::to_owned),
            id: id.to_owned(),
        }
    }

    /// Keys for the window's UI state must also be distinct across machines.
    pub(super) fn key(&self) -> String {
        match &self.host {
            None => self.id.clone(),
            Some(host) => format!("remote:{}:{host}:{}", host.len(), self.id),
        }
    }

    pub(super) fn local(id: String) -> Self {
        Self { host: None, id }
    }
}

impl OverviewState {
    pub(super) fn local_space(&self) -> Option<&str> {
        let filter = self.filter_space.as_ref()?;
        filter.host.is_none().then_some(&filter.id)
    }

    pub(super) fn includes_local_space(&self, id: &str) -> bool {
        self.filter_space.is_none() || self.local_space() == Some(id)
    }

    pub(super) fn forget_host_space(&mut self, host: &str) {
        if self.filter_space.as_ref().and_then(|f| f.host.as_deref()) == Some(host) {
            self.filter_space = None;
        }
    }
}

pub(super) fn matches_session_scope(
    w: &Workspace,
    s: &AgentSession,
    space: Option<&SpaceFilter>,
    changed_after: Option<u64>,
) -> bool {
    space.is_none_or(|filter| {
        filter.host.is_none() && w.session_space(s) == Some(filter.id.as_str())
    }) && changed_after.is_none_or(|since| changed_since(w, s, since))
}

/// One choice of a segmented switch; the pressed one is raised.
pub(super) fn segment(id: &'static str, text: String, pressed: bool) -> gpui::Stateful<gpui::Div> {
    button(id, text)
        .h(px(T::SEGMENT_HEIGHT))
        .px(px(T::S10))
        .rounded(px(T::SEGMENT_RADIUS))
        .text_color(T::color(if pressed {
            T::primary()
        } else {
            T::secondary()
        }))
        .when(pressed, |b| b.bg(T::color(T::popover())))
}
/// What the segments lie in.
pub(super) fn track() -> gpui::Div {
    div()
        .flex()
        .p(px(T::S2))
        .rounded(px(T::SEGMENT_TRACK_RADIUS))
        .bg(T::color(T::raised()))
}

impl Workbench {
    #[cfg(feature = "visual-test")]
    pub fn visual_board_changes(&mut self, since: Option<u64>, cx: &mut Context<Self>) {
        self.overview.changed_only = since.is_some();
        self.overview.since = since.unwrap_or_default();
        cx.notify();
    }

    /// Combined lists and the board use the same copy of an aliased workspace.
    pub(super) fn board_machines(&self) -> impl Iterator<Item = (usize, Option<&str>)> {
        let filter = self.overview.filter_space.as_ref();
        let selected = filter
            .and_then(|f| self.machine_index(f.host.as_deref()?))
            .map(|route| self.hosts.remote_waiting.owner_for(route));
        (0..self.machines.len())
            .filter(move |&i| (filter.is_none() || selected == Some(i)) && self.listed_machine(i))
            .map(move |i| (i, filter.map(|f| f.id.as_str())))
    }

    /// A filter spans one Agent key. When the machines call it different
    /// things, the shared key is the only label that applies to all of them.
    pub(super) fn agent_filters(
        &self,
        counts: Vec<(Agent, usize)>,
        cx: &gpui::App,
    ) -> Vec<(Agent, usize, String)> {
        let local = self
            .overview
            .filter_space
            .as_ref()
            .is_none_or(|f| f.host.is_none());
        let mut labels = Vec::with_capacity(counts.len());
        for (agent, n) in counts {
            let mut name =
                (local && self.host.has_agent(agent)).then(|| self.host.agent_name(agent));
            for (index, _) in self.board_machines() {
                let Some(view) = self.machine_view(index) else {
                    continue;
                };
                let host = &view.read(cx).host;
                if !host.has_agent(agent) {
                    continue;
                }
                let other = host.agent_name(agent);
                if name.as_ref().is_some_and(|seen| *seen != other) {
                    name = None;
                    break;
                }
                name = Some(other);
            }
            labels.push((agent, n, name.unwrap_or_else(|| agent.key().to_owned())));
        }
        labels.sort_by(|a, b| a.2.cmp(&b.2));
        labels
    }

    pub(super) fn board_space_name(&self) -> Option<String> {
        let filter = self.overview.filter_space.as_ref()?;
        if let Some(host) = &filter.host {
            let view = crate::sync::lock(&self.machine_of(host)?.view);
            let space = view.spaces.iter().find(|s| s.id == filter.id)?;
            return Some(format!(
                "{} · {}",
                sidebar_machines::machine_label(host),
                space.name
            ));
        }
        self.workspace
            .spaces
            .iter()
            .find(|s| s.id == filter.id)
            .map(|s| s.name.clone())
    }

    /// The space 鸟瞰 is narrowed to; a click clears it.
    pub(super) fn space_segment(
        &self,
        name: String,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        segment("filter-space", format!("{name} ×"), true)
            .aria_label(t!("取消只看 {name}", name))
            .on_click(cx.listener(|this, _, _, cx| {
                this.overview.filter_space = None;
                cx.notify();
            }))
    }

    pub(super) fn matches_filter(&self, s: &AgentSession) -> bool {
        matches_session_scope(
            &self.workspace,
            s,
            self.overview.filter_space.as_ref(),
            self.overview.changed_only.then_some(self.overview.since),
        ) && (!self.overview.closed_only || self.session_closed(s))
    }
    /// The overview's scope as one segmented switch. 「全部空间」 clears the space the
    /// sidebar picked; that space and 只看已关闭的 show as pressed segments with ×;
    /// 「只看有变化」 toggles on its own.
    pub(super) fn navigation_filters(&self, cx: &Context<Self>) -> gpui::Div {
        let mut row = track().child(
            segment(
                "all-spaces",
                t!("全部空间").into(),
                self.overview.filter_space.is_none(),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.overview.filter_space = None;
                cx.notify();
            })),
        );
        // The sidebar's spaces filter the overview; the switch only names and clears it.
        if let Some(name) = self.board_space_name() {
            row = row.child(self.space_segment(name, cx));
        }
        if self.overview.closed_only {
            row = row.child(
                segment("only-closed", t!("只看已关闭的 ×").into(), true).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.overview.closed_only = false;
                        cx.notify();
                    },
                )),
            );
        }
        row.child(
            segment(
                "only-changed",
                t!("只看有变化").into(),
                self.overview.changed_only,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.overview.changed_only = !this.overview.changed_only;
                cx.notify();
            })),
        )
    }
}
