//! 鸟瞰: every open session as grouped cards.
use super::*;

mod card;
mod groups;
mod history;
mod manager;

/// The closed-terminal page includes every closed conversation the sidebar can count.
/// On the regular list, the same scope applies to both its cards and the ended footer.
fn history_sessions_in(
    w: &Workspace,
    at: u64,
    closed_only: bool,
    keep: impl Fn(&AgentSession) -> bool,
) -> (Vec<&AgentSession>, Vec<&AgentSession>) {
    w.agent_sessions
        .iter()
        .map(|s| &**s)
        .filter(|s| sessions::session_hidden_in(w, s).is_none() && keep(s))
        .partition(|s| closed_only || s.outcome.needs_review(at))
}

/// The overview's filters and folds, the 「你在这里」 card and 逐个清理's queue.
pub(super) struct OverviewState {
    pub(super) since: u64,
    pub(super) filter_space: Option<SpaceFilter>,
    pub(super) changed_only: bool,
    /// Only this space's sessions whose terminal was closed, from the sidebar's 「已关闭」.
    pub(super) closed_only: bool,
    /// The todo whose card or sessions the pointer is on.
    pub(super) hover_task: Option<String>,
    /// The todo just written on the board, while it says so.
    pub(super) fresh_todo: Option<super::board::FreshTodo>,
    /// The press began outside the new-todo card: its release folds the card.
    pub(super) fold_on_release: bool,
    /// 鸟瞰 was showing on the last frame.
    pub(super) was_shown: bool,
    pub(super) here: Option<String>,
    /// The session whose 「你在这里」 card shows its secondary actions.
    pub(super) here_more: Option<ShownSession>,
    pub(super) show_stale: bool,
    pub(super) show_closed: bool,
    pub(super) cleanup: Vec<String>,
    pub(super) cleanup_index: usize,
    /// What each queued session became while this round of 逐个清理 ran, by session id.
    pub(super) cleanup_results: HashMap<String, Outcome>,
    /// The queue is 逐个验收: 要你处理's finished turns, not 逐个清理's leftovers.
    pub(super) cleanup_review: bool,
    pub(super) review_output: Option<super::review_output::ReviewOutput>,
    pub(super) review_changes: Option<super::layout::ReviewChanges>,
    #[cfg(feature = "visual-test")]
    pub(super) review_output_points: [Option<gpui::Point<gpui::Pixels>>; 5],
    /// What was left of 逐个验收 when 继续 opened one of them: 接着验收 picks up there.
    pub(super) review_rest: Vec<String>,
    pub(super) reply: super::review_reply::ReviewReply,
    pub(super) show_running: bool,
    pub(super) show_review: bool,
    /// The overview's scroll, so a group's pill can bring that group into view.
    pub(super) scroll: gpui::ScrollHandle,
    pub(super) columns: std::cell::RefCell<HashMap<super::board::Column, super::board::ColumnList>>,
    pub(super) show_hidden: bool,
    /// The board shows only this CLI's sessions and todos.
    pub(super) agent: Option<fibo_core::model::Agent>,
    /// The session whose detail drawer is open on the board.
    pub(super) drawer: Option<String>,
    /// 「让它修」: the text about to go to a session, over the board.
    pub(super) ci: super::ci_fix::CiFix,
    /// The column a dragged card hangs over, and the column it came from.
    pub(super) drop_over: Option<(super::board::Column, super::board::Column)>,
    /// The card picked up off the board, or flying after its drop.
    pub(super) lift: Option<super::board_drawer::Lift>,
    pub(super) lift_seq: u64,
    /// A column shaking after it refused a card.
    pub(super) shake: Option<(super::board::Column, u64)>,
    /// The last width a column was drawn at, for a lifted card's first frame.
    pub(super) column_width: Option<gpui::Pixels>,
    pub(super) spots: super::board_drawer::BoardSpots,
    pub(super) toast: Option<super::board_drawer::Toast>,
    pub(super) toast_seq: u64,
    pub(super) card_menu: Option<std::rc::Rc<sessions::CardMenu>>,
    /// Opened by coming back after a while, not by the user: titled 「欢迎回来」.
    pub(super) welcome: bool,
    /// Holds keyboard focus while the overview shows, so Esc returns to the panes.
    pub(super) focus: gpui::FocusHandle,
    /// One focus handle follows the keyboard selection across the virtualized board cards.
    pub(super) card_focus: gpui::FocusHandle,
    pub(super) keyboard_card: Option<String>,
    pub(super) column_scroll: gpui::ScrollHandle,
    pub(super) manager: manager::ManagerPage,
    /// Where the top bar's toggle was drawn, for native click evidence.
    #[cfg(feature = "visual-test")]
    pub(super) toggle_at: Option<gpui::Bounds<gpui::Pixels>>,
}
impl Workbench {
    /// The title row's 鸟瞰: into the board, or out of it when `on`. As another machine's
    /// main area, the window's board, which holds every machine's sessions.
    pub(super) fn toggle_overview(&mut self, on: bool, cx: &mut Context<Self>) {
        if on {
            self.leave_overview(cx);
        } else if self.hosts.embedded {
            cx.emit(super::hosts::HostEvent::Overview(false));
        } else {
            self.show_overview(cx);
        }
    }
    /// Swaps the panes for the overview in the same window: top bar, sidebar and tabs stay.
    pub(super) fn show_overview(&mut self, cx: &mut Context<Self>) {
        self.overview.manager.on = false;
        self.open_overview(cx);
    }
    /// The board, or 总管 when `overview.manager.on` says so.
    pub(super) fn open_overview(&mut self, cx: &mut Context<Self>) {
        // The manager and the board share one way back to the original workbench.
        if self.hosts.behind_board.is_none() {
            self.hosts.behind_board = self.hosts.showing.clone();
        }
        self.leave_host(cx);
        self.overview.closed_only = false;
        self.overview.welcome = false;
        self.go(Navigate::Board, cx);
        self.request(Request::Workspace, cx);
    }
    /// 逐个清理 over these sessions, in order.
    pub(super) fn start_cleanup(&mut self, queue: Vec<String>, cx: &mut Context<Self>) {
        self.overview.review_output = None;
        self.overview.review_changes = None;
        self.overview.cleanup = queue;
        self.overview.cleanup_index = cleanup::available_step(
            &self.workspace,
            &self.overview.cleanup,
            0..self.overview.cleanup.len(),
        )
        .unwrap_or(self.overview.cleanup.len());
        self.overview.cleanup_results.clear();
        self.overview.reply.replied.clear();
        self.overview.cleanup_review = false;
        self.overview.here = None;
        if self.overview.cleanup.is_empty() {
            cx.notify();
        } else {
            self.go(Navigate::Queue, cx);
        }
    }
    /// Notes where the toggle is drawn so native evidence can press the real button.
    #[cfg(feature = "visual-test")]
    pub(super) fn record_toggle(
        &self,
        button: gpui::Stateful<gpui::Div>,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let entity = cx.entity();
        button.relative().child(
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, _, cx| {
                    entity.update(cx, |this, _| this.overview.toggle_at = Some(bounds));
                },
            )
            .absolute()
            .size_full(),
        )
    }
    #[cfg(not(feature = "visual-test"))]
    pub(super) fn record_toggle(
        &self,
        button: gpui::Stateful<gpui::Div>,
        _: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        button
    }
    /// 鸟瞰's first page (the board, or 总管's steps in its place) is what is drawn, with no list,
    /// queue or todo's page over it.
    pub(super) fn board_on_top(&self) -> bool {
        self.nav.overview()
            && self.tasks.form.is_none()
            && self.overview.cleanup.is_empty()
            && self.nav.task_detail.is_none()
            && !self.overview.closed_only
            && !self.overview.show_closed
            && !self.overview.show_hidden
    }
    /// Back to the tab that was in view, its focused pane taking the keyboard again.
    pub(super) fn leave_overview(&mut self, cx: &mut Context<Self>) {
        if self.linked_manager() && self.manager_open() {
            cx.emit(hosts::HostEvent::Home);
            return;
        }
        if self.hosts.embedded && (self.overview.show_closed || self.nav.drawer_over_board) {
            self.overview.show_closed = false;
            self.overview.drawer = None;
            self.overview.here = None;
            self.go(Navigate::BackToBoard, cx);
            return;
        }
        let from = self.hosts.behind_board.take();
        self.go(Navigate::Leave, cx);
        if let Some(host) = from {
            self.draw_host(host, cx);
            self.restore_shown_focus(cx);
        }
    }
    pub(super) fn overview_view(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        // A todo opened from its card stays in 鸟瞰; Esc is back on the board.
        if let Some(task) = (self.nav.task_detail.as_ref())
            .and_then(|id| self.workspace.tasks.iter().find(|t| &t.id == id))
        {
            return self.task_detail_view(task, cx);
        }
        // The board is 鸟瞰; the list stays for closed terminals and the ended or hidden.
        if !self.overview.closed_only && !self.overview.show_closed && !self.overview.show_hidden {
            return self.board_view(window, cx);
        }
        let at_now = now();
        let closed_only = self.overview.closed_only;
        let (listed, ended) = history_sessions_in(&self.workspace, at_now, closed_only, |s| {
            self.matches_filter(s)
                && (closed_only || self.overview.agent.is_none_or(|a| s.runtime == a))
        });
        let remote_space = self
            .overview
            .filter_space
            .as_ref()
            .is_some_and(|f| f.host.is_some());
        // Search sits in the top bar and the way back is the same 「鸟瞰全部」 toggle, the
        // tab strip or Esc, so the header keeps only what this page is.
        let header = div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap(px(T::S16))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(T::S4))
                    .child(
                        div()
                            .text_size(px(T::TITLE))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(T::color(T::primary()))
                            .child(if closed_only {
                                t!("已关闭的会话")
                            } else if self.overview.welcome {
                                t!("欢迎回来")
                            } else {
                                t!("鸟瞰全部")
                            }),
                    )
                    .child(label(if closed_only {
                        let quiet = listed
                            .iter()
                            .filter(|s| fibo_core::status::of(&self.workspace, s, at_now) == Status::Stale)
                            .count();
                        let stale = if quiet > 0 {
                            t!(
                                " · 其中 {quiet} 个{state}，左栏不再计数",
                                quiet,
                                state = Status::Stale.label()
                            )
                        } else {
                            String::new()
                        };
                        t!(
                            "{len} 个 · 终端已关，对话还在，点卡片在新画面里接着聊{stale} · Esc 回到工作区",
                            len = listed.len(),
                            stale
                        )
                    } else if remote_space {
                        super::board::history_title().to_owned()
                    } else {
                        super::board::heading::list_words(&self.workspace, &listed, at_now)
                    })),
            )
            .child(div().flex_1())
            .child(self.navigation_filters(cx));
        let mut before: Vec<gpui::AnyElement> = vec![header.into_any_element()];
        // Closed ones pile up: walk them one at a time instead of card menus.
        let queue: Vec<_> = if closed_only {
            listed
                .iter()
                .filter(|s| fibo_core::status::can_cleanup_session(&self.workspace, s, at_now))
                .map(|s| s.id.clone())
                .collect()
        } else {
            Vec::new()
        };
        if !queue.is_empty() {
            before.push(
                div()
                    .flex()
                    .child(solid(button("cleanup-closed", t!("逐个清理 →"))).on_click(
                        cx.listener(move |this, _, _, cx| this.start_cleanup(queue.clone(), cx)),
                    ))
                    .into_any_element(),
            );
        }
        if let Some(error) = self.error.clone() {
            before.push(
                div()
                    .text_color(Tone::Danger.ink())
                    .child(error)
                    .into_any_element(),
            );
        }
        // The sidebar stays beside the overview.
        let available = f32::from(window.viewport_size().width) - T::SIDEBAR - T::OVERVIEW_X * 2.;
        let card_width = |min: f32| {
            let columns = ((available + T::S10) / (min + T::S10)).floor().max(1.);
            ((available - T::S10 * (columns - 1.)) / columns).floor()
        };
        let mut middle: Vec<gpui::AnyElement> = vec![];
        if !closed_only && !remote_space {
            middle.push(
                self.todo_section(card_width(T::TODO_CARD_MIN), cx)
                    .into_any_element(),
            );
        }
        let grouped: Vec<(Status, Vec<&AgentSession>)> = SECTIONS
            .into_iter()
            .map(|g| {
                (
                    g,
                    listed
                        .iter()
                        .copied()
                        .filter(|s| status_of(&self.workspace, s) == g)
                        .collect(),
                )
            })
            .collect();
        // Empty groups get no section: their pill above already reads 0.
        let shown: Vec<_> = grouped.iter().filter(|(_, s)| !s.is_empty()).collect();
        let first_group = before.len() + 1 + middle.len();
        let place: Vec<(Status, usize)> = shown
            .iter()
            .enumerate()
            .map(|(i, (g, _))| (*g, first_group + i))
            .collect();
        let width = card_width(T::CARD_MIN);
        let sections: Vec<gpui::AnyElement> = shown
            .iter()
            .map(|(group, sessions)| {
                self.group_section(*group, sessions, width, at_now, cx)
                    .into_any_element()
            })
            .collect();
        let dist = self.distribution(&grouped, &place, cx);
        let mut view = div()
            .id("overview-scroll")
            .track_scroll(&self.overview.scroll)
            .size_full()
            .overflow_y_scroll()
            .font_features(super::diagnostics::tabular())
            .flex()
            .flex_col()
            .gap(px(T::S20))
            .px(px(T::OVERVIEW_X))
            .py(px(T::S20))
            .children(before)
            .when(!remote_space, |d| d.child(dist))
            .children(middle)
            .children(sections);
        if closed_only {
            return view.when(listed.is_empty(), |d| {
                d.child(label(t!(
                    "这里没有关掉的会话。关掉画面后，它的对话会留在这里，随时能接着聊。"
                )))
            });
        }
        let mut groups = vec![history::History {
            owner: self,
            remote: None,
            ended,
        }];
        groups.extend(self.remote_history(at_now, cx));
        let (mut completed, mut abandoned, mut deferred) = (0, 0, 0);
        for session in groups.iter().flat_map(|group| &group.ended) {
            match session.outcome {
                Outcome::Completed => completed += 1,
                Outcome::Abandoned => abandoned += 1,
                _ => deferred += 1,
            }
        }
        view = view.child(
            div()
                .border_t(px(T::BORDER_WIDTH))
                .border_color(T::color(T::border()))
                .pt(px(T::S16))
                .child(
                    button(
                        "closed-toggle",
                        t!(
                            "{later} {deferred} · 已完成 {completed} · 已放弃 {abandoned} · {toggle}",
                            later = Status::Deferred.label(),
                            deferred,
                            completed,
                            abandoned,
                            toggle = if self.overview.show_closed {
                                t!("收起")
                            } else {
                                t!("展开")
                            }
                        ),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.overview.show_closed = !this.overview.show_closed;
                        cx.notify();
                    })),
                ),
        );
        if self.overview.show_closed {
            view = self.ended_rows(view, groups, first_group + shown.len() + 1, cx);
        }
        if remote_space {
            return view;
        }
        let hidden: Vec<_> = self
            .workspace
            .agent_sessions
            .iter()
            .filter(|s| sessions::automation_hidden_in(&self.workspace, s).is_some())
            .collect();
        view = view.child(
            button(
                "toggle-hidden",
                t!(
                    "已隐藏 {len} 个自动化会话 · {toggle}",
                    len = hidden.len(),
                    toggle = if self.overview.show_hidden {
                        t!("收起")
                    } else {
                        t!("展开查看")
                    }
                ),
            )
            .border_0()
            .justify_start()
            .text_color(T::color(T::secondary()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.overview.show_hidden = !this.overview.show_hidden;
                cx.notify();
            })),
        );
        if self.overview.show_hidden {
            for s in hidden {
                let sid = s.id.clone();
                view = view.child(
                    div()
                        .p(px(T::S8))
                        .border_b(px(T::BORDER_WIDTH))
                        .border_color(T::color(T::border()))
                        .child(
                            button(
                                gpui::SharedString::from(format!("hidden-{}", s.id)),
                                self.session_title(s),
                            )
                            .border_0()
                            .justify_start()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.overview.here = Some(sid.clone());
                                    cx.notify();
                                },
                            )),
                        )
                        .child(label(format!(
                            "{} · {} · {} · {}",
                            self.session_hidden(s).unwrap_or(""),
                            self.host.agent_executable(s.runtime),
                            s.cli_session_id,
                            s.cwd
                        )))
                        .when(self.overview.here.as_ref() == Some(&s.id), |d| {
                            d.child(self.here_card(s, false, cx))
                        }),
                );
            }
        }
        view
    }
}

/// The one solid control of a view.
pub(super) fn solid(b: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    b.bg(T::color(T::accent()))
        .text_color(T::color(T::on_accent()))
        .font_weight(gpui::FontWeight::SEMIBOLD)
}
/// An ordinary button: a quiet fill, no outline.
pub(super) fn quiet(b: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    b.bg(T::color(T::button()))
        .text_color(T::color(T::primary()))
}
/// A section's title line: status dot, name, count, a note and actions at the right.
fn section_head(
    group: Option<Status>,
    title: &str,
    count: usize,
    note: Option<&str>,
    right: Vec<gpui::AnyElement>,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(T::S8))
        .when_some(group, |d, g| d.child(dot(g)))
        .child(
            div()
                .text_size(px(T::CARD_TITLE))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(group.map_or(T::color(T::primary()), |g| g.colors().1))
                .child(title.to_owned()),
        )
        .child(
            div()
                .text_color(T::color(T::muted()))
                .child(count.to_string()),
        )
        .when_some(note, |d, note| {
            d.child(label(note.to_owned()).text_color(T::color(T::muted())))
        })
        .child(div().flex_1())
        .child(div().flex().gap(px(T::S6)).children(right))
}
/// The row a folded group shows instead of its cards.
fn folded_row(content: Vec<gpui::AnyElement>, right: Vec<gpui::AnyElement>) -> gpui::Div {
    div()
        .h(px(T::FOLDED_ROW))
        .px(px(T::S14))
        .flex()
        .items_center()
        .gap(px(T::S10))
        .rounded(px(T::CARD_RADIUS))
        .border(px(T::BORDER_WIDTH))
        .border_color(T::color(T::border()))
        .children(content)
        .child(div().flex_1())
        .child(div().flex().gap(px(T::S6)).children(right))
}

#[cfg(test)]
mod history_tests {
    use super::*;

    #[test]
    fn history_links_keep_the_same_closed_sessions_after_the_sidebar_limit() {
        let mut w = fibo_core::sample::every_state();
        let session = w
            .agent_sessions
            .iter()
            .find(|s| s.id == "running")
            .unwrap()
            .clone();
        let content = w.content["running"].clone();
        let now = now();
        w.tabs.retain(|tab| tab.id != "tab-running");
        let resumed = HashMap::new();

        // A host can hand over the PTY without a tab. Both lists still know it is live.
        assert!(w.terminal_tab("pty-running").is_none());
        assert!(sessions::session_open_in(&w, &resumed, &session));
        assert!(!sessions::session_closed_in(&w, &resumed, &session));
        let mut interrupted = w.clone();
        interrupted
            .terminals
            .iter_mut()
            .find(|t| t.id == "pty-running")
            .unwrap()
            .state = ProcessState::Interrupted;
        assert!(sessions::session_closed_in(
            &interrupted,
            &resumed,
            &session
        ));

        let cap = super::super::sidebar_wasm::CLOSED_SHOWN;
        let mut expected = Vec::new();
        for n in 0..cap + 2 {
            let mut cleared = session.clone();
            cleared.id = format!("older-{n}");
            cleared.current = false;
            cleared.outcome = if n == 0 {
                Outcome::Completed
            } else {
                Outcome::Open
            };
            expected.push(cleared.id.clone());
            w.content.insert(cleared.id.clone(), content.clone());
            w.agent_sessions.push(cleared);
        }
        let (closed, footer) = history_sessions_in(&w, now, true, |s| {
            sessions::session_closed_in(&w, &resumed, s)
        });
        assert!(
            footer.is_empty(),
            "closed conversations are shown on the page itself"
        );
        assert!(expected.iter().all(|id| closed.iter().any(|s| &s.id == id)));
        assert!(!closed.iter().any(|s| s.id == session.id));
        let completed = closed.iter().find(|s| s.id == "older-0").unwrap();
        assert!(!fibo_core::status::can_cleanup_session(&w, completed, now));
    }

    #[test]
    fn ended_history_scope_matches_the_cards_and_the_all_spaces_switch() {
        let mut w = fibo_core::sample::every_state();
        let template = w
            .agent_sessions
            .iter()
            .find(|s| s.id == "review")
            .unwrap()
            .clone();
        let content = w.content["review"].clone();
        let at = now();
        w.agent_sessions.clear();
        w.spaces.push(Space {
            id: "other".into(),
            name: "Other".into(),
            cwd: "/other".into(),
        });
        let deferred = Outcome::Deferred {
            until: at + 3600,
            reason: "later".into(),
        };
        for (sid, cwd, outcome) in [
            ("this-done", "/project", Outcome::Completed),
            ("this-abandoned", "/project", Outcome::Abandoned),
            ("this-later", "/project", deferred.clone()),
            ("other-done", "/other", Outcome::Completed),
            ("other-abandoned", "/other", Outcome::Abandoned),
            ("other-later", "/other", deferred),
            ("other-open", "/other", Outcome::Open),
        ] {
            let mut s = template.clone();
            s.id = sid.into();
            s.cwd = cwd.into();
            s.current = false;
            s.terminal = None;
            s.task = None;
            s.outcome = outcome;
            w.content.insert(sid.into(), content.clone());
            w.agent_sessions.push(s);
        }
        let scoped = |space| {
            history_sessions_in(&w, at, false, |s| {
                super::super::filters::matches_session_scope(&w, s, space, None)
            })
        };
        let here = SpaceFilter::local("space".into());
        let there = SpaceFilter {
            host: Some("far".into()),
            id: here.id.clone(),
        };
        let (open, ended) = scoped(Some(&there));
        assert!(
            open.is_empty() && ended.is_empty(),
            "a remote id matched local history"
        );
        let (open, ended) = scoped(Some(&here));
        assert!(open.is_empty());
        assert_eq!(
            ended.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["this-done", "this-abandoned", "this-later"],
        );
        let (open, ended) = scoped(None);
        assert_eq!(open[0].id, "other-open");
        assert_eq!(ended.len(), 6);
    }

    #[test]
    fn expired_deferred_sessions_do_not_count_as_deferred() {
        let mut w = fibo_core::sample::every_state();
        let now = 1_000_000;
        for s in &mut w.agent_sessions {
            if matches!(s.outcome, Outcome::Deferred { .. }) {
                s.outcome = Outcome::Open;
            }
        }
        let target = w
            .agent_sessions
            .iter_mut()
            .find(|s| s.id == "review")
            .unwrap();
        target.outcome = Outcome::Deferred {
            until: now + 3600,
            reason: String::new(),
        };
        assert!(
            history_sessions_in(&w, now, false, |_| true)
                .1
                .iter()
                .any(|s| s.id == "review")
        );
        let target = w
            .agent_sessions
            .iter_mut()
            .find(|s| s.id == "review")
            .unwrap();
        target.outcome = Outcome::Deferred {
            until: now,
            reason: String::new(),
        };
        assert!(
            !history_sessions_in(&w, now, false, |_| true)
                .1
                .iter()
                .any(|s| s.id == "review")
        );
        let target = w
            .agent_sessions
            .iter_mut()
            .find(|s| s.id == "review")
            .unwrap();
        target.outcome = Outcome::Deferred {
            until: now - 1,
            reason: String::new(),
        };
        assert!(
            !history_sessions_in(&w, now, false, |_| true)
                .1
                .iter()
                .any(|s| s.id == "review")
        );
    }
}
