//! Other machines' sessions on the board, mixed into the same columns as this machine's
//! (docs/multi-machine/spec.md, step 4; direction A, chosen 11-04): a card names its
//! machine, opens that terminal in the peek, and is dragged to 做完了 and back like a
//! card of this machine, the outcome going to that machine's host. Which column, what
//! state and which words all come from that host's card, never decided again here; a
//! machine that dropped off keeps its last cards, faded, and they cannot be moved.
use super::super::board_drawer::{DraggedCard, RemoteOwner, SessionTarget, lift_card};
use super::super::machines::shown_title;
use super::*;
use crate::machines::{BoardSession, Link};
use fibo_remote::protocol::Card;
use gpui::App;
use rustc_hash::FxHashSet;

mod actions;

const PREFIX: &str = "remote:";
const HISTORY_PREFIX: &str = "remote-session:";

/// One card of another machine as the board places it.
#[derive(Clone)]
pub(in crate::workbench) struct RemoteCard {
    /// Which of `Workbench::machines`.
    pub(in crate::workbench) index: usize,
    pub(in crate::workbench) machine: String,
    pub(in crate::workbench) online: bool,
    target: Target,
    pub(in crate::workbench) column: Column,
}

#[derive(Clone)]
enum Target {
    Terminal(Box<Card>),
    Session(BoardSession),
}

impl RemoteCard {
    pub(in crate::workbench) fn session(&self) -> Option<&str> {
        match &self.target {
            Target::Terminal(card) => card.session.as_deref(),
            Target::Session(s) => Some(&s.id),
        }
    }

    /// Session ID for the owner's host, folder only for its own cache.
    fn session_source(&self, snapshot: Option<&str>, owner: Option<&str>) -> Option<(&str, &str)> {
        if !self.online || snapshot? != owner? {
            return None;
        }
        Some(match &self.target {
            Target::Terminal(card) => (card.session.as_deref()?, card.cwd.as_str()),
            Target::Session(s) => (s.id.as_str(), s.cwd.as_str()),
        })
    }

    #[cfg(feature = "visual-test")]
    pub(in crate::workbench) fn target_id(&self) -> &str {
        match &self.target {
            Target::Terminal(card) => &card.id,
            Target::Session(session) => &session.id,
        }
    }

    pub(in crate::workbench) fn title(&self) -> String {
        match &self.target {
            Target::Terminal(card) => shown_title(card),
            Target::Session(s) => s.title.clone(),
        }
    }

    fn board_id(&self) -> String {
        match &self.target {
            Target::Terminal(card) => remote_id(self.index, &card.id),
            Target::Session(session) => remote_session_id(self.index, &session.id),
        }
    }

    fn agent(&self, owner: Option<&Workbench>) -> Option<Agent> {
        match &self.target {
            Target::Terminal(card) => {
                let key = card.agent.as_deref()?;
                // The wire key is lowercased. Keep the exact identity of a remote
                // adapter even if this Mac has no declaration for it.
                if let Some(s) = owner.and_then(|w| w.current_agent(&card.id))
                    && card.session.as_deref() == Some(s.id.as_str())
                    && s.runtime.key().eq_ignore_ascii_case(key)
                {
                    return Some(s.runtime);
                }
                Some(
                    owner
                        .and_then(|w| {
                            w.host
                                .agents()
                                .into_iter()
                                .find(|a| a.key().eq_ignore_ascii_case(key))
                        })
                        .unwrap_or_else(|| Agent::from_key(key)),
                )
            }
            Target::Session(session) => Some(session.agent),
        }
    }
}

/// A disconnected machine's last status is stale; a settled card shows Done even
/// when the host still reports a live status. Use the same words on the card and
/// in its accessibility node.
fn remote_badge(
    online: bool,
    column: Column,
    status: Option<Status>,
    host_word: Option<&str>,
) -> Option<(&str, gpui::AnyElement)> {
    let (word, badge) = match (online, column, status) {
        (false, _, _) => {
            let word = t!("断开");
            (
                word,
                div()
                    .text_size(px(T::META))
                    .text_color(T::color(T::muted()))
                    .child(word),
            )
        }
        (_, Column::Done, _) => {
            let word = Status::Closed.label();
            (
                word,
                div()
                    .text_size(px(T::META))
                    .text_color(Status::Closed.colors().1)
                    .child(format!("✓ {word}")),
            )
        }
        (_, _, Some(g)) => {
            let (dot, ink, _) = g.colors();
            let word = host_word
                .filter(|w| !w.trim().is_empty())
                .unwrap_or_else(|| g.label());
            (
                word,
                pill(word.to_owned(), dot.opacity(0.42), Some(dot), ink),
            )
        }
        _ => return None,
    };
    Some((word, badge.into_any_element()))
}

fn remote_frame(
    id: gpui::SharedString,
    machine: &str,
    title: &str,
    word: Option<&str>,
) -> gpui::Stateful<gpui::Div> {
    let mut label = t!("{machine} 上的会话：{title}", machine, title);
    if let Some(word) = word {
        label.push_str(" · ");
        label.push_str(word);
    }
    card_frame(id).aria_label(label)
}

/// A board id for machine `index`'s terminal: never equal to a session id of this one.
pub(in crate::workbench) fn remote_id(index: usize, terminal: &str) -> String {
    format!("{PREFIX}{index}:{terminal}")
}
pub(in crate::workbench) fn remote_session_id(index: usize, session: &str) -> String {
    format!("{HISTORY_PREFIX}{index}:{session}")
}
fn parse(id: &str) -> Option<(usize, &str, bool)> {
    let rest = id.strip_prefix(PREFIX);
    let (index, target) = rest
        .or_else(|| id.strip_prefix(HISTORY_PREFIX))?
        .split_once(':')?;
    Some((index.parse().ok()?, target, rest.is_none()))
}
pub(in crate::workbench) fn is_remote(id: &str) -> bool {
    id.starts_with(PREFIX) || id.starts_with(HISTORY_PREFIX)
}

/// The board and the phone use the same running terminals. Only the desktop board
/// supplements them with conversations from the remote host's full workspace. Its
/// cleanup queue remains local, so old remote conversations stay on their own board.
pub(in crate::workbench) fn board_history(
    w: &Workspace,
    terminals: &[Card],
    now: u64,
) -> Vec<BoardSession> {
    let live: FxHashSet<&str> = terminals
        .iter()
        .filter_map(|c| c.session.as_deref())
        .collect();
    w.agent_sessions
        .iter()
        .filter(|s| !live.contains(s.id.as_str()))
        .filter_map(|s| {
            let column = column_of(w, s, now).filter(|c| *c != Column::Stale)?;
            Some(BoardSession {
                id: s.id.clone(),
                space: w.session_space(s).map(str::to_owned),
                cwd: s.cwd.clone(),
                title: w.session_title(s),
                agent: s.runtime,
                status: fibo_core::status::of(w, s, now),
                column,
                at: board_time(w, s, column),
                needs_you: w.needs_you(s, now),
                seen: w.seen_session(s),
                version: w.session_outcome_version(&s.id),
            })
        })
        .collect()
}

/// The column another machine's card goes in: the one its host computed
/// (`status_group::column`, as this machine's are placed). A terminal with no
/// conversation, or a host too old to say, stays off the board.
pub(in crate::workbench) fn remote_column(card: &Card) -> Option<Column> {
    Column::from_key(card.column.as_deref()?)
}

impl Workbench {
    /// The board's header, then a line for each machine it leaves out (先不管这台).
    pub(in crate::workbench) fn board_top(
        &self,
        open: super::heading::Unfinished,
        stale: usize,
        empty: bool,
        agents: Vec<(Agent, usize)>,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let mut out = vec![
            self.board_header(open, stale, empty, agents, cx)
                .into_any_element(),
        ];
        out.extend(self.quiet_board_lines(cx));
        out.extend(self.quiet_space_board_lines(cx));
        out
    }
    /// Space and change filters use each owner's data and the window's cutoff.
    pub(in crate::workbench) fn remote_cards(
        &self,
        cx: &App,
        mut count: impl FnMut(Agent),
    ) -> Vec<RemoteCard> {
        let o = &self.overview;
        if o.closed_only {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (index, space) in self.board_machines() {
            let view = self.machine_view(index);
            let owner = view.as_ref().map(|v| v.read(cx));
            let changed = o.changed_only.then(|| {
                let mut ids = FxHashSet::default();
                if let Some(owner) = owner {
                    let w = &owner.workspace;
                    for s in &w.agent_sessions {
                        if changed_since(w, s, o.since) {
                            ids.insert(s.id.as_str());
                        }
                    }
                }
                ids
            });
            for r in self.machine_cards(index, space) {
                if changed
                    .as_ref()
                    .is_some_and(|ids| r.session().is_none_or(|id| !ids.contains(id)))
                {
                    continue;
                }
                let agent = r.agent(owner);
                if r.online
                    && r.column.unfinished()
                    && let Some(a) = agent
                {
                    count(a);
                }
                if o.agent.is_none_or(|a| Some(a) == agent) {
                    out.push(r);
                }
            }
        }
        out
    }
    fn machine_cards(&self, index: usize, space: Option<&str>) -> Vec<RemoteCard> {
        let view = crate::sync::lock(&self.machines[index].view);
        let machine =
            (view.machine.as_ref()).map_or_else(|| view.spec.host.clone(), |m| m.name.clone());
        let online = view.link == Link::Online;
        view.terminals
            .iter()
            .filter(|card| space.is_none_or(|id| card.space == id))
            .filter_map(|card| {
                Some((
                    Target::Terminal(Box::new(card.clone())),
                    remote_column(card)?,
                ))
            })
            .chain(
                view.board_history
                    .iter()
                    .filter(|s| space.is_none_or(|id| s.space.as_deref() == Some(id)))
                    .map(|s| (Target::Session(s.clone()), s.column)),
            )
            .map(|(target, column)| RemoteCard {
                index,
                machine: machine.clone(),
                online,
                target,
                column,
            })
            .collect()
    }
    fn remote_card_at(&self, id: &str) -> Option<RemoteCard> {
        let (index, target, ended) = parse(id)?;
        let view = crate::sync::lock(&self.machines.get(index)?.view);
        let machine =
            (view.machine.as_ref()).map_or_else(|| view.spec.host.clone(), |m| m.name.clone());
        let (target, column) = if ended {
            let s = view.board_history.iter().find(|s| s.id == target)?;
            (Target::Session(s.clone()), s.column)
        } else {
            let card = view.terminals.iter().find(|c| c.id == target)?;
            (
                Target::Terminal(Box::new(card.clone())),
                remote_column(card)?,
            )
        };
        Some(RemoteCard {
            index,
            machine,
            online: view.link == Link::Online,
            target,
            column,
        })
    }
    /// One column's ids and workspace index hints, sorting local sessions and remote cards
    /// together once (avoiding sorting local sessions twice and skipping the state for
    /// columns whose order does not depend on it).
    pub(in crate::workbench) fn mixed_ids_indexed(
        &self,
        column: Column,
        local: &[(usize, &AgentSession)],
        remote: &[RemoteCard],
    ) -> (Vec<String>, Vec<Option<usize>>, usize) {
        let mut active = local.len();
        let needs_col = column == Column::Needs;
        let mut keyed = Vec::with_capacity(local.len());
        for &(ws_idx, s) in local {
            let tier = if needs_col {
                needs_order(self.jump_status(s))
            } else {
                0
            };
            keyed.push((
                tier,
                board_time(&self.workspace, s, column),
                s.id.as_str(),
                (s.id.clone(), Some(ws_idx)),
            ));
        }
        for r in remote.iter().filter(|r| r.column == column) {
            active += usize::from(r.online);
            let (tier, at, session) = match &r.target {
                Target::Terminal(card) => order::terminal_order(card, column),
                Target::Session(s) => (needs_order(s.status), s.at, s.id.as_str()),
            };
            keyed.push((tier, at, session, (r.board_id(), None)));
        }
        order_indexed(column, &mut keyed);
        let mut ids = Vec::with_capacity(keyed.len());
        let mut indices = Vec::with_capacity(keyed.len());
        for (_, _, _, (id, idx)) in keyed {
            ids.push(id);
            indices.push(idx);
        }
        (ids, indices, active)
    }

    /// The board's card for `id`, or nothing once that machine stopped listing it.
    pub(in crate::workbench) fn remote_board_card(
        &self,
        id: &str,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        Some(self.remote_card_view(self.remote_card_at(id)?, cx))
    }
    /// Its pull request's pill, and 让它修 when checks failed and it can be told.
    fn remote_pr_labels(
        &self,
        card: &RemoteCard,
        instance: Option<&str>,
        cx: &Context<Self>,
    ) -> Option<(gpui::Stateful<gpui::Div>, Option<gpui::AnyElement>)> {
        if !crate::ui::pr_checks::enabled(cx) {
            return None;
        }
        let (owner, session, cwd) = self.card_owner(card, instance, cx)?;
        if !owner.host.attached() {
            return None;
        }
        let pr = owner.pr_for_card(session, cwd, cx)?;
        Some((
            super::card::RepoLabel::PullRequest(&pr).render(&card.board_id()),
            self.ci_fix_chip(owner, session, &pr, &card.machine, cx),
        ))
    }

    fn remote_card_view(&self, r: RemoteCard, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        let title = r.title();
        let (status, word, quote, when) = match &r.target {
            Target::Terminal(card) => (
                card.status.as_deref().and_then(Status::from_key),
                card.status_label.clone(),
                card.approval.clone().or_else(|| card.waiting.clone()),
                self.card_time(card, r.online, cx),
            ),
            Target::Session(s) => (
                Some(s.status),
                None,
                None,
                if r.column == Column::Running {
                    (s.at != 0).then(|| super::layout::turn_clock(now().saturating_sub(s.at)))
                } else {
                    Some(crate::model::time::short_ago(s.at, now()))
                },
            ),
        };
        let id = r.board_id();
        let owner = self.machine_view(r.index);
        let view = owner.as_ref().map(|v| v.read(cx));
        let host = view.map(|v| &v.host);
        let agent = r.agent(view);
        let index = r.index;
        let open = r.target.clone();
        let route = std::sync::Arc::downgrade(&self.machines[index].view);
        let name = r.machine.clone();
        let instance = crate::sync::lock(&self.machines[index].view)
            .snapshot
            .as_ref()
            .map(|(id, _)| id.clone());
        let quote = if r.online && r.column == Column::Running {
            let view = self.machine_view(index);
            let content = view.as_ref().and_then(|v| {
                let owner = v.read(cx);
                let (session, _) =
                    r.session_source(instance.as_deref(), owner.store.workspace_instance())?;
                owner.workspace.content.get(session).map(|c| c.as_ref())
            });
            Some(super::card::running_quote(content, &title))
        } else {
            quote.filter(|q| {
                r.column == Column::Needs && !q.trim().is_empty() && q.trim() != title.trim()
            })
        };
        let (pr, fix) = self.remote_pr_labels(&r, instance.as_deref(), cx).unzip();
        let limit = self.remote_limit_rows(&r, instance.as_deref(), cx);
        let link = T::color(T::link());
        let (word, state) = remote_badge(r.online, r.column, status, word.as_deref()).unzip();
        let frame = remote_frame(format!("card-{id}").into(), &r.machine, &title, word);
        let mut frame = frame
            .tab_stop(false)
            .focus_visible(super::super::render::session_keys::focus_ring)
            .when(self.overview.keyboard_card.as_ref() == Some(&id), |d| {
                d.track_focus(&self.overview.card_focus)
            })
            .when(!r.online, |d| d.opacity(T::BOARD_REFUSED_OPACITY))
            .on_click(cx.listener(move |this, _, window, cx| {
                let Some(route) = route.upgrade() else { return };
                let Some(index) = this
                    .machines
                    .iter()
                    .position(|m| std::sync::Arc::ptr_eq(&m.view, &route))
                else {
                    return;
                };
                {
                    let view = crate::sync::lock(&route);
                    if view.link != Link::Online
                        || view.spec.quiet
                        || matches!(open, Target::Session(_)) && instance.is_none()
                        || view.snapshot.as_ref().map(|(id, _)| id) != instance.as_ref()
                    {
                        return;
                    }
                }
                this.overview.card_menu = None;
                match &open {
                    Target::Terminal(card) => {
                        this.open_remote_peek(index, *card.clone(), &name, window, cx)
                    }
                    Target::Session(s) => {
                        this.open_remote_board_session(index, &s.id, window, cx);
                    }
                }
            }));
        let (mut more, mut menu) = (None, None);
        if let Some(dragged) = self.drag_remote_card(&r, title.clone(), cx) {
            if let Some(target) = dragged.session_target()
                && target.menu_owner(self, cx).is_some()
            {
                let group = gpui::SharedString::from(format!("board-card-{id}"));
                frame = frame.group(group.clone());
                more = Some(self.board_more(&id, group, Some((target, r.column)), cx));
                menu = self.board_menu(&id, Some(target), cx);
            }
            frame = frame.on_drag(dragged, lift_card(cx.entity().downgrade()));
        }
        frame
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S6))
                    .text_size(px(T::META))
                    .text_color(T::color(T::muted()))
                    .when_some(agent, |d, a| {
                        let name = host.map_or_else(|| a.key().to_owned(), |h| h.agent_name(a));
                        d.child(named_mark(a, &name, T::color(T::muted())))
                    })
                    .child(name_pill(r.machine.clone(), link.opacity(0.4), None, link))
                    .when_some(when, |d, when| {
                        d.child(
                            svg()
                                .path("icons/clock.svg")
                                .size(px(T::BOARD_CLOCK))
                                .text_color(T::color(T::muted())),
                        )
                        .child(when)
                    })
                    .when_some(more, |d, more| d.child(div().flex_1()).child(more)),
            )
            .child(super::card::title_with_pr(title, pr))
            .when_some(quote, |d, q| d.child(session_quote(r.column, q)))
            .children(limit)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S6))
                    .children(state)
                    .children(fix.flatten()),
            )
            .children(menu)
    }

    /// Capture the remote card the user sees. The board's numerical slot may be
    /// reused while this is being dragged, so it never identifies a write.
    pub(in crate::workbench) fn drag_remote_card(
        &self,
        r: &RemoteCard,
        title: String,
        cx: &App,
    ) -> Option<DraggedCard> {
        if !r.online {
            return None;
        }
        let owner = self.machine_view(r.index)?;
        let (id, seen, version, terminal) = match &r.target {
            Target::Terminal(card) => (
                card.session.clone()?,
                SeenSession {
                    outcome: serde_json::from_value(card.outcome_seen.clone()?).ok()?,
                    turn: card.turn.clone().unwrap_or_default(),
                },
                card.outcome_version.clone(),
                Some(card.id.clone()),
            ),
            Target::Session(s) => {
                owner.read(cx).store.workspace_instance()?;
                (s.id.clone(), s.seen.clone(), s.version.clone(), None)
            }
        };
        let session = SessionTarget {
            remote: Some(RemoteOwner::capture(
                self.machines.get(r.index)?,
                r.machine.clone(),
            )),
            id,
            seen,
            version,
            terminal,
            instance: owner.read(cx).store.instance().map(str::to_owned),
        };
        Some(DraggedCard::session(r.board_id(), title, r.column, session))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_card_accessibility_announces_the_visible_status() {
        use gpui::{
            Element,
            accesskit::{Node, Role},
        };

        let machine = "Build Mac";
        let title = "Review the change";
        let prefix = t!("{machine} 上的会话：{title}", machine, title);
        let check = |online, column, status, word, expected: Option<&str>| {
            let (word, _) = remote_badge(online, column, status, word).unzip();
            let frame = remote_frame("card".into(), machine, title, word);
            assert_eq!(frame.a11y_role(), Some(Role::Button));
            let mut node = Node::new(Role::Button);
            frame.write_a11y_info(&mut node);
            let expected =
                expected.map_or_else(|| prefix.clone(), |word| format!("{prefix} · {word}"));
            assert_eq!(node.label(), Some(expected.as_str()));
        };
        let waiting = Some(Status::Waiting);
        check(
            false,
            Column::Done,
            waiting,
            Some("stale"),
            Some(t!("断开")),
        );
        check(
            true,
            Column::Done,
            waiting,
            Some("stale"),
            Some(Status::Closed.label()),
        );
        check(
            true,
            Column::Needs,
            waiting,
            Some("Reply requested"),
            Some("Reply requested"),
        );
        check(
            true,
            Column::Needs,
            waiting,
            None,
            Some(Status::Waiting.label()),
        );
        check(
            true,
            Column::Needs,
            waiting,
            Some("  "),
            Some(Status::Waiting.label()),
        );
        check(true, Column::Needs, None, Some("unrecognized"), None);
    }

    fn card(column: Option<&str>) -> Card {
        serde_json::from_value(serde_json::json!({
            "id": "t", "space": "s", "tab": "", "cwd": "/", "phase": "idle",
            "session": "s1", "status": "review", "column": column,
        }))
        .unwrap()
    }

    #[test]
    fn a_remote_pr_needs_a_session_and_the_online_snapshot_owner() {
        let mut terminal = card(Some("review"));
        terminal.cwd = "/same/path".into();
        let mut row = RemoteCard {
            index: 0,
            machine: "Build Mac".into(),
            online: true,
            target: Target::Terminal(Box::new(terminal.clone())),
            column: Column::Review,
        };
        let host = Some("owner");
        assert_eq!(row.session_source(host, host), Some(("s1", "/same/path")));
        assert_eq!(row.session_source(host, Some("other")), None);
        assert_eq!(row.session_source(None, None), None);
        row.online = false;
        assert_eq!(row.session_source(host, host), None);
        row.online = true;
        terminal.session = None;
        row.target = Target::Terminal(Box::new(terminal));
        assert_eq!(row.session_source(host, host), None);
    }

    #[test]
    fn a_remote_card_goes_where_its_host_placed_it() {
        for c in Column::ALL {
            assert_eq!(remote_column(&card(Some(c.key()))), Some(c));
        }
        assert_eq!(remote_column(&card(None)), None, "off the board");
    }

    #[test]
    fn remote_ids_round_trip_and_never_look_local() {
        let id = remote_id(2, "a:b");
        assert!(is_remote(&id));
        assert_eq!(parse(&id), Some((2, "a:b", false)));
        let history = remote_session_id(2, "a:b");
        assert!(is_remote(&history));
        assert_eq!(parse(&history), Some((2, "a:b", true)));
        assert_eq!(parse("2:t"), None);
    }

    #[test]
    fn the_remote_board_keeps_sessions_without_a_running_terminal() {
        use fibo_core::content::{Content, Turn};
        use std::sync::Arc;
        let now = 90 * 86_400;
        let mut w = crate::workbench::tests::fixture();
        let template = w.agent_sessions.pop().unwrap();
        w.terminals[1].state = ProcessState::Exited;
        w.terminals[2].state = ProcessState::Failed;
        for (id, terminal, current, turn, interactive) in [
            ("live", Some("t0"), true, Turn::Running, true),
            ("exited", Some("t1"), true, Turn::Completed, true),
            ("failed", Some("t2"), true, Turn::Error, true),
            ("archive", Some("t-closed"), false, Turn::Completed, true),
            ("external-history", None, false, Turn::Completed, true),
            ("old", None, false, Turn::Completed, true),
            ("automation", None, false, Turn::Completed, false),
        ] {
            let updated = if id == "old" { 1 } else { now };
            w.agent_sessions.push(
                AgentSession {
                    id: id.to_owned(),
                    cli_session_id: format!("cli-{id}"),
                    name: format!("Title for {id}"),
                    terminal: terminal.map(str::to_owned),
                    current,
                    outcome: Outcome::Open,
                    updated,
                    ..template.clone().into_inner()
                }
                .into(),
            );
            w.content.insert(
                id.to_owned(),
                Arc::new(Content {
                    updated,
                    turn,
                    turn_key: format!("turn-{id}"),
                    interactive,
                    ..Default::default()
                }),
            );
        }
        let terminals = fibo_core::remote_cards::cards(&w, &Default::default(), now);
        let live = terminals
            .iter()
            .filter_map(|c| c.session.as_deref())
            .collect::<Vec<_>>();
        assert_eq!(live, ["live"], "phone terminal projection is unchanged");
        let history = board_history(&w, &terminals, now);
        let columns = history
            .iter()
            .map(|s| (s.id.as_str(), s.column))
            .collect::<Vec<_>>();
        assert_eq!(
            columns,
            [
                ("exited", Column::Needs),
                ("failed", Column::Needs),
                ("archive", Column::Review)
            ],
        );
        for s in &history {
            let local = w
                .agent_sessions
                .iter()
                .find(|local| s.id == local.id)
                .unwrap();
            assert_eq!(s.column, column_of(&w, local, now).unwrap());
            assert_eq!(s.title, w.session_title(local));
            assert_eq!(s.space.as_deref(), w.session_space(local));
        }
        assert_eq!(history[1].status, Status::Error);
        assert_eq!(history[0].seen.turn, "turn-exited");

        w.quiet_spaces.insert("space".to_owned());
        let terminals = fibo_core::remote_cards::cards(&w, &Default::default(), now);
        assert!(board_history(&w, &terminals, now).is_empty());
    }
}
