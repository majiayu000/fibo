//! Other machines in the sidebar (docs/multi-machine/spec.md, step 1: look only). Each
//! machine is a heading with how it is connected, then its Agent sessions as that
//! machine's host worked them out: state, word and title come from its cards, never
//! decided again here. A row opens the terminal's screen in the peek overlay, read only.
use super::peek::{Peek, RemoteTitle};
use super::*;
use crate::machines::{Link, Remote};
use crate::terminal::pane::Pane;
use crate::ui::widgets::{dot, label};
use fibo_core::status::Status;
use fibo_remote::protocol::{Card, Phase, Space};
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
fn below_row_shown(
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
                eprintln!("读取其他电脑配置失败：{e}");
                Vec::new()
            }
        }
    }

    /// machines.json and the relay pairings kept while the window is open: `fibo remote
    /// join` in a terminal adds a machine or a way to one, and the window takes it without
    /// a restart. A file that does not read (half edited by hand) leaves the machines as
    /// they are.
    pub(super) fn follow_machines_file(&mut self, cx: &mut Context<Self>) {
        if self.host.attached() {
            return;
        }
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
            while rx.next().await.is_some() {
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

    pub(super) fn machine_rows(&self, recent: bool, cx: &Context<Self>) -> Vec<gpui::AnyElement> {
        let mut out = Vec::new();
        // Before any machine lock: `in_front` reads the hosted machine's focus under its lock.
        let here = self.in_front(cx);
        let front_route = self.front_remote_route();
        for (index, remote) in self.machines.iter().enumerate() {
            let (name, link, sessions, shells) = {
                let view = remote.view.lock().unwrap();
                if view.spec.quiet {
                    continue;
                }
                let name = view
                    .machine
                    .as_ref()
                    .map_or_else(|| view.spec.host.clone(), |m| m.name.clone());
                let (rows, shells) = below_rows(&view.terminals);
                let sessions: Vec<(String, Card)> = rows
                    .into_iter()
                    .map(|card| (remote_key(&view, &card.id), card.clone()))
                    .collect();
                (name, view.link.clone(), sessions, shells)
            };
            let (note, bad) = match &link {
                Link::Online => (t!("{len} 个会话", len = sessions.len()), false),
                Link::Connecting => (t!("连接中…").to_owned(), false),
                Link::Offline(why) => (t!("没连上：{detail}", detail = why), true),
            };
            let heading = self.machine_menu_on(
                div()
                    .id(gpui::SharedString::from(format!("machine-{index}")))
                    .when(recent, |d| d.mx(px(T::S8)))
                    .mt(px(T::S12))
                    .px(px(T::S8))
                    .flex()
                    .items_center()
                    .gap(px(T::S8))
                    .child(
                        label(name.clone())
                            .flex_shrink_0()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(px(T::META)),
                    )
                    .child(
                        label(note)
                            .min_w_0()
                            .truncate()
                            .text_size(px(T::CHIP_SIZE))
                            .text_color(if bad {
                                Tone::Danger.ink()
                            } else {
                                T::color(T::muted())
                            }),
                    )
                    .child(div().flex_1())
                    .when(link == Link::Online && self.machine_manages(index), |d| {
                        d.child(
                            button(
                                gpui::SharedString::from(format!("machine-open-{index}")),
                                t!("＋"),
                            )
                            .aria_label(t!("在 {name} 上开一个新终端", name = &name))
                            .h(px(T::SEGMENT_HEIGHT))
                            .px(px(T::S6))
                            .text_color(T::color(T::secondary()))
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    let space = this.machine_space_of(index);
                                    this.open_remote_shell(index, space, window, cx)
                                },
                            )),
                        )
                    }),
                index,
                cx,
            );
            out.push(heading.into_any_element());
            if link != Link::Online {
                continue;
            }
            for (key, card) in sessions {
                let status = card.status.as_deref().and_then(Status::from_key);
                let title = shown_title(&card);
                let word = card.status_label.clone();
                let shown = below_row_shown(front_route, here.as_deref(), index, &key);
                let bucket = status.map_or(
                    fibo_core::sidebar::Bucket::Stale,
                    super::sidebar_list::bucket,
                );
                let open = (index, card.clone(), name.clone());
                out.push(
                    div()
                        .id(gpui::SharedString::from(format!(
                            "machine-{index}-{}",
                            card.id
                        )))
                        .relative()
                        .when(recent, |d| d.mx(px(T::S8)))
                        .h(px(T::ROW))
                        .px(px(T::S8))
                        .flex()
                        .items_center()
                        .gap(px(T::S8))
                        .rounded(px(T::CONTROL_RADIUS))
                        .cursor_pointer()
                        .when(shown, |d| d.bg(T::color(T::raised())))
                        .hover(|s| s.bg(T::color(T::raised())))
                        .child(status.map_or_else(
                            || {
                                crate::ui::widgets::unknown_mark(
                                    T::DOT,
                                    T::CHIP_SIZE,
                                    T::color(T::muted()),
                                )
                            },
                            dot,
                        ))
                        .child(div().flex_1().min_w_0().truncate().child(title))
                        .when_some(word, |d, w| {
                            d.child(
                                label(w)
                                    .flex_shrink_0()
                                    .text_size(px(T::CHIP_SIZE))
                                    .text_color(
                                        status.map_or(T::color(T::muted()), |g| g.colors().1),
                                    ),
                            )
                        })
                        .child(self.note_remote_row(key, bucket))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let (index, card, name) = open.clone();
                            this.open_remote_peek(index, card, &name, window, cx);
                        }))
                        .into_any_element(),
                );
            }
            if shells > 0 {
                out.push(
                    label(t!("另有 {shells} 个普通终端", shells))
                        .when(recent, |d| d.mx(px(T::S8)))
                        .px(px(T::S8))
                        .text_size(px(T::CHIP_SIZE))
                        .text_color(T::color(T::muted()))
                        .into_any_element(),
                );
            }
        }
        out
    }

    pub(super) fn open_remote_peek(
        &mut self,
        index: usize,
        card: Card,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Worked in that machine's own workbench here, as a session of this one is.
        if self.open_on_host(
            index,
            super::hosts::Go::Terminal(card.id.clone()),
            window,
            cx,
        ) {
            return;
        }
        let Some(remote) = self.machines.get(index) else {
            return;
        };
        let host = remote.view.lock().unwrap().spec.host.clone();
        // Its terminal over that machine's own link here, as its workbench reaches it.
        let Some(socket) =
            (self.machine_view_by_host(&host)).map(|v| v.read(cx).store.socket().to_owned())
        else {
            self.error = Some(t!(
                "没能打开 {host}：{e}",
                host = &host,
                e = t!("那台电脑没连上")
            ));
            cx.notify();
            return;
        };
        let key = remote_key(&remote.view.lock().unwrap(), &card.id);
        if self.peek.as_ref().is_none_or(|p| {
            p.terminal != key || p.remote.as_ref().is_none_or(|r| r.machine != host)
        }) {
            let id = card.id.clone();
            let pane = cx.new(|cx| Pane::peek_at(&socket, &id, cx));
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
            let title = shown_title(&card);
            self.peek = Some(Peek {
                terminal: key,
                session: String::new(),
                pane,
                answering: false,
                note: None,
                confirm_end: false,
                remote: Some(RemoteTitle {
                    title,
                    host: name.to_owned(),
                    status: card.status.as_deref().and_then(Status::from_key),
                    machine: host,
                    terminal: card.id.clone(),
                }),
            });
        }
        self.see_remote_peek(cx);
        if let Some(peek) = &self.peek {
            window.focus(&peek.pane.focus_handle(cx), cx);
        }
        cx.notify();
    }
}

impl Workbench {
    /// 「＋」 on a machine's heading: a shell in a new tab there, in `space` (else in the
    /// space it shows), in that machine's own workbench here, which is then drawn.
    pub(super) fn open_remote_shell(
        &mut self,
        index: usize,
        space: Option<Space>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(view), Some(host)) = (self.machine_view(index), self.machine_host(index)) else {
            return;
        };
        view.update(cx, |w, cx| {
            if let Some(space) = &space {
                w.pick_space(&space.id, cx);
            }
            w.launch(false, None, cx);
        });
        self.show_host(host, None, window, cx);
    }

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
        let view = self.machine_of(&remote.machine)?.view.lock().unwrap();
        view.terminals
            .iter()
            .find(|card| card.id == remote.terminal)
            .map(read)
    }

    /// The approval another machine's terminal asks now, as that machine's list says.
    pub(super) fn remote_approval(&self, r: &RemoteTitle) -> Option<String> {
        self.with_remote_peek_card(r, |card| card.approval.clone())
            .flatten()
            .filter(|approval| !approval.is_empty())
    }
}

impl Workbench {
    /// Answers another machine's approval through its own workbench here.
    pub(super) fn answer_remote(
        &self,
        r: &super::peek::RemoteTitle,
        question: String,
        allow: bool,
        cx: &gpui::App,
    ) -> impl std::future::Future<Output = std::io::Result<fibo_core::protocol::Reply>> + use<>
    {
        let sent = (self.machine_view_by_host(&r.machine)).map(|view| {
            view.read(cx).store.send(Request::AnswerApproval {
                id: r.terminal.clone(),
                question,
                allow,
            })
        });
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
            let view = remote.view.lock().unwrap();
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let space = self.machine_space_of(index);
        self.open_remote_shell(index, space, window, cx);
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
        .find(|m| m.view.lock().unwrap().spec.host == host)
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

/// A machine's rows in the Below layout and its plain terminals: the same rows the other
/// layouts list (no abandoned conversations), and only true shells counted as terminals.
fn below_rows(terminals: &[Card]) -> (Vec<&Card>, usize) {
    let sessions = terminals
        .iter()
        .filter(|c| super::sidebar_machines::listed_card(c))
        .collect();
    let shells = terminals
        .iter()
        .filter(|c| c.phase == Phase::Shell && c.note.is_none())
        .count();
    (sessions, shells)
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
        let (rows, shells) = below_rows(&cards);
        let ids: Vec<&str> = rows.iter().map(|c| c.id.as_str()).collect();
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
        assert!(below_row_shown(Some(0), Some(key), 0, key));
        assert!(!below_row_shown(Some(1), Some(key), 0, key));
        assert!(!below_row_shown(None, Some(key), 0, key));
        assert!(!below_row_shown(Some(0), Some("remote:m1:pty-2"), 0, key));
        assert!(!below_row_shown(Some(0), None, 0, key));
    }
}
