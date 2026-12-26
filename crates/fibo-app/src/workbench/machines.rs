//! Connections, terminal previews and commands for other machines.
//! All sidebar layouts draw their rows from the owning workbench.
use super::peek::{Peek, RemoteTitle};
use super::*;
use crate::machines::Remote;
use crate::terminal::pane::Pane;
use fibo_core::status::Status;
use fibo_remote::protocol::{Card, Phase};
use futures::StreamExt;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// How often machines.json and the relay pairings are looked at for a change.
const MACHINES_SCAN: std::time::Duration = std::time::Duration::from_secs(2);
/// How often a machine's round trip is timed.
const PING_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

fn latency_moved(before: Option<Duration>, now: Option<Duration>) -> bool {
    match (before, now) {
        (Some(a), Some(b)) => {
            let d = a.abs_diff(b);
            d > Duration::from_millis(5) && d * 5 > a
        }
        (a, b) => a.is_some() != b.is_some(),
    }
}

/// Whether machine `index`'s row `key` is the one currently in front (peek or hosted).
pub(super) fn machine_row_shown(
    front_route: Option<usize>,
    here: Option<&str>,
    index: usize,
    key: &str,
) -> bool {
    front_route == Some(index) && here == Some(key)
}

impl Workbench {
    /// Each machine in `<config>/machines.json`, not reached yet: `reach_hosts` reaches
    /// them once the window is drawn.
    pub(super) fn start_machines(host: &crate::attach::Host) -> Vec<Remote> {
        // Another machine's own view: no other machines beside it.
        if host.attached() {
            return Vec::new();
        }
        match crate::machines::load() {
            Ok(specs) => specs.into_iter().map(Remote::new).collect(),
            Err(e) => {
                log::warn!("读取其他电脑配置失败：{e}");
                Vec::new()
            }
        }
    }

    /// machines.json and the relay pairings kept while the window is open: `fibo remote
    /// join` in a terminal adds a machine or a way to one, and the window takes it without
    /// a restart. A file that does not read (half edited by hand) leaves the machines as
    /// they are. A window attached to one machine (「在新窗口打开」) runs its own forward
    /// there instead: when the way to it changes, that forward starts again the new way.
    pub(super) fn follow_machines_file(&mut self, cx: &mut Context<Self>) {
        let own = self.host.attached().then(|| self.host.name());
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = stopped.clone();
        cx.on_release(move |_, _| {
            stop.store(true, Ordering::Release);
        })
        .detach();
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let executor = cx.background_executor().clone();
        executor
            .spawn({
                let timer = executor.clone();
                async move {
                    let mut seen = crate::machines::signature();
                    while !stopped.load(Ordering::Acquire) && !tx.is_closed() {
                        timer.timer(MACHINES_SCAN).await;
                        if stopped.load(Ordering::Acquire) || tx.is_closed() {
                            return;
                        }
                        let now = crate::machines::signature();
                        if now == seen {
                            continue;
                        }
                        seen = now;
                        if crate::machines::load().is_err() {
                            continue;
                        }
                        if tx.unbounded_send(()).is_err() {
                            return;
                        }
                    }
                }
            })
            .detach();
        cx.spawn(async move |this, cx| {
            let way = |host: &str| Remote::new(crate::machines::current(host));
            let mut kept = own.as_deref().map(way);
            while rx.next().await.is_some() {
                if let (Some(host), Some(kept)) = (&own, kept.as_mut()) {
                    let fresh = way(host);
                    if !kept.same_way(&fresh) {
                        *kept = fresh;
                        let Ok(mut attached) = this.read_with(cx, |w, _| w.host.clone()) else {
                            return;
                        };
                        let restart = cx.background_executor().spawn(async move {
                            let result = attached.restart();
                            (attached, result)
                        });
                        // Restarts run in order. The registered forward can change even
                        // when the initial wait times out and its supervisor keeps trying.
                        let (attached, result) = restart.await;
                        if let Err(e) = result {
                            log::warn!("reaching {host} the new way: {e}");
                        }
                        if this
                            .update(cx, |w, cx| w.follow_forward(attached, cx))
                            .is_err()
                        {
                            return;
                        }
                    }
                    continue;
                }
                let Ok(()) = this.update(cx, |this, cx| {
                    this.reload_machines(cx);
                    cx.notify();
                }) else {
                    return;
                };
            }
        })
        .detach();
    }

    /// The new route may have delivered the workspace before restart returned.
    /// A refused change leaves the original route and its in-flight probe alone.
    pub(super) fn follow_forward(&mut self, attached: crate::attach::Host, cx: &mut Context<Self>) {
        if self.host.same_forward(&attached) {
            return;
        }
        self.host = attached;
        self.refresh_agent_choices(cx);
        if let Some(view) = &self.settings {
            view.update(cx, |view, cx| {
                view.agent_host = self.host.clone();
                cx.notify();
            });
        }
        cx.notify();
    }

    /// The round trip shown beside a machine's name, timed every `PING_EVERY` in the
    /// background while its route lasts; wakes the main thread only on change, and skips
    /// redrawing while the window is inactive.
    pub(super) fn time_machine(
        &mut self,
        host: String,
        socket: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(owner) = self.machine_of(&host).map(|m| Arc::downgrade(&m.view)) else {
            return;
        };
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let executor = cx.background_executor().clone();
        let bg_host = host.clone();
        let bg_owner = owner.clone();
        executor
            .spawn({
                let timer = executor.clone();
                async move {
                    let mut kept = None;
                    let mut last_rtt = None;
                    let mut last_route = None;
                    let mut recorded = false;
                    while bg_owner.strong_count() > 0 && !tx.is_closed() {
                        let (rtt, link) = crate::attach::round_trip(
                            &socket,
                            kept,
                            std::time::Duration::from_secs(10),
                        );
                        kept = link;
                        if bg_owner.strong_count() == 0 || tx.is_closed() {
                            return;
                        }
                        let route = crate::attach::route(&bg_host);
                        if !recorded || latency_moved(last_rtt, rtt) || route != last_route {
                            recorded = true;
                            last_rtt = rtt;
                            last_route = route.clone();
                            if tx.unbounded_send((rtt, route)).is_err() {
                                return;
                            }
                        }
                        timer.timer(PING_EVERY).await;
                    }
                }
            })
            .detach();
        cx.spawn_in(window, async move |this, cx| {
            let mut last_route = None;
            while let Some((rtt, route)) = rx.next().await {
                let keep = this
                    .update_in(cx, |this, window, cx| {
                        let Some(owner) = owner.upgrade() else {
                            return false;
                        };
                        // The blocking probe may have finished after settings retired its route.
                        if !this
                            .machine_of(&host)
                            .is_some_and(|m| Arc::ptr_eq(&m.view, &owner))
                        {
                            return false;
                        }
                        let changed =
                            crate::machines::set_latency(&host, rtt) || route != last_route;
                        last_route = route;
                        if changed && window.is_window_active() {
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    return;
                }
            }
        })
        .detach();
    }

    pub(super) fn open_remote_peek(
        &mut self,
        index: usize,
        card: Card,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(machine) = self.machine_host(index) else {
            return;
        };
        let title = RemoteTitle {
            title: shown_title(&card),
            host: name.to_owned(),
            status: card.status.as_deref().and_then(Status::from_key),
            machine,
            terminal: card.id,
        };
        self.open_remote_terminal(index, title, card.session.unwrap_or_default(), window, cx);
    }

    pub(super) fn open_remote_terminal(
        &mut self,
        index: usize,
        title: RemoteTitle,
        session: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Worked in that machine's own workbench here, as a session of this one is.
        if self.open_on_host(index, title.terminal.clone(), window, cx) {
            return;
        }
        let Some(remote) = self.machines.get(index) else {
            return;
        };
        let host = &title.machine;
        // Its terminal over that machine's own link here, as its workbench reaches it.
        let Some(socket) =
            (self.machine_view_by_host(host)).map(|v| v.read(cx).store.socket().to_owned())
        else {
            self.error = Some(t!("没能打开 {host}：{e}", host, e = t!("那台电脑没连上")));
            cx.notify();
            return;
        };
        let key = remote_key(&crate::sync::lock(&remote.view), &title.terminal);
        if self.peek.as_ref().is_none_or(|p| {
            p.terminal != key
                || p.session != session
                || p.remote.as_ref().is_none_or(|r| &r.machine != host)
        }) {
            let pane = cx.new(|cx| Pane::peek_at(&socket, &title.terminal, cx));
            cx.observe(&pane, |this, _, cx| this.pane_changed(cx))
                .detach();
            // Typing here is typing: it brings a machine put aside back, as it does a space.
            let typed_host = host.clone();
            cx.subscribe(&pane, move |this, _, event, cx| {
                if matches!(event, crate::terminal::pane::PaneEvent::Typed) {
                    this.work_began_on_machine(&typed_host, cx);
                }
            })
            .detach();
            self.peek = Some(Peek {
                terminal: key,
                session,
                pane,
                answering: false,
                note: None,
                confirm_end: false,
                remote: Some(title),
            });
        }
        self.see_remote_peek(cx);
        self.focus_peek(window, cx);
    }
}

impl Workbench {
    /// 「关闭终端」 in a remote peek, once confirmed: ends that terminal there and closes
    /// the peek; a refusal stays in the peek's title bar.
    pub(super) fn end_remote(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.peek.as_ref().and_then(|p| p.remote.as_ref()) else {
            return;
        };
        let terminal = r.terminal.clone();
        let Some(view) = self.machine_view_by_host(&r.machine) else {
            if let Some(p) = &mut self.peek {
                p.confirm_end = false;
                p.note = Some(t!("没关掉：{e}", e = t!("那台电脑没连上")));
            }
            cx.notify();
            return;
        };
        if self.hosts.closing.is_some() {
            return;
        }
        let id = view.update(cx, |w, cx| w.edit_named(Edit::ClosePane { terminal }, cx));
        let peek = self.peek.as_mut().unwrap();
        peek.answering = true;
        self.hosts.closing = Some((id, peek.terminal.clone()));
        cx.notify();
    }
}

/// A peek's key for another machine's terminal: never equal to a terminal of this one.
pub(super) fn remote_key(view: &crate::machines::View, terminal: &str) -> String {
    let machine = view
        .machine
        .as_ref()
        .map_or(view.spec.host.as_str(), |m| m.id.as_str());
    format!("remote:{machine}:{terminal}")
}

/// The final title supplied by the host, also for unbound terminals.
pub(super) fn shown_title(card: &Card) -> String {
    card.title.clone().unwrap_or_else(|| card.id.clone())
}

impl Workbench {
    pub(super) fn with_remote_peek_card<T>(
        &self,
        remote: &RemoteTitle,
        read: impl FnOnce(&Card) -> T,
    ) -> Option<T> {
        let view = crate::sync::lock(&self.machine_of(&remote.machine)?.view);
        view.terminals
            .iter()
            .find(|card| card.id == remote.terminal)
            .map(read)
    }

    /// Answers another machine's approval through its own workbench here.
    pub(super) fn answer_remote(
        &self,
        r: &super::peek::RemoteTitle,
        request: Request,
        cx: &gpui::App,
    ) -> impl std::future::Future<Output = std::io::Result<fibo_core::protocol::Reply>> + use<>
    {
        let sent =
            (self.machine_view_by_host(&r.machine)).map(|view| view.read(cx).store.send(request));
        async move {
            match sent {
                Some(sent) => sent.await,
                None => Err(std::io::Error::other(t!("那台电脑没连上#workbench"))),
            }
        }
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    /// Opens machine `index`'s terminal `id` the way a click on its sidebar row does,
    /// once that machine lists it; false until then.
    pub fn visual_peek_remote(
        &mut self,
        index: usize,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(remote) = self.machines.get(index) else {
            return false;
        };
        let (card, name) = {
            let view = crate::sync::lock(&remote.view);
            let Some(card) = view.terminals.iter().find(|c| c.id == id).cloned() else {
                return false;
            };
            let name = view
                .machine
                .as_ref()
                .map_or(view.spec.host.clone(), |m| m.name.clone());
            (card, name)
        };
        self.open_remote_peek(index, card, &name, window, cx);
        true
    }
    /// Other machines' cards on the board now: terminal or session id and column.
    pub fn visual_remote_columns(&self, cx: &gpui::App) -> Vec<(String, &'static str)> {
        (self.remote_cards(cx, |_| {}).into_iter())
            .map(|r| (r.target_id().to_owned(), r.column.key()))
            .collect()
    }
    /// Opens the board, as 鸟瞰 does.
    pub fn visual_show_board(&mut self, cx: &mut Context<Self>) {
        self.show_overview(cx);
    }
    /// Drops machine `index`'s card for `terminal` on 做完了 (or back on 要你处理), as a
    /// drag does once the board accepted it.
    pub fn visual_settle_remote(
        &mut self,
        index: usize,
        terminal: &str,
        done: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = self
            .remote_cards(cx, |_| {})
            .into_iter()
            .find(|r| r.index == index && r.target_id() == terminal)
        else {
            return;
        };
        let Some(card) = self.drag_remote_card(&r, r.title(), cx) else {
            return;
        };
        let to = if done {
            super::board::Column::Done
        } else {
            super::board::Column::Needs
        };
        self.drop_card(&card, to, cx);
    }
    /// The sidebar's 「＋」 on machine `index`'s heading.
    pub fn visual_open_remote_shell(
        &mut self,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host = self.machine_host(index).unwrap();
        self.open_heading_shell(Some(&host), cx);
    }
    /// Into the open peek: keys as you type them, or a mouse report.
    pub fn visual_in_peek(&mut self, text: &str, mouse: bool, cx: &mut Context<Self>) {
        let pane = self.peek.as_ref().expect("a peek is open").pane.clone();
        pane.update(cx, |p, cx| {
            if mouse {
                p.visual_pointer(text, cx);
            } else {
                p.visual_type(text, cx);
            }
        });
    }
    /// The open peek's terminal key, `remote:<machine>:<terminal>` for another machine's.
    pub fn visual_peek_key(&self) -> Option<String> {
        self.peek.as_ref().map(|p| p.terminal.clone())
    }
    /// 「关闭终端」 then 「关闭」 in a remote peek.
    pub fn visual_end_remote(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.peek {
            p.confirm_end = true;
        }
        self.end_remote(cx);
    }
    /// The open peek's pane, and whether its title bar says 只读.
    pub fn visual_peek_pane(&self) -> Option<(Entity<Pane>, bool)> {
        let peek = self.peek.as_ref()?;
        let read_only =
            (peek.remote.as_ref()).is_some_and(|r| self.machine_view_by_host(&r.machine).is_none());
        Some((peek.pane.clone(), read_only))
    }
}

/// Looks up a configured remote machine by its stable `Spec::host` key rather than a
/// position in `Workbench::machines`, so reloads and reorders never redirect lookups.
pub(super) fn find_machine_by_host<'a>(machines: &'a [Remote], host: &str) -> Option<&'a Remote> {
    machines
        .iter()
        .find(|m| crate::sync::lock(&m.view).spec.host == host)
}

/// Decides whether removing or re-routing `removed_host` during `reload_machines` should
/// close an open remote peek or dismiss an open remote context menu. Local peeks and
/// untouched sibling machines are preserved across list reloads and reorders.
pub(super) fn retire_remote_targets(
    peek_machine: Option<&str>,
    menu_host: Option<&str>,
    removed_host: &str,
) -> (bool, bool) {
    (
        peek_machine == Some(removed_host),
        menu_host == Some(removed_host),
    )
}

/// Unbound agents have a row of their own, even if the shell is still their process.
pub(super) fn plain_shells(terminals: &[Card]) -> usize {
    terminals
        .iter()
        .filter(|c| c.phase == Phase::Shell && c.note.is_none())
        .count()
}

#[cfg(test)]
mod below_tests {
    use super::*;

    fn card(id: &str, phase: &str, outcome: Option<&str>, note: Option<&str>) -> Card {
        serde_json::from_value(serde_json::json!({
            "id": id, "space": "s", "tab": "t", "cwd": "/", "phase": phase,
            "agent": null, "session": null, "title": null, "approval": null,
            "waiting": null, "outcome": outcome, "note": note,
        }))
        .unwrap()
    }

    #[test]
    fn remote_peek_uses_the_current_card_and_keeps_the_opening_snapshot_when_absent() {
        let peek = RemoteTitle {
            title: "Before".into(),
            host: "Lab host".into(),
            status: Some(Status::Running),
            machine: "lab".into(),
            terminal: "pane".into(),
        };
        let mut live = card("pane", "idle", None, None);
        live.status = Some(Status::Review.key().into());
        live.title = Some("After".into());
        assert_eq!(
            peek.presentation(Some(&live)),
            (Some(Status::Review), "After".into(), None)
        );
        live.title = None;
        live.status = None;
        assert_eq!(peek.presentation(Some(&live)), (None, "pane".into(), None));
        assert_eq!(
            peek.presentation(None),
            (Some(Status::Running), "Before".into(), None)
        );
    }

    /// An abandoned conversation is not listed under its machine, nor counted in its
    /// 「N 个会话」, as in every other layout; it is not a plain terminal either.
    #[test]
    fn below_lists_what_the_other_layouts_list() {
        let cards = [
            card("open", "idle", None, None),
            card("given-up", "idle", Some("abandoned"), None),
            card("shell", "shell", None, None),
            card("unbound", "shell", None, Some("claude")),
        ];
        let rows = cards
            .iter()
            .filter(|c| super::super::sidebar_machines::listed_card(c));
        let shells = plain_shells(&cards);
        let ids: Vec<&str> = rows.map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["open", "unbound"]);
        assert_eq!(shells, 1);
    }

    #[test]
    fn machine_identity_survives_reorders_and_only_retires_removed_host() {
        let spec = |host: &str| crate::machines::Spec {
            host: host.into(),
            path: None,
            auto: false,
            via: crate::machines::Via::Ssh,
            quiet: false,
        };
        let mut machines = vec![Remote::new(spec("alpha")), Remote::new(spec("beta"))];
        assert_eq!(
            find_machine_by_host(&machines, "beta")
                .unwrap()
                .view
                .lock()
                .unwrap()
                .spec
                .host,
            "beta"
        );
        // Prepend a new machine and reorder existing entries: stable host lookup still resolves.
        machines.reverse();
        machines.insert(0, Remote::new(spec("gamma")));
        assert_eq!(
            find_machine_by_host(&machines, "beta")
                .unwrap()
                .view
                .lock()
                .unwrap()
                .spec
                .host,
            "beta"
        );
        assert!(find_machine_by_host(&machines, "gone").is_none());

        // Reloading/removing a sibling leaves local peeks and other machines' peek/menu intact.
        assert_eq!(
            retire_remote_targets(None, Some("beta"), "alpha"),
            (false, false)
        );
        assert_eq!(
            retire_remote_targets(Some("beta"), Some("beta"), "alpha"),
            (false, false)
        );
        // Removing the targeted host retires only its matching peek/menu.
        assert_eq!(
            retire_remote_targets(Some("beta"), Some("alpha"), "beta"),
            (true, false)
        );
        assert_eq!(
            retire_remote_targets(Some("beta"), Some("beta"), "beta"),
            (true, true)
        );
    }

    #[test]
    fn below_layout_highlights_by_in_front_key_and_route() {
        let key = "remote:m1:pty-1";
        assert!(machine_row_shown(Some(0), Some(key), 0, key));
        assert!(!machine_row_shown(Some(1), Some(key), 0, key));
        assert!(!machine_row_shown(None, Some(key), 0, key));
        assert!(!machine_row_shown(Some(0), Some("remote:m1:pty-2"), 0, key));
        assert!(!machine_row_shown(Some(0), None, 0, key));
    }
}
