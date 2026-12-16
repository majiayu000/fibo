//! Other machines in this window (docs/decisions/2026-11-14-one-window-many-hosts.md, step
//! 2): a machine's own host, worked by a workbench of its own, the same code as this one's,
//! drawn beside this window's own sidebar while one of its spaces or sessions is picked
//! (docs/decisions/2026-11-15-one-ui-many-hosts.md, step 1): the sidebar is the window's and
//! stays as it is, only the main area is that machine's. One of this machine's spaces or
//! sessions in the sidebar, or 「← 本机」, comes back; each keeps its tabs, splits and focus.
use super::*;
use crate::machines::Link;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Hosts {
    /// A workbench for each machine opened here, by its host in machines.json.
    pub(super) views: Vec<(String, Entity<Workbench>)>,
    pub(super) outcomes: HashMap<RequestId, board_drawer::PendingDrop>,
    pub(super) closing: Option<(RequestId, String)>,
    /// The one drawn in this window's place; None draws this workbench.
    pub(super) showing: Option<String>,
    /// The global board temporarily replaced this machine's main area.
    pub(super) behind_board: Option<String>,
    /// Being reached: their forwards and first workspaces come in the background.
    opening: Vec<(String, Arc<crate::attach::Attempt>)>,
    /// The machine last picked before it was reached, and where to go there: drawn once
    /// it is.
    wanted: Option<(String, Option<String>)>,
    /// This workbench is another machine's, drawn in a window of this one.
    pub(super) embedded: bool,
    /// Embedded and the one drawn now. Kept undrawn it only follows its machine's
    /// workspace for the sidebar: it opens no terminal there and takes no input (`undrawn`).
    shown: bool,
    /// Drawn embedded: how wide the window's own sidebar is beside it, None while folded.
    pub(super) beside: Option<f32>,
    /// Drawn embedded: how many need you on every machine, as the window counts them.
    pub(super) window_wants: Option<(usize, fibo_core::status::Status)>,
    /// Where to go the next time it draws: asked for before it was shown.
    pub(super) go: Option<String>,
    /// The machines list changed: reach those new to it on the next frame.
    pub(super) reach_again: bool,
    pub(super) remote_waiting: super::sidebar_machines::attention::RemoteWaiting,
    /// One baseline per online, opted-in host, shared across its aliases.
    pub(super) notices: HashMap<String, Arc<Workspace>>,
}

/// How long a machine that could not be reached waits before it is tried again.
const RETRY: std::time::Duration = std::time::Duration::from_secs(15);

fn socket_of(root: &std::path::Path) -> std::path::PathBuf {
    root.join("workbench.sock")
}

/// The link state shown by the owning window for an embedded workbench.
pub(super) fn embedded_link(store: &Store) -> Link {
    match store.cut_off_reason() {
        Some(why) if store.cut_off() => Link::Offline(why.to_owned()),
        _ if store.workspace_instance().is_none() || store.reconnecting_workspace() => {
            Link::Connecting
        }
        _ => Link::Online,
    }
}

/// What a machine's workbench drawn in this window asks of it.
pub(super) enum HostEvent {
    /// 「← 本机」.
    Home,
    Receipt(requests::Receipt),
    /// Its sidebar toggle or ⌘\: the window's own sidebar folds or comes back.
    ToggleSidebar,
    /// 下一个要你的 (⌘J or its chip): the next on any machine, as the window finds it.
    NextWaiting,
    /// 回到刚才 (⌘⇧J): back to where the window's last jump left from.
    Back,
    /// 鸟瞰: the window's board, every machine's sessions on it.
    Overview,
    /// A remote review finished over the window's existing board.
    BackToBoard,
}
impl gpui::EventEmitter<HostEvent> for Workbench {}

impl Workbench {
    /// The machine's workbench drawn in this one's place, if one is picked.
    pub(super) fn hosted_view(&self) -> Option<Entity<Workbench>> {
        let host = self.hosts.showing.as_ref()?;
        (self.hosts.views.iter())
            .find(|(h, _)| h == host)
            .map(|(_, v)| v.clone())
    }
    pub(super) fn shows_host(&self, host: Option<&str>) -> bool {
        self.hosts.showing.as_deref() == host
    }
    pub(super) fn shown_workbench<'a>(&'a self, cx: &'a gpui::App) -> &'a Self {
        self.hosted_view().map_or(self, |v| v.read(cx))
    }

    /// The sidebar stays in this window, but commands for the main area belong
    /// to the workbench on screen, including its workspace and host connection.
    pub(super) fn on_shown<R>(
        &mut self,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Self, &mut Context<Self>) -> R,
    ) -> R {
        match self.hosted_view() {
            Some(view) => view.update(cx, run),
            None => run(self, cx),
        }
    }
    /// Restore focus after a window layer closes over the currently shown workbench.
    pub(super) fn restore_shown_focus(&mut self, cx: &mut Context<Self>) {
        self.on_shown(cx, |shown, cx| {
            shown.nav.pending_focus = true;
            cx.notify();
        });
    }
    /// `host`'s own workbench in this window's place, at `go`; reached the first time.
    pub(super) fn show_host(
        &mut self,
        host: String,
        go: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, view)) = self.hosts.views.iter().find(|(h, _)| *h == host) {
            view.update(cx, |w, cx| {
                w.hosts.go = go;
                w.nav.pending_focus = true;
                cx.notify();
            });
            self.draw_host(host, cx);
            cx.notify();
            return;
        }
        self.hosts.wanted = Some((host.clone(), go));
        self.reach_host(host, window, cx);
        cx.notify();
    }
    /// Each machine in machines.json reached when the window opens, and kept: its main area
    /// is there at the first click, and its workspace is this window's to read meanwhile.
    pub(super) fn reach_hosts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Another machine's own view has none beside it.
        if self.host.attached() {
            return;
        }
        let hosts: Vec<String> = (self.machines.iter())
            .map(|m| crate::sync::lock(&m.view).spec.clone())
            .filter(|spec| !spec.quiet)
            .map(|spec| spec.host)
            .collect();
        for host in hosts {
            self.reach_host(host, window, cx);
        }
    }
    pub(super) fn reload_machines(&mut self, cx: &mut Context<Self>) {
        let fresh = Self::start_machines(&self.host);
        let mut old = std::mem::take(&mut self.machines);
        self.machines = fresh
            .into_iter()
            .map(|remote| {
                // A machine whose way changed (路线 in settings, `fibo remote join`) is
                // reached again from scratch.
                match old.iter().position(|m| m.same_way(&remote)) {
                    Some(i) => {
                        let kept = old.remove(i);
                        let spec = crate::sync::lock(&remote.view).spec.clone();
                        crate::sync::lock(&kept.view).spec = spec;
                        kept
                    }
                    None => remote,
                }
            })
            .collect();
        for removed in old {
            let host = crate::sync::lock(&removed.view).spec.host.clone();
            self.hosts
                .outcomes
                .retain(|_, pending| !pending.belongs_to(&removed));
            drop(removed);
            let (close_peek, close_menu) = super::machines::retire_remote_targets(
                self.peek
                    .as_ref()
                    .and_then(|p| p.remote.as_ref())
                    .map(|r| r.machine.as_str()),
                self.session_menu_host(),
                &host,
            );
            if close_peek {
                self.close_peek(cx);
            }
            if close_menu {
                self.layout.session_menu = None;
            }
            self.forget_sidebar_controls(&host, cx);
            self.nav.trail.retire_host(&host);
            self.overview.forget_host_space(&host);
            if self.hosts.behind_board.as_ref() == Some(&host) {
                self.hosts.behind_board = None;
            }
            if self.sidebar.machine_scope.as_deref() == Some(&host) {
                self.sidebar.machine_scope = None;
            }
            if self.sidebar.filtered_space(Some(&host)).is_some() {
                self.sidebar.space_filter = None;
            }
            if self.hosts.showing.as_ref() == Some(&host) {
                self.leave_host(cx);
            }
            self.hosts.views.retain(|(h, _)| h != &host);
            self.hosts.opening.retain(|(h, attempt)| {
                if h != &host {
                    return true;
                }
                attempt.cancel();
                false
            });
            if self.hosts.wanted.as_ref().is_some_and(|(h, _)| h == &host) {
                self.hosts.wanted = None;
            }
            crate::attach::forget(&host);
            crate::machines::set_latency(&host, None);
        }
        self.hosts.reach_again = true;
        self.refresh_remote_waiting();
    }
    /// Reaches `host` in the background once; drawn when it was the one last picked. One
    /// that cannot be reached shows why in the sidebar and is tried again (`RETRY`); only a
    /// pick of it says so on the error line.
    fn reach_host(&mut self, host: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(machine) = self.machine_of(&host) else {
            return;
        };
        let known = self.hosts.views.iter().any(|(h, _)| *h == host);
        if known || self.hosts.opening.iter().any(|(h, _)| *h == host) {
            return;
        }
        let owner = Arc::downgrade(&machine.view);
        let forward_path = machine.forward_path.clone();
        let attempt = Arc::new(crate::attach::Attempt::default());
        self.hosts.opening.push((host.clone(), attempt.clone()));
        let reach = cx.background_spawn({
            let host = host.clone();
            let attempt = attempt.clone();
            async move {
                let root = forward_path.root()?;
                let attached = crate::attach::start(&host, &root, &attempt)?;
                let workspace =
                    crate::load_attached_workspace(&attached, &attempt).map_err(|e| {
                        std::io::Error::other(t!(
                            "无法读取 {host} 的工作区：{e}。请确认那台电脑已打开 Fibo，再重试",
                            host,
                            e
                        ))
                    })?;
                std::io::Result::Ok((root, workspace))
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let reached = reach.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(i) = this
                    .hosts
                    .opening
                    .iter()
                    .position(|(_, current)| Arc::ptr_eq(current, &attempt))
                else {
                    return;
                };
                this.hosts.opening.remove(i);
                let wanted = (this.hosts.wanted.as_ref())
                    .is_some_and(|(h, _)| *h == host)
                    .then(|| this.hosts.wanted.take())
                    .flatten();
                match reached {
                    Ok((root, workspace)) => {
                        let socket = socket_of(&root);
                        let view = cx.new(|cx| Workbench::embedded(socket, workspace, window, cx));
                        cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
                            HostEvent::Receipt(receipt) => this.remote_receipt(receipt, cx),
                            HostEvent::Home => this.show_home(window, cx),
                            HostEvent::ToggleSidebar => this.toggle_sidebar(cx),
                            HostEvent::NextWaiting => this.next_waiting(window, cx),
                            HostEvent::Back => this.go_back(window, cx),
                            HostEvent::Overview => this.show_overview(cx),
                            HostEvent::BackToBoard => {
                                this.leave_host(cx);
                                this.go(Navigate::BackToBoard, cx);
                            }
                        })
                        .detach();
                        // Its rows in this sidebar, from its own workspace from now on.
                        let feed = host.clone();
                        cx.observe(&view, move |this, view, cx| {
                            this.feed_machine(&feed, &view, cx);
                            // A turn ending under a peek of it is looked at.
                            this.see_remote_peek(cx);
                        })
                        .detach();
                        this.name_machine(&host, &root);
                        this.feed_machine(&host, &view, cx);
                        this.time_machine(host.clone(), socket_of(&root), window, cx);
                        this.hosts.views.push((host.clone(), view.clone()));
                        if let Some((_, go)) = wanted {
                            view.update(cx, |w, _| w.hosts.go = go);
                            this.draw_host(host, cx);
                        }
                    }
                    Err(e) => {
                        this.set_link(&host, Link::Offline(e.to_string()));
                        if wanted.is_some() {
                            this.error = Some(t!("没能打开 {host}：{e}", host = &host, e));
                        }
                        let again = host.clone();
                        cx.spawn_in(window, async move |this, cx| {
                            cx.background_executor().timer(RETRY).await;
                            let _ = this.update_in(cx, |this, window, cx| {
                                let Some(owner) = owner.upgrade() else {
                                    return;
                                };
                                if this.machine_of(&again).is_some_and(|machine| {
                                    Arc::ptr_eq(&machine.view, &owner)
                                        && !crate::sync::lock(&owner).spec.quiet
                                }) {
                                    this.reach_host(again, window, cx);
                                }
                            });
                        })
                        .detach();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// This window's sidebar beside another machine's main area: the sidebar stays as it
    /// is, only the main area, its title row and status bar are that machine's.
    pub(super) fn hosted_frame(
        &mut self,
        view: Entity<Workbench>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.before_render(window, cx);
        self.forget_tab_marks();
        let sidebar = self.cached_sidebar(window, cx);
        let beside = sidebar.is_some().then(|| self.sidebar_width());
        let wants = Some(self.wants());
        view.update(cx, |w, cx| {
            if w.hosts.beside != beside || w.hosts.window_wants != wants {
                w.hosts.beside = beside;
                w.hosts.window_wants = wants;
                cx.notify();
            }
        });
        let strips = self.hosted_strips(&view, cx);
        // A peek and outer toasts/strips float over the main area here too, as over this machine's.
        let peek = (self.peek.as_ref()).map(|peek| self.peek_view(peek, cx));
        let toast = self.toast_view(cx);
        let main = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .child(view)
            .when(!strips.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(T::TOP))
                        .left_0()
                        .right_0()
                        .bg(T::color(T::popover()))
                        .border_b(px(T::BORDER_WIDTH))
                        .border_color(T::color(T::border()))
                        .flex()
                        .flex_col()
                        .children(strips),
                )
            })
            .children(peek)
            .children(toast);
        let row = div()
            .flex_1()
            .min_h_0()
            .flex()
            .children(sidebar)
            .child(main);
        let root = Self::window_root(cx)
            .relative()
            .child(row)
            .children(self.turning_view(cx));
        let root = self.window_layers(root, window, cx);
        super::render::resize_edges(root, window)
    }
    /// `host`'s spaces and cards in this sidebar, made from its own workspace by the rules
    /// its host lists them with for phones (`remote_cards`), and whether its link holds;
    /// redrawn only when something changed.
    fn feed_machine(&mut self, host: &str, view: &Entity<Workbench>, cx: &mut Context<Self>) {
        let Some(machine) = self.machine_of(host) else {
            return;
        };
        let w = view.read(cx);
        let now = fibo_core::content::now();
        let (spaces, _) = fibo_core::remote_cards::spaces(&w.workspace);
        let cards = fibo_core::remote_cards::cards(&w.workspace, w.store.recognition(), now);
        let link = embedded_link(&w.store);
        let snapshot = w
            .store
            .workspace_instance()
            .map(|instance| (instance.to_owned(), w.workspace.revision));
        let pins = w.workspace.pinned_terminals.clone();
        let mut v = crate::sync::lock(&machine.view);
        let mut waiting_changed = v.link != link || v.terminals != cards || v.snapshot != snapshot;
        let disconnected = v.link == Link::Online && link != Link::Online;
        let spaces_changed = v.spaces != spaces;
        let mut changed = waiting_changed || spaces_changed || v.pins != pins;
        let removed_filter = spaces_changed
            && link == Link::Online
            && self.overview.filter_space.as_ref().is_some_and(|f| {
                f.host.as_deref() == Some(host) && !spaces.iter().any(|s| s.id == f.id)
            });
        // Board history reuses the workspace revision and the current second, including
        // timed outcomes. Other sidebar rows can clone View without copying these cards.
        if v.snapshot != snapshot || v.board_history_at != now {
            let history = super::board::remote::board_history(&w.workspace, &cards, now);
            v.board_history_at = now;
            if v.board_history.as_ref() != history.as_slice() {
                v.board_history = history.into();
                waiting_changed = true;
                changed = true;
            }
        }
        v.link = link;
        v.spaces = spaces;
        v.terminals = cards;
        v.pins = pins;
        v.snapshot = snapshot;
        drop(v);
        if disconnected {
            self.forget_sidebar_controls(host, cx);
        }
        if removed_filter {
            self.overview.filter_space = None;
        }
        if waiting_changed {
            self.refresh_remote_waiting();
            self.notify_machine(host, view, cx);
        }
        if changed {
            cx.notify();
        }
    }
    pub(super) fn machine_of(&self, host: &str) -> Option<&crate::machines::Remote> {
        super::machines::find_machine_by_host(&self.machines, host)
    }
    fn set_link(&mut self, host: &str, link: Link) {
        if let Some(machine) = self.machine_of(host) {
            crate::sync::lock(&machine.view).link = link;
            self.refresh_remote_waiting();
        }
    }
    /// Its name and id as its host gives them to phones, read when it was reached.
    fn name_machine(&mut self, host: &str, root: &std::path::Path) {
        let Some((id, name)) = crate::attach::Host::of(root).machine() else {
            return;
        };
        let Some(machine) = self.machine_of(host) else {
            return;
        };
        let agent_names = (fibo_core::agent::Agent::all().into_iter())
            .map(|a| (a.key().to_lowercase(), a.name().to_owned()))
            .collect();
        crate::sync::lock(&machine.view).machine = Some(fibo_remote::protocol::Machine {
            id: if id.is_empty() { host.to_owned() } else { id },
            name: if name.is_empty() {
                host.to_owned()
            } else {
                name
            },
            agent_names,
        });
    }
    /// The workbench of machine `host` in machines.json, once reached; drawn or not.
    pub(super) fn machine_view_by_host(&self, host: &str) -> Option<Entity<Workbench>> {
        (self.hosts.views.iter())
            .find(|(h, _)| h == host)
            .map(|(_, v)| v.clone())
    }
    /// The workbench of machine `index` in machines.json, once reached; drawn or not.
    pub(super) fn machine_view(&self, index: usize) -> Option<Entity<Workbench>> {
        let host = self.machine_host(index)?;
        self.machine_view_by_host(&host)
    }
    /// The actual route with focus. Two configured routes can show the same remote key.
    pub(in crate::workbench) fn front_remote_route(&self) -> Option<usize> {
        if let Some(peek) = &self.peek {
            return peek
                .remote
                .as_ref()
                .and_then(|r| self.machine_index(&r.machine));
        }
        let host = self.hosts.showing.as_deref()?;
        self.machine_index(host)
    }
    pub(super) fn front_remote_history(&self, cx: &gpui::App) -> Option<(usize, String)> {
        if self.peek.is_some() {
            return None;
        }
        let route = self.front_remote_route()?;
        let active = self.hosted_view()?;
        let view = active.read(cx);
        if !view.nav.overview() {
            return None;
        }
        Some((route, view.overview.drawer.clone()?))
    }
    pub(super) fn front_remote_terminal(&self, cx: &gpui::App) -> Option<(usize, String)> {
        let route = self.front_remote_route()?;
        let terminal = self
            .peek
            .as_ref()
            .and_then(|p| p.remote.as_ref().map(|r| r.terminal.clone()))
            .or_else(|| self.hosted_view()?.read(cx).nav.focused.clone())?;
        Some((route, terminal))
    }
    /// The terminal focused in the machine drawn here, as 下一个要你的 names it.
    pub(super) fn hosted_focus(&self, cx: &gpui::App) -> Option<String> {
        let host = self.hosts.showing.as_ref()?;
        let terminal = self.hosted_view()?.read(cx).nav.focused.clone()?;
        let machine =
            (self.machines.iter()).find(|m| crate::sync::lock(&m.view).spec.host == *host)?;
        Some(super::machines::remote_key(
            &crate::sync::lock(&machine.view),
            &terminal,
        ))
    }
    /// Whether the sidebar is folded away; drawn embedded, whether the window's own is.
    pub(super) fn sidebar_folded(&self) -> bool {
        match self.hosts.embedded {
            true => self.hosts.beside.is_none(),
            false => self.sidebar.collapsed,
        }
    }
    /// Whether this is another machine's workbench kept in a window without being drawn.
    /// What a workbench does on its own when it shows a tab (taking the tab's input,
    /// bringing back a shell its host lost) waits until it is the one drawn: until then
    /// that machine's own window is where someone is typing.
    pub(super) fn undrawn(&self) -> bool {
        self.hosts.embedded && !self.hosts.shown
    }
    /// `host`'s workbench is the one drawn from now on; the one drawn before is put away.
    pub(super) fn draw_host(&mut self, host: String, cx: &mut Context<Self>) {
        self.hosts.behind_board = None;
        self.draw_over_board(host, cx);
    }
    /// A review temporarily covers the board. Keep its original return target.
    pub(super) fn draw_over_board(&mut self, host: String, cx: &mut Context<Self>) {
        self.cancel_host_pick();
        if self.hosts.showing.as_ref() != Some(&host) {
            self.put_away(cx);
        }
        self.hosts.showing = Some(host);
    }
    /// The machine drawn here is no longer drawn; false when none was.
    fn put_away(&mut self, cx: &mut Context<Self>) -> bool {
        self.cancel_host_pick();
        let Some(host) = self.hosts.showing.take() else {
            return false;
        };
        if let Some((_, view)) = self.hosts.views.iter().find(|(h, _)| *h == host) {
            view.update(cx, |w, _| w.hosts.shown = false);
        }
        true
    }
    pub(super) fn cancel_host_pick(&mut self) {
        self.hosts.wanted = None;
    }
    /// One of this machine's spaces or sessions picked: its main area again.
    pub(super) fn leave_host(&mut self, cx: &mut Context<Self>) {
        if self.put_away(cx) {
            self.nav.pending_focus = true;
        }
    }
    /// 「← 本机」: this window's own workbench again.
    pub(super) fn show_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.put_away(cx) {
            self.track_seen(cx);
        }
        self.nav.pending_focus = true;
        window.refresh();
        cx.notify();
    }
    /// Each frame: goes where it was asked to while it was not drawn.
    pub(super) fn settle_hosts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Drawn for the first time, or again after another was: the shown tab's panes are
        // made now, and its machine's hooks read as a window coming to the front reads them.
        if self.undrawn() {
            self.hosts.shown = true;
            self.probe_agents(cx);
            self.sync_panes(cx);
            self.read_hooks(cx);
        }
        if let Some(terminal) = self.hosts.go.take() {
            self.focus_terminal(&terminal, window, cx);
        }
    }
    /// The status bar's way back, on another machine's workbench drawn in this window.
    pub(super) fn home_button(&self, cx: &Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        if !self.hosts.embedded {
            return None;
        }
        let home = t!("← 本机");
        Some(
            div()
                .id("host-home")
                .role(gpui::accesskit::Role::Button)
                .aria_label(t!("回到本机"))
                .flex_shrink_0()
                .px(px(T::S6))
                .rounded(px(T::CONTROL_RADIUS))
                .cursor_pointer()
                .text_color(T::color(T::link()))
                .hover(|s| s.bg(T::color(T::button_hover())))
                .child(home)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(HostEvent::Home))),
        )
    }
    /// A machine's session from this window's sidebar or board: in its own workbench here,
    /// or floated up for a look when peek is turned on in settings. False leaves it to peek.
    pub(super) fn open_on_host(
        &mut self,
        index: usize,
        go: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if crate::ui::peek::enabled(cx) || self.host.attached() {
            return false;
        }
        let Some(host) = self.machine_host(index) else {
            return false;
        };
        self.show_host(host, Some(go), window, cx);
        true
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    /// Which machine's workbench is drawn here, and whether one is still being reached.
    pub fn visual_hosts(&self) -> (Option<String>, Option<String>) {
        (
            self.hosts.showing.clone(),
            self.hosts.opening.first().map(|(host, _)| host.clone()),
        )
    }
    /// Whether `host` is online here as its own host says, and its spaces there.
    pub fn visual_machine_rows(&self, host: &str) -> Option<(bool, Vec<String>)> {
        let machine =
            (self.machines.iter()).find(|m| crate::sync::lock(&m.view).spec.host == host)?;
        let v = crate::sync::lock(&machine.view);
        Some((
            v.link == Link::Online,
            v.spaces.iter().map(|s| s.id.clone()).collect(),
        ))
    }
    /// The terminal input goes to, here.
    pub fn visual_focused(&self) -> Option<String> {
        self.nav.focused.clone()
    }
    /// The title row's 鸟瞰 pressed.
    pub fn visual_press_board(&mut self, cx: &mut Context<Self>) {
        self.toggle_overview(false, cx);
    }
    /// Whether the board shows, and the count the title row shows as the window's own.
    pub fn visual_board_and_wants(&self) -> (bool, Option<usize>) {
        (self.nav.overview(), self.hosts.window_wants.map(|(n, _)| n))
    }
    /// Machine `index`'s own workbench here, once reached.
    pub fn visual_machine_workbench(&self, index: usize) -> Option<Entity<Workbench>> {
        self.machine_view(index)
    }
    /// The open peek's pane, wherever it is drawn.
    pub fn visual_peek_bounds(&self, cx: &gpui::App) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.peek.as_ref()?.pane.read(cx).visual_bounds()
    }
    /// `host`'s own workbench here, once reached.
    pub fn visual_failed_host_request(&mut self, cx: &mut Context<Self>) {
        self.request(
            Request::SendText {
                id: "missing-evidence-terminal".into(),
                session: None,
                text: "evidence".into(),
                submit: false,
            },
            cx,
        );
    }
    pub fn visual_host_view(&self, host: &str) -> Option<Entity<Workbench>> {
        (self.hosts.views.iter())
            .find(|(h, _)| h == host)
            .map(|(_, v)| v.clone())
    }
    /// Embedded: whether it is the one drawn, the panes it holds, and the terminals its
    /// machine has.
    pub fn visual_embedded_state(&self) -> (bool, usize, usize) {
        (
            self.hosts.shown,
            self.layout.panes.len(),
            self.workspace.terminals.len(),
        )
    }
    /// The programs tab `id`'s terminals run.
    pub fn visual_tab_programs(&self, id: &str) -> Vec<String> {
        let ids = self.workspace.tab_terminals(id);
        (self.workspace.terminals.iter())
            .filter(|t| ids.contains(&t.id))
            .filter_map(|t| t.argv.first().cloned())
            .collect()
    }
    /// Whether `host` has its own workbench here, drawn or not.
    pub fn visual_reached(&self, host: &str) -> bool {
        self.hosts.views.iter().any(|(h, _)| h == host)
    }
    pub fn visual_hosted(&self) -> Option<Entity<Workbench>> {
        self.hosted_view()
    }
    pub fn visual_show_host(
        &mut self,
        host: &str,
        space: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = space
            && self.machine_view_by_host(host).is_some()
        {
            self.show_space(&SpaceFilter::new(Some(host), id), cx);
        } else {
            self.show_host(host.to_owned(), None, window, cx);
        }
    }
    /// `host`'s space chip in this sidebar clicked.
    pub fn visual_pick_machine_space(
        &mut self,
        host: &str,
        space: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.click_space_chip(
            SpaceFilter {
                host: Some(host.into()),
                id: space.into(),
            },
            cx,
        );
    }
    /// The one space of another machine the list is narrowed to.
    pub fn visual_machine_space_filter(&self) -> Option<String> {
        let target = self.sidebar.space_filter.as_ref()?;
        target.host.as_ref().map(|_| target.id.clone())
    }
    pub fn visual_show_local(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_home(window, cx);
    }
    pub fn visual_go_home(&mut self, cx: &mut Context<Self>) {
        cx.emit(HostEvent::Home);
    }
    /// The machine drawn here and the space its main area shows, or is about to show.
    pub fn visual_shown_space(&self, cx: &gpui::App) -> Option<(String, String)> {
        let host = self.hosts.showing.clone()?;
        let view = self.hosted_view()?;
        let w = view.read(cx);
        let space = w
            .hosts
            .go
            .as_ref()
            .and_then(|id| w.workspace.terminal_tab(id))
            .map(|t| t.space.clone());
        Some((host, space.unwrap_or_else(|| w.nav.space.clone())))
    }
    /// Whether the shown machine's space chip `id` is lit in this sidebar.
    pub fn visual_machine_chip_lit(&self, host: &str, id: &str) -> bool {
        self.sidebar.filtered_space(Some(host)) == Some(id)
    }
    /// Drawn embedded: how wide the window's own sidebar beside it was, None when it was
    /// not drawn beside one.
    pub fn visual_beside(&self) -> Option<f32> {
        self.hosts.beside
    }
    /// Puts `view` in as machine `host`'s workbench, or takes it out with None.
    pub(super) fn visual_set_host_view(&mut self, host: &str, view: Option<Entity<Workbench>>) {
        self.hosts.views.retain(|(h, _)| h != host);
        if let Some(view) = view {
            self.hosts.views.push((host.to_owned(), view));
        }
        self.refresh_remote_waiting();
    }
}
