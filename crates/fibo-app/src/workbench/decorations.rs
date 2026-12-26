//! Plugin pane decorations (`fibo_core::decoration`): each command runs in the
//! background for the pane's directory and session, and the line it last printed is drawn
//! in the pane's title bar or its title's hover card. Drawing only reads what is cached;
//! a line due again is shown as it was until the new run lands.
use super::*;
use fibo_core::decoration::{self, Decoration, Pane as DecoratedPane, Place, Tone};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

struct Shown {
    ran: Instant,
    line: Option<String>,
    running: bool,
    polling: bool,
}
/// Consumers share a run for the same decoration facts within their own workbench.
type DecorationKey = (gpui::EntityId, usize, DecoratedPane);
static SHOWN: LazyLock<Mutex<HashMap<DecorationKey, Shown>>> = LazyLock::new(Default::default);
/// Runs not drawn for this long are forgotten once the cache grows.
const FORGET: Duration = Duration::from_secs(600);
const KEEP: usize = 256;

/// Bumped by `forget`: a run that started before it reports a decoration that may no longer
/// be at its index, so what it finds is dropped.
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Whether a run started in generation `started` may still write its line.
fn current(started: u64) -> bool {
    GENERATION.load(std::sync::atomic::Ordering::SeqCst) == started
}

/// Drops every cached line: the decorations were reloaded and their indexes moved.
pub(super) fn forget() {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut shown) = SHOWN.lock() {
        shown.clear();
    }
}

/// A pane's decoration lines, by where they go.
#[derive(Default)]
pub(super) struct Lines {
    pub(super) title: Vec<(String, Tone)>,
    pub(super) tip: Vec<String>,
}

fn any_shown_pane(
    zoomed: Option<&str>,
    in_tab: impl FnOnce() -> Vec<String>,
    mut matches: impl FnMut(&str) -> bool,
) -> bool {
    match zoomed {
        Some(id) => matches(id),
        None => in_tab().iter().any(|id| matches(id)),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum PluginRefresh {
    Local,
    Attached,
}

fn plugin_refresh(store: &Store, revision: u64, attached: bool) -> Option<PluginRefresh> {
    store.plugins_changed(revision).then_some(if attached {
        PluginRefresh::Attached
    } else {
        PluginRefresh::Local
    })
}

impl Workbench {
    /// Plugins were read again: decorations and WASM sidebars cache by position and file, and
    /// which Agents exist may have changed, so all of that starts afresh.
    pub(super) fn plugins_read_again(&mut self, cx: &mut Context<Self>) {
        forget();
        self.sidebar.wasm = Default::default();
        self.refresh_agent_choices(cx);
        cx.refresh_windows();
    }
    pub(super) fn refresh_agent_choices(&mut self, cx: &mut Context<Self>) {
        self.host.forget_agents();
        self.tasks.found = None;
        self.probe_agents(cx);
    }
    /// Only this machine's host can invalidate the process-wide plugin directory.
    pub(super) fn follow_plugins(&mut self, revision: u64, cx: &mut Context<Self>) {
        match plugin_refresh(&self.store, revision, self.host.attached()) {
            Some(PluginRefresh::Local) => {
                fibo_core::plugin::reload();
                self.plugins_read_again(cx);
            }
            Some(PluginRefresh::Attached) => {
                self.host.ask_quotas_again();
                self.refresh_agent_choices(cx);
                cx.notify();
            }
            None if self.host.attached() && self.host.agent_revision() == 0 => {
                self.refresh_agent_choices(cx);
            }
            None => (),
        }
    }
    fn decoration_pane_for(&self, terminal: &str, cx: &gpui::App) -> Option<DecoratedPane> {
        let ctx = self.action_context(terminal, Some(cx));
        if ctx.cwd.is_empty() {
            return None;
        }
        Some(DecoratedPane {
            cwd: ctx.cwd,
            agent: ctx.agent,
            session: ctx.session_id,
            last: self
                .store
                .recognition()
                .terminal_commands
                .get(terminal)
                .copied(),
        })
    }
    fn decoration_still_shown(&self, expected: &DecoratedPane, cx: &gpui::App) -> bool {
        if self.away.is_some()
            || self.overview_active()
            || self.nav.task_detail.is_some()
            || self.tasks.form.is_some()
        {
            return false;
        }
        // The run belongs to the facts, not to whichever pane first drew them.
        any_shown_pane(
            self.nav.zoomed.as_deref(),
            || {
                self.nav
                    .tab
                    .as_ref()
                    .map_or_else(Vec::new, |tab| self.workspace.tab_terminals(tab))
            },
            |id| self.decoration_pane_for(id, cx).as_ref() == Some(expected),
        )
    }
    pub(super) fn pane_decorations(&self, terminal: &str, cx: &Context<Self>) -> Lines {
        let mut lines = Lines::default();
        if decoration::all().is_empty() {
            return lines;
        }
        let Some(pane) = self.decoration_pane_for(terminal, cx) else {
            return lines;
        };
        for (i, d) in decoration::all().iter().enumerate() {
            if !d.shown(&pane) {
                continue;
            }
            if let Some(line) = self.decoration_line(i, d, &pane, cx) {
                match d.place {
                    Place::Title => lines.title.push((line, d.tone)),
                    Place::Tip => lines.tip.push(line),
                }
            }
        }
        lines
    }
    /// The cached line; a missing or due one is run in the background, which refreshes in
    /// the background while the window is active and the pane is still shown, waking the
    /// UI only when the output actually changes.
    fn decoration_line(
        &self,
        i: usize,
        d: &'static Decoration,
        pane: &DecoratedPane,
        cx: &Context<Self>,
    ) -> Option<String> {
        let mut shown = SHOWN.lock().ok()?;
        let key = (cx.entity_id(), i, pane.clone());
        let old = match shown.get(&key) {
            Some(s) if s.running || s.polling || s.ran.elapsed() < d.refresh() => {
                return s.line.clone();
            }
            Some(s) => s.line.clone(),
            None => None,
        };
        if shown.len() > KEEP {
            shown.retain(|_, s| s.running || s.polling || s.ran.elapsed() < FORGET);
        }
        shown.insert(
            key.clone(),
            Shown {
                ran: Instant::now(),
                line: old.clone(),
                running: true,
                polling: true,
            },
        );
        drop(shown);
        let generation = GENERATION.load(std::sync::atomic::Ordering::SeqCst);
        cx.spawn(async move |this, cx| {
            loop {
                let pane = key.2.clone();
                let line = cx
                    .background_spawn(async move {
                        d.run(&pane).unwrap_or_else(|e| {
                            log::warn!("窗格装饰 {}：{e}", d.id);
                            None
                        })
                    })
                    .await;
                if !current(generation) {
                    return;
                }
                let changed = SHOWN.lock().is_ok_and(|mut shown| {
                    let before = shown.insert(
                        key.clone(),
                        Shown {
                            ran: Instant::now(),
                            line: line.clone(),
                            running: false,
                            polling: true,
                        },
                    );
                    before.and_then(|s| s.line) != line
                });
                // The line is drawn in the pane's title: redraw the way a pane's change does,
                // so the sidebar and tab strip keep their draw (R1). Never wake the UI when
                // the output stayed identical.
                if changed {
                    let _ = this.update(cx, |this, cx| this.pane_changed(cx));
                }
                cx.background_executor().timer(d.refresh()).await;
                if !current(generation) {
                    return;
                }
                let keep = this
                    .read_with(cx, |this, cx| this.decoration_still_shown(&key.2, cx))
                    .unwrap_or(false);
                if !keep {
                    if let Ok(mut shown) = SHOWN.lock()
                        && let Some(entry) = shown.get_mut(&key)
                    {
                        entry.polling = false;
                    }
                    return;
                }
            }
        })
        .detach();
        old
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin_store(revision: u64) -> Store {
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        let mut store = Store::new("/nonexistent/fibo.sock".into(), tx);
        assert!(store.observe_instance("first"));
        store.set_recognition(
            RecognitionStatus {
                plugins_revision: revision,
                ..Default::default()
            },
            0,
        );
        store
    }

    #[test]
    fn the_first_plugin_change_from_zero_refreshes_once() {
        let mut store = plugin_store(0);
        assert_eq!(plugin_refresh(&store, 0, false), None);
        assert_eq!(plugin_refresh(&store, 1, false), Some(PluginRefresh::Local));
        store.set_recognition(
            RecognitionStatus {
                plugins_revision: 1,
                ..Default::default()
            },
            0,
        );
        assert!(store.observe_instance("first"));
        assert_eq!(plugin_refresh(&store, 1, false), None);
    }

    #[test]
    fn a_replacement_with_the_same_plugins_revision_still_refreshes_after_a_receipt() {
        let mut store = plugin_store(1);
        assert!(store.observe_receipt(Some("first"), Some("second")));
        assert!(store.accept_workspace(Some("second"), 0, 0));
        assert!(!store.observe_instance("first"));
        assert!(store.observe_instance("second"));
        assert_eq!(plugin_refresh(&store, 1, false), Some(PluginRefresh::Local));
        assert_eq!(
            plugin_refresh(&store, 1, true),
            Some(PluginRefresh::Attached)
        );
        store.set_recognition(store.recognition().clone(), 0);
        assert_eq!(plugin_refresh(&store, 1, true), None);
    }

    #[test]
    fn a_host_before_plugin_revisions_refreshes_only_on_replacement() {
        let mut store = plugin_store(0);
        let mut old = serde_json::to_value(store.recognition()).unwrap();
        old.as_object_mut().unwrap().remove("plugins_revision");
        let status: RecognitionStatus = serde_json::from_value(old).unwrap();
        assert!(store.observe_instance("older"));
        assert_eq!(
            plugin_refresh(&store, status.plugins_revision, false),
            Some(PluginRefresh::Local)
        );
        store.set_recognition(status, 0);
        assert_eq!(plugin_refresh(&store, 0, false), None);
    }

    #[test]
    fn an_attached_plugin_change_never_reloads_local_files() {
        let store = plugin_store(1);
        assert_eq!(
            plugin_refresh(&store, 2, true),
            Some(PluginRefresh::Attached)
        );
    }

    #[test]
    fn a_visible_sibling_keeps_refreshing_the_shared_decoration() {
        let visible = || vec!["other".to_owned(), "same-facts".to_owned()];
        let matches = |id: &str| id == "same-facts";
        assert!(any_shown_pane(None, visible, matches));
        assert!(any_shown_pane(Some("same-facts"), Vec::new, matches));
        assert!(!any_shown_pane(Some("other"), visible, matches));
    }

    /// A run still going when plugins reload finds its generation gone and writes nothing.
    #[test]
    fn a_run_from_before_a_reload_may_not_write_its_line() {
        let started = GENERATION.load(std::sync::atomic::Ordering::SeqCst);
        assert!(current(started));
        forget();
        assert!(!current(started));
    }
}
