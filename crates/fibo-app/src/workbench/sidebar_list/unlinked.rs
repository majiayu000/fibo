//! 未关联的终端: Agents and programs in a tab here that no conversation is tied to, whether
//! Fibo cannot read it (Codex on the shared daemon) or none is kept (a Claude Code that
//! writes no record). They are not history, so they get a heading of their own, and their
//! rows take the columns of the rows around them.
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
    /// Another machine's: its index and the key its peek goes by.
    pub there: Option<(usize, String)>,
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

    /// Agents running in a tab of this workbench's machine that no evidence has tied to a
    /// conversation yet, where `keep` lists their terminal: listed rather than missing, so
    /// a CLI Fibo cannot read is never silent. A program that reports its own status
    /// (OSC 7501) is listed the same way, its dot saying what it reported.
    pub(in crate::workbench) fn unlinked_in(&self, keep: impl Fn(&str) -> bool) -> Vec<Unlinked> {
        let recognition = self.store.recognition();
        let mut rows: Vec<_> = (recognition.terminal_notes.keys())
            .chain(recognition.terminal_reports.keys())
            .chain(recognition.terminal_trust.keys())
            .chain(recognition.terminal_update.keys())
            .chain(recognition.terminal_hooks.keys())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter(|terminal| {
                self.current_agent(terminal).is_none()
                    && !self.workspace.terminal_quiet(terminal)
                    && keep(terminal)
            })
            .map(|terminal| {
                let (group, n) = crate::model::session_state::unlinked_view(
                    recognition,
                    &self.workspace,
                    terminal,
                )
                .expect("listed from notes, reports or trust prompts");
                Unlinked {
                    terminal: terminal.clone(),
                    note: n.note,
                    why: n.why,
                    group,
                    there: None,
                }
            })
            .collect();
        rows.sort_by(|a, b| a.terminal.cmp(&b.terminal));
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
        let v = crate::sync::lock(&remote.view);
        let w = view.read(cx);
        let mut rows = w.unlinked_in(|t| {
            (w.workspace.terminal_tab(t)).is_some_and(|tab| space.is_none_or(|s| tab.space == s))
        });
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

    /// The group under the column's lists, in the chosen preset's look.
    pub(in crate::workbench) fn unlinked_rows(
        &self,
        rows: Vec<Unlinked>,
        recent: bool,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let Some((title, count)) = heading_text(rows.len()) else {
            return vec![];
        };
        let here = self.in_front(cx);
        let remote = self.front_listed_route();
        let look = match (recent, self.sidebar.dense()) {
            (true, _) => Look::Flat,
            (false, true) => Look::Dense,
            (false, false) => Look::Standard,
        };
        let head = if recent {
            Self::flat_group(title, count)
        } else {
            self.heading(title.to_owned(), count, cx)
        };
        std::iter::once(head.into_any_element())
            .chain(rows.into_iter().filter_map(|row| {
                let Unlinked {
                    terminal,
                    note,
                    why,
                    group,
                    there,
                } = row;
                let key = there.as_ref().map_or(&terminal, |(_, key)| key);
                let focused = here.as_ref() == Some(key)
                    && there
                        .as_ref()
                        .map_or(remote.is_none(), |(i, _)| remote == Some(*i));
                let id = gpui::SharedString::from(match &there {
                    Some((index, _)) => format!("remote-unread-{index}-{terminal}"),
                    None => format!("unread-row-{terminal}"),
                });
                let host = match &there {
                    Some((i, _)) => Some(self.machine_host(*i)?),
                    None => None,
                };
                Some(
                    row_box(id, look, focused)
                        .child(self.row_mark(look, group, cx))
                        .child(row_text(look, note))
                        .when(recent && focused, |d| d.child(flat_selected_edge()))
                        .tooltip(move |_, cx| {
                            cx.new(|_| super::super::render::TextTip(why.clone().into()))
                                .into()
                        })
                        .map(|d| {
                            let host = host.clone();
                            let terminal = terminal.clone();
                            d.on_mouse_down(
                                gpui::MouseButton::Right,
                                cx.listener(
                                    move |this, event: &gpui::MouseDownEvent, window, cx| {
                                        cx.stop_propagation();
                                        this.unlinked_menu(
                                            host.as_deref(),
                                            &terminal,
                                            event.position,
                                            window,
                                            cx,
                                        );
                                    },
                                ),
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
            }))
            .collect()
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
