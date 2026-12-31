use crate::host::store::{CUT_OFF_NOTICE, Launch, Store, record_left};
use crate::model::{search::*, session_state::*, time::*};
use crate::ui::app_icon::{AppIcon, Chosen};
use crate::{
    terminal::pane::Pane,
    ui::{
        field::Field,
        theme::{Status, StatusStyle, Theme as T},
        tone::Tone,
        widgets::*,
    },
};
use fibo_core::{model::*, protocol::*};
use forms::FormKind;
use gpui::{Context, Entity, Focusable, Window, div, prelude::*, px};
use requests::ShownSession;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub struct Workbench {
    away: Option<u64>,
    search: Search,
    store: Store,
    workspace: Workspace,
    facts: frame_facts::FactsCache,
    recent_dirs: recent_dirs::RecentDirs,
    /// A press on the top bar's empty space that has not moved the window yet.
    title_drag: bool,
    error: Option<String>,
    /// The request whose outcome is unknown, for 重试 to send again under its id.
    unsure: Option<(std::rc::Rc<str>, requests::Retry)>,
    /// An embedded host can fail while hidden. It owns its own retry.
    remote_note: Option<String>,
    /// Route and visible spot while loading. A newer choice wins even in the same local tab.
    pending_route: Option<(String, nav::Spot)>,
    /// The older host is being stopped; the app quits and reopens once it is gone.
    restarting: bool,
    /// 「重新连接」 is checking for the host and starting one if it is gone.
    reconnecting: bool,
    nav: Nav,
    overview: OverviewState,
    tasks: TaskUi,
    layout: LayoutState,
    attention: Attention,
    resuming: Resuming,
    diagnostics: Option<Entity<diagnostics::DiagnosticView>>,
    /// 本机诊断 closed while it was still sampling: it runs on, shown in the status bar.
    diagnostics_away: Option<Entity<diagnostics::DiagnosticView>>,
    settings: Option<Entity<settings::SettingsView>>,
    sidebar: sidebar_list::SidebarPrefs,
    regions: render::session_keys::Regions,
    /// A session's live screen floated over the current tab from the sidebar.
    peek: Option<peek::Peek>,
    /// The machine this window's host runs on: this one, or another through its forward.
    host: crate::attach::Host,
    /// Other machines' workbenches drawn in this window's place (`hosts`).
    hosts: hosts::Hosts,
    redraw: Option<redraw::Redraw>,
    phones: phones::Phones,
    /// Other machines shown under this one's sessions (docs/multi-machine/spec.md).
    machines: Vec<crate::machines::Remote>,
    /// The bottom bar's open popover.
    statusbar: Option<statusbar::StatusPop>,
    /// Which copy button just copied, shown as 「✓ 已复制」 for a moment so the click is
    /// seen to have done something; the number tells a newer copy from an older timer.
    copied: Option<(&'static str, u64)>,
    copied_seq: u64,
    /// A fresh install's welcome where an empty tab would be.
    first_run: first_run::FirstRun,
    hooks: hooks::Hooks,
}
#[derive(Clone)]
struct PaneMenu {
    terminal: String,
    task: Option<String>,
    shown: Option<ShownSession>,
    /// An unbound Agent also has no shown conversation. Only a shell gets Ctrl-C.
    shell: bool,
    position: gpui::Point<gpui::Pixels>,
    page: MenuPage,
    /// The path right-clicked on, which puts its own entries at the top.
    path: Option<crate::terminal::pane::Hovered>,
}
/// The first of `candidates` that still exists, else the home directory: a directory
/// removed since (a deleted worktree) must not stop a new terminal.
pub(super) fn usable_cwd(
    host: &crate::attach::Host,
    candidates: impl IntoIterator<Item = String>,
) -> String {
    // Another machine's folders are there: its host checks them, not this one.
    if host.attached() {
        let mut candidates = candidates.into_iter();
        return (candidates.find(|d| d.starts_with('/')))
            .or_else(|| host.home())
            .unwrap_or_else(|| "/".into());
    }
    candidates
        .into_iter()
        .find(|d| Path::new(d).is_dir())
        .or_else(fibo_platform::dirs::home_str)
        .unwrap_or_else(|| "/".into())
}
/// A space whose folder was set but is gone. A space with no folder set is not missing:
/// its terminals start in `$HOME` until one is chosen.
pub(super) fn space_dir_missing(host: &crate::attach::Host, space: &Space) -> bool {
    !space.cwd.is_empty() && !host.attached() && !dir_seen::is_dir(&space.cwd)
}
/// The space's folder as shown: its own as `~/…`; for one with none, `start` (where it
/// will start: its last folder or the one worked in last anywhere), else home.
pub(super) fn space_dir_label(host: &crate::attach::Host, space: &Space, start: &str) -> String {
    if !space.cwd.is_empty() {
        return home_relative(host, &space.cwd);
    }
    match start {
        "" => t!("未设目录 · 从 ~ 开始").to_owned(),
        last => t!("从上次的 {dir} 开始", dir = home_relative(host, last)),
    }
}
/// The new terminal's command line. A resume is the shell's first command, so it cannot be
/// lost when its pane is not on screen yet to type it; `-i` keeps the user's aliases, as
/// typing it would, and the shell stays afterwards.
pub(super) fn launch_argv(shell: String, resume: Option<&str>) -> Vec<String> {
    use fibo_platform::shell;
    match resume {
        Some(command) => shell::run_then_stay(&shell, command, None),
        None => shell::stay(&shell),
    }
}
/// What a new shell types once it is ready: a todo's Agent with its text for the Agent's
/// input, else a plugin action's command, else the Agent picked for a plain new terminal
/// (the empty tab's 「运行 X」, the right-click 新会话 list).
pub(super) fn start_command(
    agent: Option<Agent>,
    task: Option<&Task>,
    pending: Option<&str>,
) -> Option<(String, Option<String>)> {
    if let Some(task) = task {
        return Some((agent.unwrap_or(task.agent).command(), Some(task.prompt())));
    }
    pending
        .map(|c| (c.to_owned(), None))
        .or_else(|| agent.map(|a| (a.command(), None)))
}
/// What a close removes: a whole tab, one pane by its terminal, or the whole host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Closing {
    Tab(String),
    Pane(String),
    /// A restart confirmation belongs to the host shown when it was requested.
    Host(crate::lifecycle::RunningHost),
    /// Stopping the Agent in this terminal; the terminal and its shell stay.
    Agent(AgentRun),
    /// A pane 标记完成 could not tie to a conversation: closing is all that is left of it.
    Unmatched(String),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuPage {
    Main,
    Sessions,
    Assign,
    Move,
    Why,
}
struct Form {
    defer: Option<forms::DeferTarget>,
    original: Option<Task>,
    fields: Vec<Entity<Field>>,
    agent: Agent,
    space: String,
    /// A todo's acceptance criteria, one line each in order.
    criteria: Vec<forms::CriterionRow>,
    /// A save was pressed, so a missing title now shows as an error.
    tried: bool,
    /// Saved and waiting for the host's receipt: closes on it, stays open if refused.
    sending: Option<task_save::Save>,
    /// Typing in any field redraws the form's checks and preview.
    _watch: Vec<gpui::Subscription>,
}
fn id() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!(
        "{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}
/// `path` with its machine's home as `~`.
fn home_relative(host: &crate::attach::Host, path: &str) -> String {
    match host.home() {
        Some(home) if !home.is_empty() && path.starts_with(&home) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_owned(),
    }
}
/// Where a pane runs, short enough for its title: home as `~`, and past two folders only
/// the last two, `~/…/tools/mooring`.
fn short_place(host: &crate::attach::Host, path: &str) -> String {
    let full = home_relative(host, path);
    let (root, rest) = match full.strip_prefix("~/") {
        Some(rest) => ("~/", rest),
        None => ("/", full.trim_start_matches('/')),
    };
    let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() <= 2 {
        return full;
    }
    format!("{root}…/{}", parts[parts.len() - 2..].join("/"))
}
/// Whether closing these Agents would break into a turn or leave a question unanswered.
pub(super) fn interrupts(agents: &[(String, Option<Phase>)]) -> bool {
    agents
        .iter()
        .any(|(_, p)| matches!(p, Some(Phase::Working | Phase::Waiting)))
}
/// Split panes that closing a tab takes down; one pane, or a pane or host close, counts none.
pub(super) fn splits_closed(workspace: &Workspace, closing: &Closing) -> usize {
    match closing {
        Closing::Tab(id) => Some(workspace.tab_terminals(id).len())
            .filter(|n| *n > 1)
            .unwrap_or(0),
        _ => 0,
    }
}
fn outcome_label(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Open => t!("未结束").into(),
        Outcome::Completed => t!("已完成").into(),
        Outcome::Abandoned => t!("已放弃").into(),
        Outcome::Deferred { reason, until } => t!(
            "稍后再看：{reason} · {hours} 小时后",
            reason,
            hours = until.saturating_sub(now()).div_ceil(3600)
        ),
    }
}

mod actions;
mod board;
mod board_drawer;
mod cleanup;
mod complete;
mod complete_unbound;
mod context_ring;
mod decorations;
mod diagnostics;
mod diagnostics_export;
mod dir_seen;
mod divergence;
mod filters;
mod first_run;
mod first_run_folder;
mod forms;
mod frame_facts;
mod hooks;
mod landing;
mod layout;
mod machines;
mod menu_bar;
mod recent_dirs;
mod remote_folder;
mod review_branches;
mod review_output;
mod review_queue;
mod review_reply;
mod worktree_form;
mod worktree_switch;
#[cfg(feature = "visual-test")]
pub use layout::ChangesProbe;
use layout::LayoutState;
pub(crate) use menu_bar::install as install_menu_bar;
mod nav;
mod notifications;
use filters::SpaceFilter;
use nav::{Nav, Navigate};
mod overview;
mod pace;
mod pane_menu;
mod pressure;
use overview::OverviewState;
mod ci_fix;
mod palette;
mod pass_on;
mod pr_status;
use palette::Search;
mod hosts;
mod latency;
mod peek;
mod phones;
mod redraw;
mod render;
mod requests;
mod resume;
use resume::{holds_lost, reopen_candidate};
mod scheduled;
mod sessions;
mod settings;
use sessions::{Attention, Resuming};
mod sidebar;
#[cfg(test)]
use sidebar::closed_recently;
mod sidebar_flat;
mod sidebar_list;
mod sidebar_machine_views;
mod sidebar_machines;
mod sidebar_motion;
mod sidebar_recent;
mod sidebar_spaces;
mod sidebar_subagents;
mod sidebar_wasm;
mod sidebar_workflows;
mod statusbar;
mod statusbar_update;
mod tabs;
mod task_detail;
mod task_save;
mod tasks;
mod workspace_sync;
use tasks::TaskUi;
#[cfg(test)]
mod folder_tests;
#[cfg(test)]
mod interrupted_tests;
#[cfg(test)]
mod tests;
#[cfg(feature = "visual-test")]
mod visual;
#[cfg(feature = "visual-test")]
pub use visual::FocusState;
#[cfg(feature = "visual-test")]
mod visual_attach;
#[cfg(feature = "visual-test")]
mod visual_unknown;

mod closing;
mod launch_slot;
mod pane_sync;
mod seen_turns;
mod todo_offer;
impl Workbench {
    pub fn new(
        socket: PathBuf,
        workspace: Workspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(socket, workspace, false, window, cx)
    }
    /// Another machine's workbench kept in this window (`hosts`). The window is this
    /// machine's: when you left it and the board that greets you back are its own
    /// workbench's to keep, and nothing is opened on that machine before it is drawn.
    fn embedded(
        socket: PathBuf,
        workspace: Workspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(socket, workspace, true, window, cx)
    }
    fn build(
        socket: PathBuf,
        workspace: Workspace,
        embedded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.default_global::<worktree_form::AutoName>();
        cx.defer_in(window, |this, window, cx| this.reach_hosts(window, cx));
        // Skip spaces put aside when choosing where to start.
        let space = (workspace.shown_spaces())
            .find(|s| !workspace.space_quiet(&s.id))
            .or_else(|| workspace.shown_spaces().next())
            .map(|s| s.id.clone())
            .unwrap_or_default();
        let tab = workspace
            .tabs
            .iter()
            .find(|t| t.space == space)
            .map(|t| t.id.clone());
        let (status_tx, mut status_rx) = futures::channel::mpsc::unbounded();
        let host = crate::attach::Host::of(&socket);
        let store = Store::new(socket, status_tx);
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(link) = status_rx.next().await {
                if this
                    .update(cx, |this, cx| {
                        let crate::connection::StatusLink::Status { instance, status } = link
                        else {
                            this.store.take_link(link, this.workspace.revision);
                            // Show the outage and start a host if none answers.
                            cx.spawn(async move |this, cx| {
                                cx.background_executor().timer(CUT_OFF_NOTICE).await;
                                let _ = this.update(cx, |this, cx| this.start_lost_host(cx));
                            })
                            .detach();
                            cx.notify();
                            return;
                        };
                        if this.store.observe_instance(&instance) {
                            if this.host.attached() && !this.undrawn() {
                                crate::attach::prepare_launch(this.store.socket(), Some(&instance));
                            }
                            this.receive_recognition(*status, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.observe_global::<crate::desktop::Status>(|_, cx| cx.notify())
            .detach();
        cx.observe_global::<crate::update::Updates>(|_, cx| cx.notify())
            .detach();
        if cx.try_global::<statusbar::QuotaPins>().is_none() {
            cx.set_global(statusbar::QuotaPins::load());
        }
        cx.observe_global::<statusbar::QuotaPins>(|_, cx| cx.notify())
            .detach();
        pressure::watch(cx);
        let since = workspace.last_left;
        let overview = !embedded && show_on_return(since, now(), workspace.settings.away_minutes);
        let search = Search::new(window, cx);
        // 跟随系统 switches with macOS; a fixed choice ignores it.
        cx.observe_window_appearance(window, |_, _, cx| crate::ui::appearance::apply(cx))
            .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if this.hosts.embedded {
                if window.is_window_active() && !this.undrawn() {
                    this.read_hooks(cx);
                }
                return;
            }
            if window.is_window_active() {
                // A hook written from a terminal (`fibo hooks install`, another session)
                // while the window was open would otherwise keep the status bar's
                // "过期了" until the next restart.
                this.read_hooks(cx);
                if let Some(left) = this.away.take() {
                    if show_on_return(left, now(), this.workspace.settings.away_minutes) {
                        this.overview.since = left;
                        this.overview.welcome = true;
                        this.go(Navigate::Welcome, cx);
                    }
                    cx.notify();
                }
            } else if this.away.is_none() {
                let at = now();
                this.away = Some(at);
                let socket = this.store.socket().to_owned();
                cx.background_spawn(async move {
                    record_left(&socket, at);
                })
                .detach();
            }
        })
        .detach();
        cx.on_release(|this, _| {
            if !this.hosts.embedded {
                record_left(this.store.socket(), this.away.unwrap_or_else(now))
            }
        })
        .detach();
        let nav = Nav::new(space, tab, overview);
        let mut this = Self::initial(host, store, workspace, nav, search, cx);
        this.sidebar = sidebar_list::SidebarPrefs::load();
        if !embedded {
            this.machines = Self::start_machines(&this.host);
        }
        // An attached machine supplies its choices after the first greeting.
        let welcome = this.first_run.on;
        this.first_run.on &= !this.host.attached();
        if embedded {
            this.hosts.embedded = true;
            return this;
        }
        this.sync_panes(cx);
        this.follow_machines_file(cx);
        this.read_hooks(cx);
        this.probe_agents(cx);
        // A fresh install is greeted where the empty tab is, instead of with a bare shell.
        if this.first_run.on {
            this.start_first_run(cx);
        } else if !welcome && this.workspace.terminals.is_empty() && !this.nav.overview() {
            this.launch(false, None, cx);
        }
        this
    }

    fn initial(
        host: crate::attach::Host,
        store: Store,
        workspace: Workspace,
        nav: Nav,
        search: Search,
        cx: &mut Context<Self>,
    ) -> Self {
        let since = workspace.last_left;
        let overview = nav.overview();
        Self {
            away: None,
            diagnostics: None,
            diagnostics_away: None,
            settings: None,
            sidebar: Default::default(),
            regions: render::session_keys::Regions::new(cx),
            peek: None,
            host,
            hosts: Default::default(),
            redraw: None,
            phones: Default::default(),
            machines: Vec::new(),
            statusbar: None,
            copied: None,
            copied_seq: 0,
            first_run: first_run::FirstRun::load(&workspace),
            hooks: Default::default(),
            search,
            store,
            workspace,
            facts: Default::default(),
            recent_dirs: Default::default(),
            title_drag: false,
            error: None,
            unsure: None,
            remote_note: None,
            pending_route: None,
            restarting: false,
            reconnecting: false,
            nav,
            overview: OverviewState {
                filter_space: None,
                changed_only: false,
                closed_only: false,
                hover_task: None,
                fresh_todo: None,
                fold_on_release: false,
                was_shown: false,
                since,
                show_stale: false,
                show_closed: false,
                show_running: false,
                show_review: false,
                show_hidden: false,
                agent: None,
                drawer: None,
                ci: Default::default(),
                drop_over: None,
                lift: None,
                lift_seq: 0,
                shake: None,
                column_width: None,
                spots: Default::default(),
                toast: None,
                toast_seq: 0,
                card_menu: None,
                here: None,
                here_more: None,
                cleanup: vec![],
                cleanup_index: 0,
                cleanup_results: HashMap::new(),
                cleanup_review: false,
                review_output: None,
                review_changes: None,
                #[cfg(feature = "visual-test")]
                review_output_points: [None; 5],
                review_rest: Vec::new(),
                reply: Default::default(),
                scroll: gpui::ScrollHandle::new(),
                columns: Default::default(),
                welcome: overview,
                focus: cx.focus_handle(),
                card_focus: cx.focus_handle(),
                keyboard_card: None,
                column_scroll: gpui::ScrollHandle::new(),
                manager: Default::default(),
                #[cfg(feature = "visual-test")]
                toggle_at: None,
            },
            tasks: TaskUi::default(),
            layout: LayoutState {
                branches: Default::default(),
                panes: HashMap::new(),
                reading: HashMap::new(),
                landing: None,
                drag: None,
                split_bounds: HashMap::new(),
                drop: Default::default(),
                split_target: None,
                opening: None,
                pending_command: None,
                menu: None,
                tab_menu: None,
                hovered_tab: None,
                session_menu: None,
                done_open: None,
                subagents_toggled: HashMap::new(),
                subagents_all: HashSet::new(),
                workflows_open: HashSet::new(),
                space_menu: None,
                space_removing: None,
                choosing_dir: None,
                folder_field: None,
                space_quieting: false,
                name_after_add: None,
                space_switch: false,
                renaming_space: None,
                icon_menu: None,
                confirm_close: None,
                interrupting: None,
                worktree_form: None,
                renaming_tab: None,
                tab_scroll: gpui::ScrollHandle::new(),
                revealed_tab: None,
                renaming_session: None,
                changes: HashMap::new(),
                changes_seen: 0,
                reopened: HashSet::new(),
                completing: HashMap::new(),
                completing_seq: 0,
                pending_marks: HashMap::new(),
                spots: Default::default(),
            },
            attention: Attention {
                phases: HashMap::new(),
                seen: HashMap::new(),
                unseen: HashSet::new(),
                reported: HashMap::new(),
            },
            resuming: Resuming {
                resumed: HashMap::new(),
                held: None,
            },
        }
    }
    /// Takes a snapshot unless a newer one already arrived by another reply.
    #[cfg(feature = "visual-test")]
    fn apply_workspace(&mut self, w: Workspace, cx: &mut Context<Self>) {
        if w.revision >= self.workspace.revision {
            self.replace_workspace(w, cx);
        }
    }
    fn apply_host_workspace(
        &mut self,
        instance: Option<&str>,
        w: Workspace,
        cx: &mut Context<Self>,
    ) {
        let first_snapshot = self.store.workspace_instance().is_none();
        if self
            .store
            .accept_workspace(instance, w.revision, self.workspace.revision)
        {
            if first_snapshot {
                self.search.retire_messages();
                // A restarted host closes tabs with nothing to pick up, the shown one too.
                self.follow_closed_tab(&w);
            }
            self.replace_workspace(w, cx);
        }
    }
    fn replace_workspace(&mut self, mut w: Workspace, cx: &mut Context<Self>) {
        if self.overview.cleanup_review || self.store.closing_completed() {
            self.follow_closed_tab(&w);
        }
        if let Some(id) = self.overview.cleanup.get(self.overview.cleanup_index) {
            let old = self.workspace.agent_sessions.iter().find(|s| &s.id == id);
            let new = w.agent_sessions.iter().find(|s| &s.id == id);
            let settled = new.filter(|b| {
                old.is_some_and(|a| a.outcome != b.outcome && b.outcome != Outcome::Open)
            });
            if let Some(b) = settled {
                // Remember what each queued session became while its card was selected.
                self.overview
                    .cleanup_results
                    .insert(id.clone(), b.outcome.clone());
            }
            if new.is_none() || settled.is_some() {
                let queue = &self.overview.cleanup;
                self.overview.cleanup_index = cleanup::available_step(
                    &w,
                    queue,
                    self.overview.cleanup_index + 1..queue.len(),
                )
                .unwrap_or(queue.len());
            }
        }
        // Keep the local drag preview until mouse-up while accepting the rest of the snapshot.
        if let Some(drag) = &mut self.layout.drag
            && !drag.preserve_preview(&mut self.workspace, &mut w)
        {
            self.layout.drag = None;
        }
        if self.hosts.embedded && !self.workspace.settings.notifications && w.settings.notifications
        {
            crate::desktop::notifications_enable();
        }
        let old_spaces = std::mem::replace(&mut self.workspace, w).spaces;
        self.refresh_resumes();
        self.follow_removed_spaces(&old_spaces);
        self.facts.forget();
        self.first_run_follow(cx);
        if let Some(view) = &self.settings
            && view.read(cx).values != self.workspace.settings
        {
            view.update(cx, |v, cx| {
                v.values = self.workspace.settings.clone();
                cx.notify();
            });
        }
        self.sync_panes(cx);
    }
    pub(crate) fn receive_recognition(
        &mut self,
        status: RecognitionStatus,
        cx: &mut Context<Self>,
    ) {
        let revision = status.workspace_revision;
        let previous = self.store.recognition();
        let agents_changed = previous.terminal_agents != status.terminal_agents;
        let remote_changed = previous.remote != status.remote;
        let titles_changed = previous.terminal_titles != status.terminal_titles;
        // The window observes embedded workbenches to update the other machines' cards.
        let remote_cards_changed = self.hosts.embedded
            && (previous.first_prompts() != status.first_prompts()
                || previous.terminal_modes != status.terminal_modes);
        // Workspace refresh and plugin reload notify when they apply.
        let redraw = self.store.link_down()
            || agents_changed
            || remote_changed
            || remote_cards_changed
            || previous.phase != status.phase
            || previous.detail != status.detail
            || previous.host_state_interrupted != status.host_state_interrupted
            || previous.failed_workers != status.failed_workers
            || previous.workspace_write_error != status.workspace_write_error
            || previous.terminal_hints != status.terminal_hints
            || previous.terminal_notes != status.terminal_notes
            || previous.unread_logs != status.unread_logs
            || previous.terminal_commands != status.terminal_commands
            || previous.terminal_launches != status.terminal_launches
            || previous.terminal_reports != status.terminal_reports
            || trust_asked(previous) != trust_asked(&status);
        self.follow_plugins(status.plugins_revision, cx);
        if remote_changed {
            self.refresh_remote_settings(&status.remote, cx);
        }
        self.store.set_recognition(status, self.workspace.revision);
        if self.store.follow(revision, self.workspace.revision) {
            self.sync(cx);
        }
        if agents_changed {
            self.mark_pane_agents(cx);
        }
        if redraw {
            self.refresh_resumes();
            cx.notify();
        } else if titles_changed {
            self.terminal_titles_changed(cx);
        }
    }
    /// Puts `text` on the clipboard and marks the button `key` as having copied it.
    pub(super) fn copy_text(&mut self, key: &'static str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.copied_seq += 1;
        let seq = self.copied_seq;
        self.copied = Some((key, seq));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.copied.is_some_and(|(_, s)| s == seq) {
                    this.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    /// A copy button's text: its own label, or 「✓ 已复制」 right after it copied.
    pub(super) fn copy_label(&self, key: &'static str, label: &'static str) -> &'static str {
        if self.copied.is_some_and(|(k, _)| k == key) {
            t!("✓ 已复制")
        } else {
            label
        }
    }
}
