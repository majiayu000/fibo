//! Other machines' sessions in the left column (`Preset::machines`, docs/multi-machine/
//! spec.md): which rows there are and how one is drawn. State, words and titles come from
//! each machine's own host; a machine that dropped off keeps its last rows, faded.
//! `sidebar_machine_views` holds the three layouts around them.
use super::machines::remote_key;
use super::*;
use crate::machines::Link;
use crate::ui::theme::Flat as F;
use fibo_core::sidebar::{Bucket, Machines, Preset, all as all_presets};
use fibo_remote::protocol::{Card, Phase};

mod add_space;
pub(super) mod attention;
mod hosted_strips;
pub(super) mod quiet;
mod quiet_space;
mod remote_menu;
mod shared_row;
pub(in crate::workbench) use shared_row::{MachineList, MachineRow};

/// A running terminal of another machine, as its host listed it: what ⌘J and the
/// right-click menu go by. The column's rows are its sessions (`MachineRow`).
pub(super) struct RemoteRow {
    /// The name its host reports, which its peek's title shows.
    pub(super) host_name: String,
    key: String,
    pub(super) card: Card,
}

/// `user@host` reads as `host`: the short name is what fits a row.
pub(super) fn machine_label(host: &str) -> &str {
    host.rsplit('@').next().unwrap_or(host)
}
/// The letter in a machine's square mark.
pub(in crate::workbench) fn machine_letter(name: &str) -> String {
    name.chars()
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().collect())
}
/// The entry after `at`, or the first when none is current.
fn next_index(len: usize, at: Option<usize>) -> usize {
    at.map_or(0, |i| (i + 1) % len)
}
/// Where ⌘J goes in 要你处理, ordered by (tier, looked at). Going to a finished turn looks
/// at it and moves it behind the others, so "the one after it" would skip the rest not yet
/// looked at: from a finished turn, the next of its tier still to look at comes first.
fn next_stop(rows: &[(usize, bool)], at: Option<usize>) -> usize {
    let unseen = at.and_then(|i| {
        (1..rows.len())
            .map(|step| (i + step) % rows.len())
            .find(|&j| rows[j] == (rows[i].0, false))
    });
    // What blocks an Agent is not done with by looking: those go one after another.
    let finished = |i: usize| rows[i].0 >= fibo_core::status_group::needs_order(Status::Review);
    match (at, unseen) {
        (Some(i), Some(j)) if finished(i) => j,
        _ => next_index(rows.len(), at),
    }
}

/// Plain shells have their own section, but a click or 回到刚才 can still open them.
fn navigable_card(c: &Card) -> bool {
    c.outcome.as_deref() != Some("abandoned")
}

/// Session counts and the attention queue leave plain shells out.
pub(super) fn listed_card(c: &Card) -> bool {
    navigable_card(c) && (c.phase != Phase::Shell || c.note.is_some())
}

/// How wide a machine's square mark is.
pub(in crate::workbench) const MARK: f32 = 15.;

pub(in crate::workbench) fn machine_mark(letter: String, faded: bool) -> gpui::Div {
    div()
        .size(px(MARK))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(T::S4))
        .border(px(T::BORDER_WIDTH))
        .border_color(T::color(if faded {
            F::chip_line()
        } else {
            F::chip_on_line()
        }))
        .text_size(px(F::BADGE_TEXT))
        .line_height(px(MARK))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(T::color(if faded { F::third() } else { F::quiet() }))
        .child(letter)
}

impl Workbench {
    /// The presets on offer: a layout for other machines only once there are any.
    pub(super) fn sidebar_presets(&self) -> impl Iterator<Item = &'static Preset> + use<'_> {
        all_presets()
            .iter()
            .filter(|p| !p.only_with_machines() || self.hosts.embedded || !self.machines.is_empty())
    }
    pub(super) fn machine_layout(&self) -> Machines {
        if self.machines.is_empty() {
            Machines::Below
        } else {
            self.sidebar.preset().machines
        }
    }
    /// The machine the column shows alone, while it is still configured.
    pub(super) fn machine_scope(&self) -> Option<usize> {
        let host = self.sidebar.machine_scope.as_deref()?;
        matches!(self.machine_layout(), Machines::Mixed | Machines::Rail)
            .then(|| {
                // A quiet machine is never shown alone.
                self.machines.iter().position(|m| {
                    let view = crate::sync::lock(&m.view);
                    view.spec.host == host && !view.spec.quiet
                })
            })
            .flatten()
    }
    /// Whether this machine's rows are off the list: another machine shown alone, or its
    /// section folded.
    pub(super) fn local_hidden(&self) -> bool {
        self.machine_scope().is_some()
            || (self.machine_layout() == Machines::Sections
                && !self.sidebar.showing("machine:local", true))
    }
    pub(in crate::workbench) fn machine_index(&self, host: &str) -> Option<usize> {
        (0..self.machines.len()).find(|i| self.machine_host(*i).as_deref() == Some(host))
    }
    /// The reachable workbench for sidebar actions on that machine.
    pub(in crate::workbench) fn sidebar_owner(&self, index: usize) -> Option<Entity<Workbench>> {
        let view = crate::sync::lock(&self.machines.get(index)?.view);
        if view.link != Link::Online || view.spec.quiet {
            return None;
        }
        self.machine_view_by_host(&view.spec.host)
    }
    /// A sidebar target always names its machine. A missing route must never
    /// resolve to whatever happens to be on screen (including this machine).
    pub(in crate::workbench) fn sidebar_source<'a>(
        &'a self,
        host: Option<&str>,
        cx: &'a gpui::App,
    ) -> Option<&'a Self> {
        match host {
            None => Some(self),
            Some(host) => Some(self.sidebar_owner(self.machine_index(host)?)?.read(cx)),
        }
    }

    pub(in crate::workbench) fn on_sidebar_owner<R>(
        &mut self,
        host: Option<&str>,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Self, &mut Context<Self>) -> R,
    ) -> Option<R> {
        let Some(host) = host else {
            return Some(run(self, cx));
        };
        let Some(view) = self.machine_index(host).and_then(|i| self.sidebar_owner(i)) else {
            self.error = Some(t!("{machine} 现在没连上", machine = host));
            cx.notify();
            return None;
        };
        Some(view.update(cx, run))
    }

    pub(in crate::workbench) fn show_sidebar_owner(
        &mut self,
        host: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_peek(cx);
        match host {
            Some(host) => self.show_host(host.to_owned(), None, window, cx),
            None => self.leave_host(cx),
        }
        cx.notify();
    }

    pub(super) fn machine_host(&self, index: usize) -> Option<String> {
        let view = crate::sync::lock(&self.machines.get(index)?.view);
        Some(view.spec.host.clone())
    }
    pub(super) fn machine_section_key(host: &str) -> String {
        // A host can be named "local", or even contain a section's suffix.
        format!("machine:remote:{}:{host}", host.len())
    }

    /// A second connection to this machine shares the same terminal keys.
    /// The saved route, not the order of machines.json, owns the return.
    pub(super) fn remote_row_with_key(&self, host: &str, key: &str) -> Option<(usize, RemoteRow)> {
        let index = self.machine_index(host)?;
        let view = crate::sync::lock(&self.machines[index].view);
        let card = view
            .terminals
            .iter()
            .find(|c| navigable_card(c) && remote_key(&view, &c.id) == key)?
            .clone();
        let host_name = view
            .machine
            .as_ref()
            .map_or_else(|| view.spec.host.clone(), |m| m.name.clone());
        Some((
            index,
            RemoteRow {
                host_name,
                key: key.to_owned(),
                card,
            },
        ))
    }
    /// The other machines' rows that go in 会话优先's own list.
    pub(super) fn listed_remote_rows<'a>(&'a self, cx: &'a gpui::App) -> Vec<MachineList<'a>> {
        match (self.machine_scope(), self.machine_layout()) {
            (Some(index), _) => {
                let only = self.machine_space_of(index);
                self.machine_list(
                    index,
                    only.as_ref().map(|s| s.id.as_str()),
                    fibo_core::sidebar::Grouping::Recent,
                    cx,
                )
                .into_iter()
                .collect()
            }
            (None, Machines::Mixed) if self.space_filter().is_none() => (0..self.machines.len())
                .filter(|i| self.listed_machine(*i))
                .filter_map(|i| {
                    self.machine_list(i, None, fibo_core::sidebar::Grouping::Recent, cx)
                })
                .collect(),
            _ => Vec::new(),
        }
    }
    /// Ask the remote workbench for the same count its own status bar shows.
    /// The sidebar can be filtered and includes only a limited slice of history.
    pub(super) fn remote_summary(&self, index: usize, open: bool, cx: &gpui::App) -> String {
        let Some(owner) = self.machine_view(index) else {
            return t!("连接中…").to_owned();
        };
        let w = owner.read(cx);
        super::sidebar_machine_views::local_note(
            w.facts().unfinished,
            open,
            w.workspace.quiet_spaces.len(),
        )
    }
    /// Lightweight summary `(host, online, needs_you)` for chips and rail buttons in one lock.
    pub(super) fn remote_chip_info(&self, index: usize) -> Option<(String, bool, usize)> {
        let view = crate::sync::lock(&self.machines.get(index)?.view);
        let online = view.link == Link::Online;
        let need = if online && !view.spec.quiet {
            view.waiting().count()
        } else {
            0
        };
        Some((view.spec.host.clone(), online, need))
    }
    /// How many of a machine's sessions need you now. A machine that dropped off cannot
    /// say, so it counts none.
    pub(super) fn remote_needs(&self, index: usize) -> usize {
        self.remote_chip_info(index).map_or(0, |(_, _, need)| need)
    }
    /// What a quiet machine's line counts: the last it listed, connected or not.
    pub(super) fn quiet_waiting(&self, index: usize) -> usize {
        self.machines
            .get(index)
            .map_or(0, |m| crate::sync::lock(&m.view).waiting().count())
    }

    /// This machine's terminals asking to trust their folder or to update first that 要你处理
    /// counts beside its sessions (`status::first_ask_needs_you`), in a fixed order.
    pub(super) fn trust_asks(&self) -> Vec<String> {
        let now = crate::model::time::now();
        (self.store.recognition().first_asks().into_iter())
            .filter(|t| fibo_core::status::first_ask_needs_you(&self.workspace, t, now))
            .map(str::to_owned)
            .collect()
    }
    /// What 要你处理 counts on this machine: its sessions and its trust prompts.
    pub(super) fn local_needs(&self) -> usize {
        self.needs_you().len() + self.trust_asks().len()
    }
    /// Whether the title row shows 下一个要你的.
    pub(super) fn anything_waits(&self) -> bool {
        self.wants().0 > 0
    }
    /// How many need you on every machine and the most urgent kind among them (asking,
    /// then failed, then finished for you to check). Drawn as another machine's main area,
    /// the window's count, which sees every machine (`hosts`).
    pub(super) fn wants(&self) -> (usize, Status) {
        if let Some(window) = self.hosts.window_wants {
            return window;
        }
        // Worked out once a second per snapshot: the title row asks every frame.
        let facts = self.facts();
        let (waiting, error) = (facts.needs_asking, facts.needs_failed);
        let needs = self.local_needs();
        let (there, asks, failed) = self.hosts.remote_waiting.wants;
        // A question on a resumed conversation changes its urgency even
        // when that session was already counted once for review.
        let question = self
            .store
            .recognition()
            .first_asks()
            .into_iter()
            .any(|t| fibo_core::status::first_ask_visible(&self.workspace, t));
        let group = if asks || waiting || question {
            Status::Waiting
        } else if failed || error {
            Status::Error
        } else {
            Status::Review
        };
        (needs + there, group)
    }
    /// 下一个要你的: every session 要你处理 counts, on every machine, since the key goes to
    /// all of them. The chip takes the color of the most urgent kind it holds (asking, then
    /// failed, then finished for you to check).
    pub(super) fn next_waiting_chip(&self, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        // One count for everything that needs you; the color says the most urgent kind.
        let (count, group) = self.wants();
        let text = fibo_core::status::needs_you_word();
        let (dot_color, ink, wash) = group.colors();
        let key = crate::keymap::current(cx)
            .chords(crate::keymap::Action::NextWaiting)
            .first()
            .map(|c| c.display());
        button("next-waiting", "")
            .aria_label(t!("{text}，共 {count} 个", text, count))
            .h(px(T::NEXT_CHIP))
            .pl(px(T::S8))
            .pr(px(T::S10))
            .gap(px(T::S6))
            .bg(wash)
            .text_color(ink)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(div().size(px(T::DOT)).rounded_full().bg(dot_color))
            .child(text)
            .child(div().font_features(T::tabular()).child(count.to_string()))
            .when_some(key, |d, key| {
                d.child(
                    div()
                        .px(px(T::S4))
                        .rounded(px(T::CHIP_RADIUS))
                        .border(px(T::BORDER_WIDTH))
                        .border_color(ink)
                        .opacity(T::KBD_OPACITY)
                        .text_size(px(T::KBD_SIZE))
                        .font_weight(gpui::FontWeight::NORMAL)
                        .child(key),
                )
            })
            .on_click(cx.listener(|this, _, window, cx| this.next_waiting(window, cx)))
    }
    pub(super) fn jump_status(&self, s: &AgentSession) -> Status {
        if s.current
            && let Some(t) = s.terminal.as_deref()
            && self.store.recognition().asks_first(t)
            && fibo_core::status::first_ask_visible(&self.workspace, t)
        {
            return Status::Waiting;
        }
        status_of(&self.workspace, s)
    }
    /// The menu can outlive a first prompt. Never follow a row after the prompt went away.
    pub(crate) fn open_first_prompt(
        &mut self,
        terminal: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.store.recognition().asks_first(terminal)
            || !fibo_core::status::first_ask_visible(&self.workspace, terminal)
        {
            return;
        }
        self.cancel_host_pick();
        self.cancel_pending_notice(cx);
        self.note_jump(&self.local_terminal_key(terminal), cx);
        self.focus_first_prompt(terminal, window, cx);
        self.note_landed();
    }
    fn focus_first_prompt(&mut self, terminal: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_peek(cx);
        let space = self
            .workspace
            .terminal_tab(terminal)
            .map(|t| t.space.clone());
        self.reveal_machine(None, space.as_deref());
        self.focus_terminal(terminal, window, cx);
    }
    pub(super) fn next_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // As another machine's main area, the window's key: it goes to every machine.
        if self.hosts.embedded {
            cx.emit(super::hosts::HostEvent::NextWaiting);
            return;
        }
        enum Next {
            Here(AgentSession),
            Trust(String),
            There(usize, Box<Card>, String),
            Saved(usize, String, Option<String>),
        }
        // What blocks an Agent comes up before a finished turn to check (`needs_order`).
        let tier = |g: Option<Status>| g.map_or(usize::MAX, fibo_core::status_group::needs_order);
        // The row's own mark: a filled dot is a finished turn not looked at yet. What asks
        // or failed stays where it is, looked at or not.
        let looked_at = |w: &Self, s: &AgentSession| {
            let (g, attention) = session_status(&w.workspace, &w.attention.unseen, s);
            !g.blocked() && !attention
        };
        let mut all: Vec<((usize, bool), String, Next)> = self
            .needs_you()
            .into_iter()
            .map(|s| {
                let g = self.jump_status(s);
                (
                    (tier(Some(g)), !g.blocked() && looked_at(self, s)),
                    s.id.clone(),
                    Next::Here(s.clone()),
                )
            })
            .collect();
        // Another machine's, by that machine's own rows here; false until they are read.
        let there = |index: usize, id: Option<&str>| {
            let w = self.machine_view(index).map(|v| v.read(cx));
            w.zip(id).is_some_and(|(w, id)| {
                (w.workspace.agent_sessions.iter())
                    .find(|s| s.id == id)
                    .is_some_and(|s| looked_at(w, s))
            })
        };
        // A folder to trust holds the Agent back as a question does.
        all.extend(self.trust_asks().into_iter().map(|t| {
            (
                (tier(Some(Status::Waiting)), false),
                self.local_terminal_key(&t),
                Next::Trust(t),
            )
        }));
        all.extend(self.remote_waiting_rows().map(|(index, r)| {
            let g = r.card.status.as_deref().and_then(Status::from_key);
            let seen = !g.is_some_and(Status::blocked) && there(index, r.card.session.as_deref());
            (
                (tier(g), seen),
                r.key,
                Next::There(index, Box::new(r.card), r.host_name),
            )
        }));
        for &index in &self.hosts.remote_waiting.routes {
            // Looking up the owner in `there` takes the same machine lock.
            let history = crate::sync::lock(&self.machines[index].view)
                .board_history
                .clone();
            all.extend(history.iter().filter(|s| s.needs_you).map(|s| {
                (
                    (tier(Some(s.status)), there(index, Some(&s.id))),
                    super::board::remote::remote_session_id(index, &s.id),
                    Next::Saved(index, s.id.clone(), s.space.clone()),
                )
            }));
        }
        if all.is_empty() {
            return;
        }
        all.sort_by_key(|(place, _, _)| *place);
        let current = self.here_key(cx);
        let remote_history = self.front_remote_history(cx);
        let reading_history = remote_history.is_some();
        let remote_current = remote_history
            .or_else(|| self.front_remote_terminal(cx))
            .map(|(route, target)| (self.hosts.remote_waiting.owner_for(route), target));
        let at = all
            .iter()
            .position(|(_, key, next)| match (next, &remote_current) {
                (Next::There(index, card, _), Some((owner, terminal))) if !reading_history => {
                    owner == index && terminal == &card.id
                }
                (Next::Saved(index, id, _), Some((owner, session))) if reading_history => {
                    owner == index && session == id
                }
                (_, Some(_)) => false,
                (_, None) => Some(key) == current.as_ref(),
            });
        let places: Vec<_> = all.iter().map(|(place, _, _)| *place).collect();
        let index = next_stop(&places, at);
        let (_, key, next) = all.swap_remove(index);
        self.note_jump(&key, cx);
        match next {
            Next::Here(session) => {
                let space = self.workspace.session_space(&session).map(str::to_owned);
                self.reveal_machine(None, space.as_deref());
                self.enter_card(&session, window, cx);
            }
            Next::Trust(terminal) => self.focus_first_prompt(&terminal, window, cx),
            Next::There(index, card, name) => {
                self.reveal_machine(Some(index), Some(&card.space));
                self.open_remote_peek(index, *card, &name, window, cx);
            }
            Next::Saved(index, id, space) => {
                self.reveal_machine(Some(index), space.as_deref());
                self.open_remote_board_session(index, &id, window, cx);
            }
        }
        self.note_landed();
    }
    fn remote_waiting_rows(&self) -> impl Iterator<Item = (usize, RemoteRow)> + '_ {
        self.hosts.remote_waiting.routes.iter().flat_map(|&index| {
            let Some(remote) = self.machines.get(index) else {
                return Vec::new().into_iter();
            };
            let view = crate::sync::lock(&remote.view);
            let host_name = view
                .machine
                .as_ref()
                .map_or_else(|| view.spec.host.clone(), |m| m.name.clone());
            let rows: Vec<_> = view
                .terminals
                .iter()
                .filter(|c| listed_card(c) && c.needs_you)
                .map(|card| {
                    (
                        index,
                        RemoteRow {
                            host_name: host_name.clone(),
                            key: remote_key(&view, &card.id),
                            card: card.clone(),
                        },
                    )
                })
                .collect();
            rows.into_iter()
        })
    }
    /// Makes sure the session opened by a jump is on the list: a space shown alone stays
    /// so when the row is in it, on this machine and on another alike.
    pub(super) fn reveal_machine(&mut self, index: Option<usize>, space: Option<&str>) {
        let host = index.and_then(|i| self.machine_host(i));
        self.sidebar
            .discard_unrelated_filter(host.as_deref(), space);
        match self.machine_layout() {
            Machines::Rail => self.set_machine_scope(host),
            Machines::Mixed => {
                if self.sidebar.machine_scope != host {
                    self.set_machine_scope(None);
                }
            }
            Machines::Sections | Machines::Below => {
                if let Some(host) = host {
                    self.open_sidebar_group(Self::machine_section_key(&host));
                } else if self.machine_layout() == Machines::Sections {
                    self.open_sidebar_group("machine:local".into());
                }
            }
        }
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub fn visual_choose_preset(&mut self, id: &str, cx: &mut Context<Self>) {
        self.choose_sidebar_preset(id, cx);
    }
    /// What the list shows now: other machines' rows on it, the machine shown alone, and
    /// whether this machine's rows are off the list.
    pub fn visual_column(&self, cx: &gpui::App) -> (usize, Option<usize>, bool) {
        (
            self.listed_remote_rows(cx)
                .iter()
                .map(|m| m.pinned.len() + m.open.len() + m.closed.len())
                .sum(),
            self.machine_scope(),
            self.local_hidden(),
        )
    }
    pub fn visual_scope_machine(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        self.set_machine_scope(index.and_then(|i| self.machine_host(i)));
        cx.notify();
    }
    pub fn visual_next_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.next_waiting(window, cx);
    }
    pub fn visual_wants(&self) -> usize {
        self.local_needs() + self.hosts.remote_waiting.wants.0
    }
    pub fn visual_rail_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_settings_page(settings::Page::Phones, window, cx);
    }
    pub fn visual_machine_space_ids(&self, index: usize) -> Vec<String> {
        let view = crate::sync::lock(&self.machines[index].view);
        view.spaces.iter().map(|s| s.id.clone()).collect()
    }
    pub fn visual_machine_online(&self, index: usize) -> Option<bool> {
        let view = crate::sync::lock(&self.machines.get(index)?.view);
        Some(view.link == Link::Online)
    }
    pub fn visual_sidebar_presets(&self) -> Vec<String> {
        self.sidebar_presets().map(|p| p.id.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "visual-test")]
    #[gpui::test]
    fn a_hooks_prompt_on_review_raises_priority_without_counting_twice(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let mut workspace = fibo_core::sample::every_state();
        workspace
            .agent_sessions
            .retain(|s| matches!(s.id.as_str(), "review" | "error"));
        let here = crate::workbench::tests::bench(cx, "here", workspace);
        here.update(cx, |w, _| {
            assert_eq!(w.wants(), (2, Status::Error));
            let mut seen = fibo_core::protocol::RecognitionStatus::default();
            seen.terminal_hooks.insert(
                "pty-review".into(),
                fibo_core::protocol::HooksPrompt {
                    instance: "seen".into(),
                    agent: fibo_core::agent::Agent::Codex,
                    question: "Review hooks".into(),
                },
            );
            w.store.set_recognition(seen, w.workspace.revision);
            assert_eq!(w.wants(), (2, Status::Waiting));
            assert_eq!(
                w.jump_status(w.workspace.current_agent("pty-review").unwrap()),
                Status::Waiting
            );
            assert!(w.trust_asks().is_empty());
        });
    }

    #[cfg(feature = "visual-test")]
    #[gpui::test]
    fn next_waiting_advances_from_hooks_on_a_deferred_session(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let mut workspace = fibo_core::sample::every_state();
        workspace
            .agent_sessions
            .retain(|s| matches!(s.id.as_str(), "deferred" | "error"));
        let here = crate::workbench::tests::bench(cx, "here", workspace);
        here.update_in(cx, |w, window, cx| {
            w.store.begin_busy(None);
            let mut seen = fibo_core::protocol::RecognitionStatus::default();
            seen.terminal_hooks.insert(
                "pty-deferred".into(),
                fibo_core::protocol::HooksPrompt {
                    instance: "seen".into(),
                    agent: fibo_core::agent::Agent::Claude,
                    question: "Review hooks".into(),
                },
            );
            w.store.set_recognition(seen, w.workspace.revision);
            assert_eq!(w.wants(), (2, Status::Waiting));
            w.open_first_prompt("pty-deferred", window, cx);
            assert_eq!(w.here_key(cx).as_deref(), Some("deferred"));
            for expected in ["error", "deferred", "error"] {
                w.next_waiting(window, cx);
                assert_eq!(w.here_key(cx).as_deref(), Some(expected));
            }
            w.store
                .set_recognition(Default::default(), w.workspace.revision);
            w.open_first_prompt("pty-deferred", window, cx);
            assert_eq!(w.here_key(cx).as_deref(), Some("error"));
        });
    }

    #[test]
    fn a_machine_reads_by_its_short_name() {
        assert_eq!(machine_label("apple"), "apple");
        assert_eq!(machine_label("me@apple.local"), "apple.local");
        assert_eq!(machine_letter("apple"), "A");
        assert_eq!(machine_letter("苹果"), "苹");
        assert_eq!(machine_letter(""), "");
    }

    #[test]
    fn the_next_one_cycles_and_starts_at_the_first() {
        assert_eq!(next_index(3, None), 0);
        assert_eq!(next_index(3, Some(0)), 1);
        assert_eq!(next_index(3, Some(2)), 0);
    }

    /// 29 of 34 finished turns had been looked at and only not marked done (12-23): ⌘J
    /// went through them in between the new ones.
    #[test]
    fn the_next_one_is_a_turn_not_looked_at_yet() {
        let review = fibo_core::status_group::needs_order(Status::Review);
        let (ask, new, old) = ((0, false), (review, false), (review, true));
        // From nowhere, and from a question: what blocks an Agent first, as before.
        assert_eq!(next_stop(&[ask, ask, new, old], None), 0);
        assert_eq!(next_stop(&[ask, ask, new, old], Some(0)), 1);
        assert_eq!(next_stop(&[ask, ask, new, old], Some(1)), 2);
        // Looking at a new one moved it behind the rest: the other new ones still come.
        assert_eq!(next_stop(&[ask, new, new, old, old], Some(4)), 1);
        // Not marked as looked at yet: the next new one all the same, never itself.
        assert_eq!(next_stop(&[new, new, old], Some(0)), 1);
        assert_eq!(next_stop(&[new, old], Some(0)), 1);
        // None left: one after another, around to the questions.
        assert_eq!(next_stop(&[ask, old, old], Some(1)), 2);
        assert_eq!(next_stop(&[ask, old, old], Some(2)), 0);
        assert_eq!(next_stop(&[old], Some(0)), 0);
    }

    /// 「为啥有个圆圈」(11-10): a state this build cannot tell draws `?`, not 停着's ring,
    /// on a terminal with no conversation. Another machine's rows are its sessions, whose
    /// state this build works out itself.
    #[test]
    fn a_state_nobody_said_is_not_drawn_as_stopped() {
        let unlinked = include_str!("sidebar_list/unlinked.rs");
        assert!(unlinked.contains("widgets::unknown_mark("));
        assert!(unlinked.contains("flat_unknown()"));
        for list in [
            include_str!("sidebar/view.rs"),
            include_str!("sidebar_machine_views.rs"),
        ] {
            assert!(list.contains("self.unlinked_rows("));
            assert!(!list.contains("map_or(Status::Stale"));
            assert!(!list.contains("then_some(Status::Stale)"));
        }
        assert_eq!(Status::from_key("someday"), None);
    }
}
