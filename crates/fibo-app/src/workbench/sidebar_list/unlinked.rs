//! Terminals with no linked conversation. In a recent list an active shell and
//! Agents awaiting their first turn sit with fresh sessions. Other shells fold away.
//! Directory and plugin lists keep their own unlinked heading.
use super::*;
use crate::ui::theme::Flat as F;
use crate::workbench::sidebar_flat::{flat_row_box, flat_selected_edge};

const TITLE: &str = tk!("未关联的终端");

/// One such terminal: its short note, the reason a hover shows, and its dot's state.
pub(in crate::workbench) struct Unlinked {
    pub terminal: String,
    pub note: String,
    pub why: String,
    /// What its program reported; none when nothing did.
    pub group: Option<Status>,
    agent: Option<Agent>,
    shell: bool,
    space: String,
    /// Another machine's: its index and the key its peek goes by.
    pub there: Option<(usize, String)>,
}

/// An adapter's specific message (e.g. recording is disabled) takes priority
/// over the generic first-turn label. Don't infer a state from its prose.
fn waiting_for_input(r: &RecognitionStatus, terminal: &str) -> bool {
    !r.asks_first(terminal)
        && !r.terminal_reports.contains_key(terminal)
        && (!r.terminal_notes.contains_key(terminal)
            || r.terminal_hints
                .get(terminal)
                .is_some_and(|hint| hint.starts_with(fibo_core::i18n::say(AGENT_UNBOUND_PREFIX))))
}

impl Unlinked {
    pub(in crate::workbench) fn focused(&self, here: Option<&str>, route: Option<usize>) -> bool {
        let (owner, key) = match &self.there {
            Some((index, key)) => (Some(*index), key),
            None => (None, &self.terminal),
        };
        owner == route && here == Some(key.as_str())
    }

    /// None goes in 其他终端. A question or a self-reported state takes precedence.
    pub(in crate::workbench) fn section(&self, focused: bool) -> Option<Bucket> {
        match self.group.map(bucket) {
            Some(Bucket::Attention) => Some(Bucket::Attention),
            Some(Bucket::Running) => Some(Bucket::Running),
            _ if self.shell && !focused => None,
            None | Some(Bucket::Fresh) => Some(Bucket::Fresh),
            _ => None,
        }
    }
}

/// The heading, or none: no such terminal, no empty group.
fn heading_text(count: usize) -> Option<(&'static str, usize)> {
    (count > 0).then_some((fibo_core::i18n::say(TITLE), count))
}

/// The list a row sits in, whose rows it lines up with.
#[derive(Clone, Copy)]
enum Look {
    /// 会话优先's `flat_row`: the state at the head.
    Flat,
    /// `dense_row`: the Agent's mark at the head.
    Dense,
    /// `session_row`: the same head, larger text.
    Standard,
}

fn row_box(id: gpui::SharedString, look: Look, focused: bool) -> gpui::Stateful<gpui::Div> {
    match look {
        Look::Flat => flat_row_box(id, focused, false),
        Look::Dense | Look::Standard => div()
            .id(id)
            .h(px(T::ROW))
            .px(px(T::S8))
            .flex()
            .items_center()
            .gap(px(T::S8))
            .rounded(px(T::CONTROL_RADIUS))
            .cursor_pointer()
            .when(focused, |d| d.bg(T::color(T::raised())))
            .hover(|s| s.bg(T::color(T::raised()))),
    }
}

fn row_text(look: Look, note: String) -> gpui::Div {
    let text = div().flex_1().min_w_0().truncate();
    match look {
        Look::Flat => text
            .text_size(px(F::TITLE))
            .line_height(px(F::TITLE_LINE))
            .text_color(T::color(F::quiet())),
        Look::Dense => text
            .font_family(T::UI_FONT)
            .text_size(px(T::SMALL))
            .text_color(T::color(T::muted())),
        Look::Standard => text
            .text_size(px(T::MONO_SIZE))
            .text_color(T::color(T::muted())),
    }
    .child(note)
}

impl Workbench {
    fn row_mark(&self, look: Look, group: Option<Status>, cx: &Context<Self>) -> gpui::AnyElement {
        let Some(group) = group else {
            return match look {
                Look::Flat => crate::workbench::sidebar_flat::flat_unknown(),
                Look::Dense | Look::Standard => div()
                    .w(px(T::BOARD_MARK))
                    .flex_shrink_0()
                    .flex()
                    .justify_center()
                    .child(crate::ui::widgets::unknown_mark(
                        T::BOARD_MARK,
                        T::SMALL,
                        T::color(T::muted()),
                    ))
                    .into_any_element(),
            };
        };
        match look {
            Look::Flat => self.flat_session_mark(group, false, cx),
            // Centered where the neighbours draw their Agent's mark.
            Look::Dense | Look::Standard => div()
                .w(px(T::BOARD_MARK))
                .flex_shrink_0()
                .flex()
                .justify_center()
                .child(seen_dot(group))
                .into_any_element(),
        }
    }

    /// Count earlier waiting panes on this machine, excluding quiet terminals.
    /// Binding alone should not rename the row.
    pub(in crate::workbench) fn waiting_title(&self, agent: Agent, id: &str) -> String {
        let recognition = self.store.recognition();
        let facts = self.facts();
        let number = 1 + self
            .workspace
            .terminals
            .iter()
            .take_while(|t| t.id != id)
            .filter(|t| t.state == ProcessState::Running)
            .filter(|t| match facts.current_agent(&self.workspace, &t.id) {
                Some(s) => s.runtime == agent && status_of(&self.workspace, s) == Status::Fresh,
                None => {
                    recognition.terminal_agents.get(&t.id) == Some(&agent)
                        && waiting_for_input(recognition, &t.id)
                }
            })
            .filter(|t| !self.workspace.terminal_quiet(&t.id))
            .count();
        let name = agent.name();
        let agent = if number == 1 {
            name.to_owned()
        } else {
            format!("{name} {number}")
        };
        t!("{agent} · 等待输入", agent)
    }

    /// A tab in the owner's space, without a current (or resuming) conversation.
    pub(in crate::workbench) fn unlinked_in(
        &self,
        recent: bool,
        keep: impl Fn(&Tab) -> bool,
    ) -> Vec<Unlinked> {
        let recognition = self.store.recognition();
        let facts = self.facts();
        let mut names = HashMap::new();
        let mut rows = Vec::new();
        for t in &self.workspace.terminals {
            if t.state != ProcessState::Running
                || facts.current_agent(&self.workspace, &t.id).is_some()
                || self.resuming.resumed.values().any(|id| id == &t.id)
                || self.workspace.terminal_quiet(&t.id)
            {
                continue;
            }
            let Some(tab) = self.workspace.terminal_tab(&t.id).filter(|tab| keep(tab)) else {
                continue;
            };
            let view = unlinked_view(recognition, &self.workspace, &t.id);
            if !recent && view.is_none() {
                continue;
            }
            let agent = recognition.terminal_agents.get(&t.id).copied();
            let shell = view.is_none() && agent.is_none();
            let (group, note, why) = match (view, agent) {
                (Some((group, n)), _)
                    if !recent || agent.is_none() || !waiting_for_input(recognition, &t.id) =>
                {
                    (group, n.note, n.why)
                }
                (view, Some(a)) => {
                    let why = view
                        .map_or_else(|| t.cwd.clone(), |(_, n)| format!("{}\n{}", n.note, n.why));
                    (None, self.waiting_title(a, &t.id), why)
                }
                (_, None) => {
                    let name = if let Some(title) = tab.custom_title() {
                        title.to_owned()
                    } else {
                        let program = t.program_name();
                        let folder = folder_name(&t.cwd);
                        if folder.is_empty() {
                            program.into()
                        } else {
                            format!("{folder} · {program}")
                        }
                    };
                    let number = names.entry(name.clone()).or_insert(0);
                    *number += 1;
                    let note = if *number == 1 {
                        name
                    } else {
                        format!("{name} {number}")
                    };
                    (None, note, t.cwd.clone())
                }
            };
            rows.push(Unlinked {
                terminal: t.id.clone(),
                note,
                why,
                group,
                agent,
                shell,
                space: tab.space.clone(),
                there: None,
            });
        }
        if recent {
            rows.reverse();
        } else {
            rows.sort_by(|a, b| a.terminal.cmp(&b.terminal));
        }
        rows
    }
    /// Machine `index`'s such terminals, from its workbench here, in `space` when given;
    /// none in a space put aside.
    pub(in crate::workbench) fn remote_unlinked(
        &self,
        index: usize,
        space: Option<&str>,
        cx: &gpui::App,
    ) -> Vec<Unlinked> {
        let (Some(remote), Some(view)) = (self.machines.get(index), self.machine_view(index))
        else {
            return Vec::new();
        };
        let w = view.read(cx);
        let mut rows = w.unlinked_in(self.sidebar.preset().group == Grouping::Recent, |tab| {
            space.is_none_or(|s| tab.space == s)
        });
        let v = crate::sync::lock(&remote.view);
        for r in &mut rows {
            r.there = Some((index, super::super::machines::remote_key(&v, &r.terminal)));
        }
        rows
    }
    /// Those of the other machines whose rows go in this column's own list.
    pub(in crate::workbench) fn listed_remote_unlinked(&self, cx: &gpui::App) -> Vec<Unlinked> {
        use fibo_core::sidebar::Machines;
        match (self.machine_scope(), self.machine_layout()) {
            (Some(index), _) => {
                let space = self.machine_space_of(index).map(|s| s.id.clone());
                self.remote_unlinked(index, space.as_deref(), cx)
            }
            (None, Machines::Mixed) if self.space_filter().is_none() => (0..self.machines.len())
                .filter(|i| self.listed_machine(*i))
                .flat_map(|i| self.remote_unlinked(i, None, cx))
                .collect(),
            _ => Vec::new(),
        }
    }
    /// The quiet line counts first prompts even before they have a session to draw.
    /// Keep them in the same muted fold, without another heading or a state color.
    pub(in crate::workbench) fn quiet_questions(
        &self,
        index: usize,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        use crate::workbench::sidebar_machines::quiet::{QuietTarget, quiet_ring};
        let Some(owner) = self.machine_view(index) else {
            return Vec::new();
        };
        let seen = owner.read(cx).store.recognition();
        let here = self.in_front(cx);
        let front = self.front_listed_route();
        self.remote_unlinked(index, None, cx)
            .into_iter()
            .filter(|r| seen.asks_first(&r.terminal))
            .filter_map(|r| {
                let (_, key) = r.there?;
                let focused = front == Some(index) && here.as_ref() == Some(&key);
                let id = format!("quiet-ask-{index}-{}", r.terminal);
                let item = flat_row_box(id.into(), focused, false)
                    .h(px(crate::workbench::sidebar_flat::ONE_LINE_ROW))
                    .child(quiet_ring())
                    .child(row_text(Look::Flat, r.note).text_color(T::color(F::third())))
                    .when(focused, |d| d.child(flat_selected_edge()));
                let target = QuietTarget::Question {
                    terminal: r.terminal,
                    why: r.why,
                };
                let item = self.quiet_row_click(item, index, target, cx);
                Some(self.machine_menu_on(item, index, cx).into_any_element())
            })
            .collect()
    }

    /// Directory and plugin lists retain the separate unlinked group.
    pub(in crate::workbench) fn unlinked_rows(
        &self,
        rows: Vec<Unlinked>,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let Some((title, count)) = heading_text(rows.len()) else {
            return vec![];
        };
        let here = self.in_front(cx);
        let route = self.front_listed_route();
        std::iter::once(self.heading(title.to_owned(), count, cx).into_any_element())
            .chain(rows.iter().filter_map(|row| {
                self.unlinked_row(row, row.focused(here.as_deref(), route), false, cx)
            }))
            .collect()
    }

    pub(in crate::workbench) fn unlinked_row(
        &self,
        row: &Unlinked,
        focused: bool,
        recent: bool,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let look = match (recent, self.sidebar.dense()) {
            (true, _) => Look::Flat,
            (false, true) => Look::Dense,
            (false, false) => Look::Standard,
        };
        let terminal = row.terminal.clone();
        let why = row.why.clone();
        let (id, host) = match &row.there {
            Some((index, _)) => (
                format!("remote-unread-{index}-{terminal}"),
                Some(self.machine_host(*index)?),
            ),
            None => (format!("unread-row-{terminal}"), None),
        };
        let mark = if recent && row.group.is_none() && (row.shell || row.agent.is_some()) {
            crate::workbench::sidebar_flat::fresh_mark(row.agent, focused)
        } else {
            self.row_mark(look, row.group, cx)
        };
        let space = if recent
            && row.agent.is_some()
            && self.sidebar.filtered_space(host.as_deref()).is_none()
        {
            self.sidebar_source(host.as_deref(), cx).and_then(|owner| {
                let space = owner.workspace.spaces.iter().find(|s| s.id == row.space)?;
                Some(Self::space_tag(owner.space_mesh(&space.id), &space.name))
            })
        } else {
            None
        };
        Some(
            row_box(id.into(), look, focused)
                .child(mark)
                .child(row_text(look, row.note.clone()))
                .children(space)
                .when(recent && focused, |d| {
                    let key = row.there.as_ref().map_or(&terminal, |(_, key)| key);
                    d.child(flat_selected_edge()).child(
                        self.note_remote_row(
                            key.clone(),
                            row.section(true).unwrap_or(Bucket::Stopped),
                        ),
                    )
                })
                .tooltip(move |_, cx| {
                    cx.new(|_| super::super::render::TextTip(why.clone().into()))
                        .into()
                })
                .map(|d| {
                    let host = host.clone();
                    let terminal = terminal.clone();
                    d.on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.unlinked_menu(
                                host.as_deref(),
                                &terminal,
                                event.position,
                                window,
                                cx,
                            );
                        }),
                    )
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(host) = &host {
                        if let Some(index) = this.machine_index(host) {
                            this.click_there(index, &terminal, false, window, cx);
                        }
                        return;
                    }
                    // As a session row's click does, or the peek stays over the terminal.
                    this.close_peek(cx);
                    this.focus_terminal(&terminal, window, cx);
                }))
                .into_any_element(),
        )
    }

    /// A terminal with no linked session gets its owner's ordinary pane menu.
    fn unlinked_menu(
        &mut self,
        host: Option<&str>,
        terminal: &str,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opened = self.on_sidebar_owner(host, cx, |owner, cx| {
            if owner.workspace.terminal_tab(terminal).is_none() {
                return false;
            }
            owner.layout.menu = Some(owner.pane_menu(terminal, position, None));
            cx.notify();
            true
        });
        if opened == Some(true) {
            self.show_sidebar_owner(host, window, cx);
        }
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub(crate) fn visual_unlinked_menu(
        &mut self,
        index: usize,
        terminal: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host = self.machine_host(index).unwrap();
        self.unlinked_menu(Some(&host), terminal, window.mouse_position(), window, cx);
    }
    /// A click on another machine's 未关联的终端 row for `terminal`, as the row's own click
    /// goes; false when the column does not list such a row.
    pub fn visual_click_remote_unlinked(
        &mut self,
        terminal: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = (0..self.machines.len())
            .find(|i| (self.remote_unlinked(*i, None, cx).iter()).any(|r| r.terminal == terminal))
        else {
            return false;
        };
        self.click_there(index, terminal, false, window, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AbsoluteLength, DefiniteLength, Length, Styled, TextStyleRefinement};

    fn points(length: Option<impl Into<Length>>) -> f32 {
        match length.map(Into::into) {
            Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(p)))) => p.into(),
            other => panic!("not a length in pixels: {other:?}"),
        }
    }
    /// Where a row's dot and its text start, from the row's own box and its dot's width.
    fn columns(row: &mut gpui::Stateful<gpui::Div>, dot: f32) -> (f32, f32) {
        let style = row.style();
        let start = points(style.margin.left) + points(style.padding.left);
        (start, start + dot + points(style.gap.width))
    }

    #[test]
    fn no_such_terminal_means_no_heading() {
        assert_eq!(heading_text(0), None);
        assert_eq!(heading_text(2), Some((TITLE, 2)));
    }

    #[cfg(feature = "visual-test")]
    #[gpui::test]
    fn a_quiet_terminal_neither_appears_nor_numbers_a_waiting_agent(cx: &mut gpui::TestAppContext) {
        use crate::workbench::tests::{bench, fixture};
        let cx = cx.add_empty_window();
        let mut workspace = fixture();
        workspace.quiet_spaces.insert("space".into());
        workspace.spaces.push(Space {
            id: "work".into(),
            ..workspace.spaces[0].clone()
        });
        workspace.tabs[0].layout = Some(Layout::Leaf("t0".into()));
        workspace.tabs.push(Tab {
            id: "second".into(),
            space: "work".into(),
            layout: Some(Layout::Leaf("t2".into())),
            ..workspace.tabs[0].clone()
        });
        bench(cx, "quiet", workspace).update(cx, |w, _| {
            let mut status = w.store.recognition().clone();
            status.terminal_agents.insert("t0".into(), Agent::Codex);
            status.terminal_agents.insert("t2".into(), Agent::Codex);
            w.store.set_recognition(status, w.workspace.revision);
            let rows = w.unlinked_in(true, |_| true);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].terminal, "t2");
            assert_eq!(rows[0].note, "Codex · 等待输入");
        });
    }

    #[cfg(feature = "visual-test")]
    #[gpui::test]
    fn the_heading_plus_and_fresh_shell_belong_to_the_selected_machine(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::machines::{Link, Remote, Spec};
        use crate::workbench::tests::{bench, fixture};
        let cx = cx.add_empty_window();
        let here = bench(cx, "here", fixture());
        let there = bench(cx, "far", fixture());
        let remote = Remote::new(Spec::new("far".into()));
        {
            let mut v = remote.view.lock().unwrap();
            v.link = Link::Online;
            v.snapshot = Some(("far".into(), 1));
        }
        there.update(cx, |w, _| {
            w.store.begin_busy(None);
            w.nav.focused = Some("t0".into());
        });
        here.update(cx, |w, cx| {
            w.store.begin_busy(None);
            w.nav.focused = Some("t0".into());
            w.machines.push(remote);
            w.hosts.views.push(("far".into(), there.clone()));
            w.sidebar.preset = "machine-fold".into();
            let key = Workbench::machine_section_key("far");
            w.sidebar.toggled.insert(key.clone(), false);
            w.sidebar.toggled.insert("machine:local".into(), false);
            let local = w.unlinked_in(true, |_| true);
            let far = w.remote_unlinked(0, Some("space"), cx);
            let shell = far.iter().find(|row| row.terminal == "t0").unwrap();
            let home = local.iter().find(|row| row.terminal == "t0").unwrap();
            let active = |w: &Workbench, row: &Unlinked, cx: &gpui::App| {
                row.section(row.focused(w.in_front(cx).as_deref(), w.front_listed_route()))
            };
            assert_eq!(active(w, home, cx), Some(Bucket::Fresh));
            assert_eq!(active(w, shell, cx), None);
            assert!(w.remote_unlinked(0, Some("away"), cx).is_empty());
            w.open_heading_shell(Some("far"), cx);
            assert!(w.sidebar.open(&key, true));
            w.store.end_busy();
            assert!(w.store.next_launch().is_none());
            assert!(there.update(cx, |owner, _| {
                owner.store.end_busy();
                owner.store.next_launch().is_some()
            }));
            assert_eq!(active(w, home, cx), None);
            assert_eq!(active(w, shell, cx), Some(Bucket::Fresh));
            w.store.begin_busy(None);
            w.open_heading_shell(None, cx);
            assert!(w.sidebar.open("machine:local", true));
            w.store.end_busy();
            assert!(w.store.next_launch().is_some());
            assert_eq!(active(w, home, cx), Some(Bucket::Fresh));
            assert_eq!(active(w, shell, cx), None);
        });
    }

    /// 「两个栏不是一样宽的」: a row's box starts where the search field and the chips do,
    /// on both sides, however its contents are placed.
    #[test]
    fn a_rows_box_lines_up_with_the_controls_above_it() {
        let id = || gpui::SharedString::from("row");
        let mut session = flat_row_box(id(), false, false);
        let style = session.style();
        assert_eq!(points(style.margin.left), T::S12);
        assert_eq!(points(style.margin.right), T::S12);
    }

    /// 「会话 7」 over 3 sessions while the same column says 「未关联的终端 4」.
    #[test]
    fn the_session_counts_leave_these_terminals_out() {
        let view = include_str!("../sidebar/view.rs");
        assert!(view.contains("let listed_count = rows.open.len() + rows.pinned.len();"));
        assert!(view.contains("self.sessions_header(listed_count, cx)"));
        assert!(view.contains("self.flat_column(sidebar, todo_count, cx)"));
    }

    /// 「好像没对齐」: dot and text in the columns of 会话优先's own rows,
    /// in the size of the session titles beside them.
    #[test]
    fn a_placeholder_row_takes_the_columns_of_the_rows_around_it() {
        let id = || gpui::SharedString::from("row");
        let mut placeholder = row_box(id(), Look::Flat, false);
        let mut session = flat_row_box(id(), false, false);
        let at = columns(&mut placeholder, F::STATE);
        assert_eq!(at, columns(&mut session, F::STATE));
        assert_eq!(at, (F::EDGE, F::EDGE + F::STATE + F::ROW_GAP));
        let TextStyleRefinement { font_size, .. } =
            row_text(Look::Flat, String::new()).style().text.clone();
        assert_eq!(font_size, Some(px(F::TITLE).into()));
    }
}
