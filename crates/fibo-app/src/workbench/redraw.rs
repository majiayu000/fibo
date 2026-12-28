//! What a frame redraws. A terminal printing asks for a frame every time it draws, and
//! re-laying out the sidebar's rows on each was nearly 90% of such a frame (2000
//! sessions, 45 rows listed: 74 M instructions a frame, 9 M without the sidebar). So
//! the sidebar is its own cached view: it draws again when the workbench notifies,
//! never because only a pane did. The tab strip is one too (`tab_strip.rs`).
use super::*;
use crate::ui::theme::Flat as F;
use fibo_core::{agent::Agent, quota::Quota};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

mod async_cache;
mod tab_strip;
mod turning;
pub(in crate::workbench) use turning::Layer;

/// How long the sidebar and the tab strip may show what they drew while the rest of the
/// window keeps drawing: a change that reached the window without a workbench notify (a
/// child view's own state, a clock) shows within this.
const CATCH_UP: Duration = Duration::from_secs(1);

pub(super) struct Quotas {
    pub(super) readings: Vec<(Agent, Quota)>,
    pub(super) pace: Vec<(Agent, fibo_core::quota::pace::Pace)>,
}

/// The newest account limits per CLI, worked out at most once a second per workspace
/// revision: every pane header asks, and finding them looks at each session's content.
/// Plugin quota files are read off the UI thread (`async_cache`) so `render()` never does
/// synchronous filesystem I/O.
pub(super) fn quotas(w: &Workspace, now: u64, host: &crate::attach::Host) -> Rc<Quotas> {
    type Seen = Option<(usize, u64, u64, u64, Rc<Quotas>)>;
    thread_local!(static SEEN: std::cell::RefCell<Seen> = const { std::cell::RefCell::new(None) });
    let generation = host
        .quota_source()
        .unwrap_or_else(async_cache::plugin_quota_generation);
    SEEN.with_borrow_mut(|seen| match seen {
        Some((at, r, t, g, q))
            if *at == at_of(w) && *r == w.revision && *t == now && *g == generation =>
        {
            q.clone()
        }
        _ => {
            // Plugins' readings are files on their machine: an attached window shows the
            // other machine's, as its host reads them there; local files come from the
            // background-refreshed cache.
            let readings = if host.attached() {
                let plugins = host.quotas();
                fibo_core::quota::latest(w, &plugins, now)
            } else {
                let plugins = async_cache::cached_plugin_quotas();
                fibo_core::quota::latest(w, &plugins, now)
            };
            let pace = readings
                .iter()
                .filter_map(|(agent, q)| {
                    fibo_core::quota::pace::recent(w, *agent, q, now).map(|p| (*agent, p))
                })
                .collect();
            let q = Rc::new(Quotas { readings, pace });
            *seen = Some((at_of(w), w.revision, now, generation, q.clone()));
            q
        }
    })
}

/// Which workspace a reading is of: a window that holds several hosts' workspaces asks with
/// each, and their revisions count independently. Each stays where its view put it.
fn at_of(w: &Workspace) -> usize {
    std::ptr::from_ref(w) as usize
}

/// Each open conversation's context reading, once a second per revision like `quotas`: every
/// pane header asks each frame, and Claude's status-line files are read off the UI thread.
pub(super) fn context_fills(
    w: &Workspace,
    now: u64,
    attached: bool,
) -> Rc<fibo_core::context_fill::Fills> {
    type Seen = Option<(
        usize,
        u64,
        u64,
        Option<u64>,
        Rc<fibo_core::context_fill::Fills>,
    )>;
    thread_local!(static SEEN: std::cell::RefCell<Seen> = const { std::cell::RefCell::new(None) });
    let generation = (!attached).then(async_cache::saved_fills_generation);
    SEEN.with_borrow_mut(|seen| match seen {
        Some((at, r, t, g, f))
            if *at == at_of(w) && *r == w.revision && *t == now && *g == generation =>
        {
            f.clone()
        }
        _ => {
            // In-memory readings are immediate; disk-backed Claude status files come from
            // the background-refreshed cache.
            let fills = Rc::new(async_cache::merge_context_fills(w, attached));
            *seen = Some((at_of(w), w.revision, now, generation, fills.clone()));
            fills
        }
    })
}

/// Tab names, worked out at most once a second per workspace revision, terminal titles
/// and focus, all tabs together: every frame names every tab, and naming them looks at
/// every session.
pub(super) fn tab_name(
    w: &Workspace,
    tab: &Tab,
    titles: &std::collections::HashMap<String, String>,
    focused: Option<&str>,
    now: u64,
) -> String {
    type Key = (
        usize,
        u64,
        u64,
        Option<String>,
        std::collections::HashMap<String, String>,
    );
    type Seen = Option<(Key, Vec<(Tab, String)>)>;
    thread_local!(static SEEN: std::cell::RefCell<Seen> = const { std::cell::RefCell::new(None) });
    SEEN.with_borrow_mut(|seen| {
        let fresh = seen.as_ref().is_some_and(|((at, r, t, f, ts), _)| {
            *at == at_of(w)
                && *r == w.revision
                && *t == now
                && f.as_deref() == focused
                && ts == titles
        });
        if !fresh {
            let key = (
                at_of(w),
                w.revision,
                now,
                focused.map(str::to_owned),
                titles.clone(),
            );
            // Every tab at once: they share one walk over the sessions.
            let names = w.tabs.iter().cloned().zip(w.tab_titles(titles, focused));
            *seen = Some((key, names.collect()));
        }
        // A rename asks with the title cleared, so the whole tab is the key.
        let names = &mut seen.as_mut().expect("set above").1;
        if let Some((_, name)) = names.iter().find(|(t, _)| t == tab) {
            return name.clone();
        }
        let name = w.tab_title(tab, titles, focused);
        names.push((tab.clone(), name.clone()));
        name
    })
}

pub(super) struct Redraw {
    pub(super) sidebar: Entity<SidebarView>,
    strip: Entity<tab_strip::TabStripView>,
    /// An empty view inside the workbench: notifying it redraws the workbench (its
    /// parent) without asking the sidebar to draw again.
    tick: Entity<Tick>,
    /// True when `pane_changed` requested this frame (distinguishing real pane updates
    /// from cursor-blink-only or overlay-only ticks).
    tick_pending: Cell<bool>,
    /// True when `machine_breath` woke only `SidebarView`.
    sidebar_breath_only: Cell<bool>,
    /// Deduplicates the 16 ms tab overflow check.
    overflow_check_pending: Cell<bool>,
    marks: Rc<turning::Marks>,
    turning: Entity<turning::Turning>,
    board_marks: Rc<super::board::BoardMarks>,
    board_body: Entity<super::board::BoardBodyView>,
    board_motion: Entity<super::board::BoardMotionView>,
}

pub(super) struct Tick;
impl Render for Tick {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

pub(super) struct SidebarView {
    workbench: gpui::WeakEntity<Workbench>,
    drawn: Cell<Instant>,
    /// The workbench notified since the sidebar last drew, so it draws this frame.
    asked: Cell<bool>,
    /// A catch-up draw is already set for later.
    due: Cell<bool>,
    window_observer: bool,
    _watch: gpui::Subscription,
}
impl Render for SidebarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.window_observer {
            self.window_observer = true;
            cx.observe_window_activation(window, |view, window, cx| {
                let active = window.is_window_active();
                let _ = view
                    .workbench
                    .update(cx, |w, _| w.sidebar.motion.set_window_active(active));
                view.asked.set(true);
                cx.notify();
            })
            .detach();
        }
        self.drawn.set(Instant::now());
        self.asked.set(false);
        #[cfg(feature = "visual-test")]
        {
            SIDEBAR_DRAWS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            FIRED.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        let view = cx.entity();
        self.workbench
            .update(cx, |w, cx| {
                w.sidebar
                    .motion
                    .set_window_active(window.is_window_active());
                // The column's motion draws it again next frame, it alone; once that
                // settles nothing asks.
                w.sidebar.motion.settle();
                if let Some(r) = &w.redraw {
                    r.marks.clear();
                }
                if w.sidebar.motion.moving() {
                    window.on_next_frame(move |_, cx| ask(&view, cx));
                }
                let name = w
                    .workspace
                    .spaces
                    .iter()
                    .find(|s| s.id == w.nav.space)
                    .map_or(t!("工作空间").to_owned(), |s| s.name.clone());
                w.sidebar_view(&name, cx).map(|sidebar| {
                    sidebar
                        .id("sidebar-focus")
                        .track_focus(&w.regions.sidebar)
                        .tab_group()
                        .focus_visible(super::render::session_keys::focus_ring)
                        .into_any_element()
                })
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| gpui::Empty.into_any_element())
    }
}

impl Workbench {
    fn redraw(&mut self, cx: &mut Context<Self>) -> &Redraw {
        self.redraw.get_or_insert_with(|| {
            let workbench = cx.entity();
            let sidebar = cx.new(|cx| SidebarView {
                workbench: workbench.downgrade(),
                drawn: Cell::new(Instant::now()),
                asked: Cell::new(true),
                due: Cell::new(false),
                window_observer: false,
                _watch: cx.observe(&workbench, |view: &mut SidebarView, _, cx| {
                    view.asked.set(true);
                    cx.notify();
                }),
            });
            let strip = tab_strip::TabStripView::new(&workbench, cx);
            let marks = Rc::new(turning::Marks::default());
            let board_marks = Rc::new(super::board::BoardMarks::default());
            let board_body = super::board::BoardBodyView::new(&workbench, board_marks.clone(), cx);
            let board_motion = super::board::BoardMotionView::new(board_marks.clone(), cx);
            Redraw {
                sidebar,
                strip,
                tick: cx.new(|_| Tick),
                tick_pending: Cell::new(false),
                sidebar_breath_only: Cell::new(false),
                overflow_check_pending: Cell::new(false),
                turning: cx.new(|_| turning::Turning {
                    marks: marks.clone(),
                }),
                marks,
                board_marks,
                board_body,
                board_motion,
            }
        })
    }
    /// Whether this frame was woken purely by a terminal cursor blink toggle (no pane output
    /// or workbench tick), so `cached_sidebar` should not trigger a 1 s `CATCH_UP` redraw.
    fn blink_alone(&self, cx: &Context<Self>) -> bool {
        self.layout
            .panes
            .values()
            .any(|p| p.read(cx).is_blink_only())
            || self
                .peek
                .as_ref()
                .is_some_and(|p| p.pane.read(cx).is_blink_only())
    }
    /// The sidebar for this frame: drawn again only if the workbench notified, else the
    /// last frame's, with a catch-up draw set for at most `CATCH_UP` from its last.
    pub(super) fn cached_sidebar(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let r = self.redraw.as_ref()?;
        let (view, strip) = (r.sidebar.clone(), r.strip.clone());
        let tick_pending = r.tick_pending.replace(false);
        let board_motion_tick = r.board_marks.take_motion_tick();
        let breath_only = r.sidebar_breath_only.replace(false);
        let quiet_frame = !tick_pending
            && (self.turning_alone(cx) || board_motion_tick || breath_only || self.blink_alone(cx));
        // Drawn embedded, the window's own sidebar stands beside it instead.
        let shown = !(self.sidebar.collapsed || self.hosts.embedded);
        let state = view.read(cx);
        // One catch-up for both cached views, from the older of their draws that waits.
        let waits = [
            (shown && !state.asked.get()).then(|| state.drawn.get()),
            strip.read(cx).waits(),
        ];
        let oldest = waits.into_iter().flatten().min();
        let catch_up = (catch_up_on() && !quiet_frame)
            .then_some(oldest)
            .flatten()
            .filter(|_| !state.due.replace(true))
            .map(|drawn| CATCH_UP.saturating_sub(drawn.elapsed()));
        if let Some(wait) = catch_up {
            #[cfg(feature = "visual-test")]
            {
                use std::sync::atomic::Ordering::Relaxed;
                CATCH_UPS.fetch_add(1, Relaxed);
                CHAINED.fetch_add(usize::from(FIRED.load(Relaxed)), Relaxed);
            }
            let later = view.clone();
            let draw = move |cx: &mut gpui::App| {
                ask(&later, cx);
                tab_strip::ask(&strip, cx);
            };
            if wait.is_zero() {
                window.on_next_frame(move |_, cx| draw(cx));
            } else {
                cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(wait).await;
                    cx.update(draw);
                })
                .detach();
            }
        }
        if !shown {
            return None;
        }
        let style = gpui::StyleRefinement::default()
            .w(px(self.sidebar_width()))
            .h_full()
            .min_h_0()
            .flex_shrink_0();
        Some(view.cached(style).into_any_element())
    }
    /// How wide the sidebar is in the current layout.
    pub(super) fn sidebar_width(&self) -> f32 {
        if self.sidebar.preset().group == fibo_core::sidebar::Grouping::Recent {
            F::WIDTH
        } else {
            T::SIDEBAR
        }
    }
    /// Drawn over the window's content: the status bar's popover, and the empty view a
    /// pane's change redraws through.
    pub(super) fn overlays(&self, cx: &Context<Self>) -> Vec<gpui::AnyElement> {
        let tick = self
            .redraw
            .as_ref()
            .map(|r| r.tick.clone().into_any_element());
        let popover = self
            .statusbar_popover(cx)
            .map(IntoElement::into_any_element);
        popover.into_iter().chain(tick).collect()
    }
    /// A pane drew or changed: the workbench shows its title, bell and header, so it
    /// draws again, the sidebar does not.
    pub(super) fn pane_changed(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "visual-test")]
        PANE_CHANGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if self.search.is_open() {
            self.search.maybe_invalidate(cx);
        }
        match self.redraw.as_ref() {
            Some(r) => {
                r.tick_pending.set(true);
                r.tick.update(cx, |_, cx| cx.notify());
            }
            None => cx.notify(),
        }
    }
    /// The strip and its ancestors show terminal titles. The sidebar's rows use the
    /// workspace's session names and can keep their draw when only a title changed.
    pub(super) fn terminal_titles_changed(&self, cx: &mut Context<Self>) {
        if let Some(r) = &self.redraw {
            tab_strip::ask(&r.strip, cx);
        }
    }
    /// Wakes only `SidebarView` for the connecting breath animation without dirtying
    /// `Workbench` or `TabStripView`.
    pub(super) fn wake_sidebar_breath(
        &self,
        pending: &'static std::sync::atomic::AtomicBool,
        every: Duration,
        cx: &Context<Self>,
    ) {
        use std::sync::atomic::Ordering::Relaxed;
        if pending.swap(true, Relaxed) {
            return;
        }
        let sidebar = self.redraw.as_ref().map(|r| r.sidebar.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(every).await;
            pending.store(false, Relaxed);
            if let Some(view) = sidebar {
                let _ = this.update(cx, |w, cx| {
                    if let Some(r) = &w.redraw {
                        r.sidebar_breath_only.set(true);
                    }
                    ask(&view, cx);
                });
            } else {
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }
    pub(super) fn board_marks(&self) -> Option<Rc<super::board::BoardMarks>> {
        self.redraw.as_ref().map(|r| r.board_marks.clone())
    }
    pub(super) fn board_views(
        &self,
    ) -> Option<(
        Entity<super::board::BoardBodyView>,
        Entity<super::board::BoardMotionView>,
    )> {
        self.redraw
            .as_ref()
            .map(|r| (r.board_body.clone(), r.board_motion.clone()))
    }
    pub(super) fn claim_overflow_check(&self) -> bool {
        self.redraw
            .as_ref()
            .is_none_or(|r| !r.overflow_check_pending.replace(true))
    }
    pub(super) fn finish_overflow_check(&self) {
        if let Some(r) = &self.redraw {
            r.overflow_check_pending.set(false);
        }
    }
    /// Draws the window again next frame the way a pane's change does: the sidebar keeps
    /// its draw.
    pub(super) fn next_pane_frame(&self, window: &Window) {
        if let Some(tick) = self.redraw.as_ref().map(|r| r.tick.clone()) {
            window.on_next_frame(move |_, cx| tick.update(cx, |_, cx| cx.notify()));
        }
    }
    /// A new pane: redraws through `pane_changed`, and its asks (`$EDITOR` for a
    /// ⌘-clicked `file:line` runs in a new tab) reach the workbench.
    pub(super) fn adopt_pane(pane: &Entity<Pane>, cx: &mut Context<Self>) {
        cx.observe(pane, |this, _, cx| this.pane_changed(cx))
            .detach();
        cx.subscribe(pane, |this, pane, event, cx| match event {
            crate::terminal::pane::PaneEvent::Focused => {
                let terminal = pane.read(cx).terminal_id();
                // A terminal can take focus and consume the click before it bubbles.
                if this.nav.focused.as_deref() != Some(terminal)
                    && this.layout.panes.get(terminal) == Some(&pane)
                {
                    this.nav.focused = Some(terminal.to_owned());
                    cx.notify();
                }
            }
            crate::terminal::pane::PaneEvent::Typed => this.typed_in_pane(&pane, cx),
            crate::terminal::pane::PaneEvent::Run { command, cwd } => {
                this.layout.pending_command = Some((command.clone(), cwd.clone()));
                this.launch(false, None, cx);
            }
            crate::terminal::pane::PaneEvent::PinnedAsk => cx.notify(),
        })
        .detach();
    }
    /// The start of a render: the sidebar's view exists, and a route that waited for
    /// its session opens. Inside a render a notify does not reach the sidebar or the tab
    /// strip, so they draw the new place next frame.
    pub(super) fn before_render(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.redraw(cx);
        self.settle_space_editor(window, cx);
        self.settle_reply(window, cx);
        self.begin_turning_frame();
        // Drop board motion marks once the board is no longer the active view.
        if !self.board_on_top()
            && let Some(r) = &self.redraw
        {
            r.board_marks.clear();
        }
        async_cache::refresh_plugin_quotas(self.host.attached(), cx);
        async_cache::refresh_context_fills(&self.workspace, self.host.attached(), cx);
        super::dir_seen::flush_pending(cx);
    }

    pub(super) fn settle_pending_route(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_route.is_none() {
            return;
        }
        self.open_pending_route(window, cx);
        if self.pending_route.is_none()
            && let Some((view, strip)) =
                (self.redraw.as_ref()).map(|r| (r.sidebar.clone(), r.strip.clone()))
        {
            window.on_next_frame(move |_, cx| {
                ask(&view, cx);
                tab_strip::ask(&strip, cx);
            });
        }
    }
}

/// Draws the sidebar next frame. Marked as asked, so the workbench drawing beside it
/// in that frame sets no further catch-up: a catch-up never sets off the next one.
pub(super) fn ask(view: &Entity<SidebarView>, cx: &mut gpui::App) {
    #[cfg(feature = "visual-test")]
    FIRED.store(true, std::sync::atomic::Ordering::Relaxed);
    view.update(cx, |v, cx| {
        v.due.set(false);
        v.asked.set(true);
        cx.notify();
    });
}

#[cfg(feature = "visual-test")]
impl Workbench {
    /// What a frame of the column's motion asks: the sidebar alone.
    pub fn visual_motion_frame(&self, cx: &mut gpui::App) {
        if let Some(r) = self.redraw.as_ref() {
            ask(&r.sidebar, cx);
        }
    }
}
#[cfg(feature = "visual-test")]
static CATCH_UPS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// A catch-up fired and the sidebar has not drawn since: one set now is set off by it.
#[cfg(feature = "visual-test")]
static FIRED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(feature = "visual-test")]
static CHAINED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(feature = "visual-test")]
static SIDEBAR_DRAWS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(feature = "visual-test")]
static PANE_CHANGED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Checks turn the catch-up off, so a sidebar that missed a change shows it.
fn catch_up_on() -> bool {
    #[cfg(feature = "visual-test")]
    if std::env::var_os("MOORING_NO_CATCH_UP").is_some() {
        return false;
    }
    true
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub fn visual_recognition(&self) -> (RecognitionStatus, u64) {
        (self.store.recognition().clone(), self.workspace.revision)
    }

    pub fn visual_shown_title(&self, cx: &gpui::App) -> String {
        self.workspace
            .tabs
            .iter()
            .find(|tab| Some(&tab.id) == self.nav.tab.as_ref())
            .map(|tab| self.tab_name(tab, cx))
            .unwrap_or_default()
    }

    /// Catch-up draws set so far, and whether the sidebar waits to draw: a window that
    /// only draws when asked must fall quiet once nothing changes.
    /// The last is how many a catch-up's own frame set: never one in a working build,
    /// however often the window draws by itself.
    pub fn visual_catch_ups(&self, cx: &gpui::App) -> (usize, bool, bool, usize) {
        use std::sync::atomic::Ordering::Relaxed;
        let view = self.redraw.as_ref().map(|r| r.sidebar.read(cx));
        let asked = view.is_some_and(|v| v.asked.get());
        let due = view.is_some_and(|v| v.due.get());
        (CATCH_UPS.load(Relaxed), asked, due, CHAINED.load(Relaxed))
    }
    /// Asks the sidebar and the tab strip to draw next frame, as a catch-up does.
    pub fn visual_ask_sidebar(&self, cx: &mut gpui::App) {
        if let Some(r) = &self.redraw {
            ask(&r.sidebar, cx);
            tab_strip::ask(&r.strip, cx);
        }
    }
    /// When the sidebar last drew, to check that terminal output leaves it alone.
    pub fn visual_sidebar_drawn(&self, cx: &gpui::App) -> Option<Instant> {
        Some(self.redraw.as_ref()?.sidebar.read(cx).drawn.get())
    }
    /// One change the sidebar must show: done the way a click does it.
    pub fn visual_redraw_step(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        let space = |n: usize| self.workspace.spaces[n].id.clone();
        match step {
            "collapse" | "expand" => self.toggle_sidebar(cx),
            "filter" | "unfilter" => self.click_space_chip(SpaceFilter::local(space(1)), cx),
            "pick-space" => self.pick_space(&space(2), cx),
            "focus" => {
                let id = self.workspace.terminals[5].id.clone();
                self.focus_terminal(&id, window, cx);
            }
            "rename" => {
                let space = &self.workspace.spaces[3];
                self.edit(
                    Edit::RenameSpace {
                        id: space.id.clone(),
                        seen: space.name.clone(),
                        name: not_ui!("改过名字的空间").into(),
                    },
                    cx,
                );
            }
            // The tab strip alone shows these: a tab beside the current one, so in view.
            "tab-switch" | "tab-rename" => {
                let tabs: Vec<_> = (self.workspace.tabs.iter())
                    .filter(|t| t.space == self.nav.space)
                    .map(|t| t.id.clone())
                    .collect();
                let at = (tabs.iter()).position(|t| Some(t) == self.nav.tab.as_ref());
                let id = match at {
                    None => tabs.first(),
                    Some(0) => tabs.get(1),
                    Some(n) => tabs.get(n - 1),
                };
                let id = id.expect("the probe's space has two tabs").clone();
                match step {
                    "tab-switch" => self.show_tab(&id, window, cx),
                    _ => self.edit(
                        Edit::RenameTab {
                            id,
                            title: not_ui!("改过名字的标签").into(),
                        },
                        cx,
                    ),
                }
            }
            other => panic!("unknown redraw step {other}"),
        }
    }
    /// Whether a rename step's new name came back from the host.
    pub fn visual_renamed(&self, step: &str) -> bool {
        match step {
            "tab-rename" => {
                (self.workspace.tabs.iter()).any(|t| t.title == not_ui!("改过名字的标签"))
            }
            _ => (self.workspace.spaces.iter()).any(|s| s.name == not_ui!("改过名字的空间")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::quotas;
    use fibo_core::agent::Agent;
    use fibo_core::content::Content;
    use fibo_core::model::{AgentSession, Outcome, Workspace};
    use fibo_core::quota::{Quota, Window};

    #[test]
    fn attached_panes_use_their_own_logged_context() {
        use fibo_core::context_fill::Fill;
        let mut here = super::super::tests::fixture();
        here.agent_sessions[0].current = true;
        let mut there = here.clone();
        let log = |used| {
            std::sync::Arc::new(Content {
                context: Some(Fill { used, window: 100 }),
                ..Default::default()
            })
        };
        here.content.insert("history".into(), log(51));
        there.content.insert("history".into(), log(84));
        assert_eq!(
            super::context_fills(&here, 10, false)["history"].percent(),
            51
        );
        assert_eq!(
            super::context_fills(&there, 10, true)["history"].percent(),
            84
        );
        there.content.clear();
        there.revision += 1;
        assert!(super::context_fills(&there, 10, true).is_empty());
    }

    #[test]
    fn tab_names_follow_the_title_and_revision() {
        use fibo_core::model::Tab;
        let mut w = Workspace::default();
        let tab = |title: &str| Tab {
            id: "t".into(),
            space: "s".into(),
            default_task: None,
            title: title.into(),
            layout: None,
        };
        let titles = std::collections::HashMap::new();
        let name = |w: &Workspace, t: &Tab| super::tab_name(w, t, &titles, None, 5);
        assert_eq!(name(&w, &tab("甲")), "甲");
        // Renaming shows the automatic name with the title cleared, in the same second.
        assert_eq!(name(&w, &tab("")), w.tab_title(&tab(""), &titles, None));
        assert_eq!(name(&w, &tab("乙")), "乙");
        w.revision += 1;
        assert_eq!(name(&w, &tab("甲")), "甲");
    }

    #[test]
    fn quotas_show_a_new_reading_by_the_next_second_or_revision() {
        let reading = |used| Content {
            quota: Some(Quota {
                error: String::new(),
                at: 1000,
                plan: String::new(),
                windows: vec![Window {
                    minutes: 300,
                    used,
                    resets_at: 9000,
                    name: String::new(),
                }],
            }),
            ..Default::default()
        };
        let mut w = Workspace {
            agent_sessions: vec![
                AgentSession {
                    id: "a".into(),
                    runtime: Agent::Codex,
                    cli_session_id: "a".into(),
                    terminal: None,
                    current: false,
                    task: None,
                    outcome: Outcome::Open,
                    updated: 0,
                    cwd: "/tmp".into(),
                    transcript: String::new(),
                    binding: None,
                    name: String::new(),
                }
                .into(),
            ],
            ..Default::default()
        };
        w.content
            .insert("a".into(), std::sync::Arc::new(reading(10)));
        let used =
            |w: &Workspace, now| quotas(w, now, &Default::default()).readings[0].1.windows[0].used;
        assert_eq!(used(&w, 2000), 10);
        w.content
            .insert("a".into(), std::sync::Arc::new(reading(90)));
        assert_eq!(
            used(&w, 2000),
            10,
            "same second and revision: the worked-out one"
        );
        assert_eq!(used(&w, 2001), 90);
        w.content
            .insert("a".into(), std::sync::Arc::new(reading(50)));
        w.revision += 1;
        assert_eq!(used(&w, 2001), 50);
    }
}
