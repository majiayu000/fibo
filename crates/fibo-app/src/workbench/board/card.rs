//! One card on the board: a todo not yet started, or a session.
use super::super::board_drawer::SessionTarget;
use super::*;
use fibo_core::pr_status::PrStatus;

/// Needs and Stale cards spend their branch space on a status. A connected
/// workbench may also have a PR without any locally readable branch.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum RepoLabel<'a> {
    Branch(&'a str, Option<&'a PrStatus>),
    PullRequest(&'a PrStatus),
}

impl<'a> RepoLabel<'a> {
    fn for_card(column: Column, branch: Option<&'a str>, pr: Option<&'a PrStatus>) -> Option<Self> {
        match (column, branch) {
            (Column::Needs | Column::Stale, _) | (_, None) => pr.map(Self::PullRequest),
            (_, Some(branch)) => Some(Self::Branch(branch, pr)),
        }
    }

    pub(super) fn render(self, session: &str) -> gpui::Stateful<gpui::Div> {
        let id = gpui::SharedString::from(format!("card-branch-{session}"));
        let (label, pr) = match self {
            Self::Branch(branch, pr) => {
                let hue = branch_hue(branch).map_or(T::color(T::muted()), T::color);
                let text = branch.rsplit('/').next().unwrap_or(branch).to_owned();
                let label = name_pill(text, hue.opacity(0.4), Some(hue), T::color(T::body()));
                let Some(pr) = pr else {
                    return label.id(id);
                };
                // Let the name give up width before the check result.
                let (words, tone) = super::pr_status::pr_words(pr);
                (
                    label.overflow_hidden().child(
                        div()
                            .flex_shrink_0()
                            .text_color(tone.unwrap_or(T::color(T::muted())))
                            .child(words),
                    ),
                    pr,
                )
            }
            Self::PullRequest(pr) => {
                let (words, tone) = super::pr_status::pr_words(pr);
                let ink = tone.unwrap_or(T::color(T::secondary()));
                (pill(words, ink.opacity(0.4), None, ink), pr)
            }
        };
        let url = pr.url.clone();
        label.id(id).cursor_pointer().on_click(move |_, _, cx| {
            cx.stop_propagation();
            cx.open_url(&url);
        })
    }
}

/// A 200 pt card cannot fit the question's age, status, PR and turn count
/// on one line. The title can wrap while the PR stays readable and clickable.
pub(super) fn title_with_pr(title: String, pr: Option<gpui::Stateful<gpui::Div>>) -> gpui::Div {
    let Some(pr) = pr else {
        return card_title(title);
    };
    div()
        .flex()
        .items_start()
        .gap(px(T::S6))
        .child(card_title(title).flex_1().min_w_0())
        .child(pr)
}

impl Workbench {
    pub(in crate::workbench) fn todo_card(
        &self,
        task: &Task,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let id = task.id.clone();
        let (open, done, hover) = (id.clone(), id.clone(), id.clone());
        let sessions = self.task_sessions(&task.id);
        let needs = (sessions.iter())
            .filter(|s| self.workspace.needs_you(s, now()))
            .count();
        let lit = self.overview.hover_task.as_ref() == Some(&task.id);
        let space = self
            .workspace
            .spaces
            .iter()
            .find(|s| s.id == task.space)
            .map_or(t!("外部"), |s| s.name.as_str());
        card_frame(gpui::SharedString::from(format!("board-todo-{id}")))
            .when(lit, |d| d.border_color(T::color(T::link())))
            .on_hover(cx.listener(move |this, on: &bool, _, cx| this.hover_task(&hover, *on, cx)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.overview.drawer = None;
                this.go(Navigate::Task(open.clone()), cx);
            }))
            .on_drag(
                super::board_drawer::DraggedCard::todo(self, task),
                super::board_drawer::lift_card(cx.entity().downgrade()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S6))
                    .text_size(px(T::META))
                    .text_color(T::color(T::muted()))
                    // Who runs it, as on a session's card: the latest session's Agent once it
                    // has one, since that may not be the one it was written for.
                    .child(agent_mark(
                        sessions.last().map_or(task.agent, |s| s.runtime),
                        T::color(T::muted()),
                    ))
                    // Nothing runs it: where it stands is core's word (未开始, 有进展, 等你确认…).
                    .when(sessions.is_empty(), |d| {
                        let state = fibo_core::status::task_state(&self.workspace, task, now());
                        d.when(state == fibo_core::status::TaskState::Claimed, |d| {
                            d.text_color(T::color(T::link()))
                        })
                        .child(state.label())
                    })
                    // One thing on this row: what needs you if anything does, else how many run.
                    .when(!sessions.is_empty(), |d| {
                        d.child(div().min_w_0().truncate().when_else(
                            needs > 0,
                            |d| {
                                d.text_color(Status::Waiting.colors().1)
                                    .child(fibo_core::status::needs_you_count(needs))
                            },
                            |d| {
                                d.text_color(T::color(T::secondary()))
                                    .child(t!("{len} 个会话在做", len = sessions.len()))
                            },
                        ))
                    })
                    // Here, not beside 「开始」: a 200 pt card can't hold both on one row.
                    .when(sessions.is_empty() && !task.acceptance.is_empty(), |d| {
                        d.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(t!("· {len} 条验收", len = task.acceptance.len())),
                        )
                    })
                    .child(div().flex_1())
                    .when_some(
                        (self.workspace.task_logs.get(&task.id))
                            .and_then(|l| l.created)
                            // A started todo's first row has its sessions to say instead.
                            .filter(|_| sessions.is_empty()),
                        |d, at| d.child(short_ago(at, now())),
                    )
                    .child(
                        mesh(self.space_mesh(&task.space), AVATAR)
                            .flex_shrink_0()
                            .id(gpui::SharedString::from(format!("todo-space-{id}")))
                            .tooltip(super::diagnostics::tip(vec![space.to_owned()])),
                    ),
            )
            .child(card_title(task.title.clone()))
            .when_some(
                (self.workspace.task_logs.get(&task.id)).and_then(|l| l.notes.last()),
                |d, note| d.child(card_quote(note.text.clone())),
            )
            .children(self.due_start_line(&task.id, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S6))
                    .child(div().flex_1())
                    .child(
                        button(gpui::SharedString::from(format!("done-{id}")), t!("完成"))
                            .flex_shrink_0()
                            .h(px(PILL + 4.))
                            .px(px(T::S8))
                            .border_0()
                            .text_color(T::color(T::secondary()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.complete_todo(&done, cx)
                            })),
                    )
                    .child({
                        let started = !sessions.is_empty();
                        button(
                            gpui::SharedString::from(format!("start-{id}")),
                            if started {
                                t!("再开一个")
                            } else {
                                t!("开始 →")
                            },
                        )
                        .flex_shrink_0()
                        .h(px(PILL + 4.))
                        .px(px(T::S10))
                        .bg(T::color(T::button()))
                        .text_color(T::color(T::primary()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.ask_agent(id.clone(), started, cx)
                        }))
                    }),
            )
            .children(self.agent_picker(&task.id, cx).map(|picker| {
                // A click elsewhere is an answer too: not now.
                picker
                    .id("board-agent-picker")
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .on_mouse_up_out(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.tasks.picking = None;
                            cx.notify();
                        }),
                    )
            }))
    }
    pub(super) fn board_more(
        &self,
        id: &str,
        group: gpui::SharedString,
        remote: Option<(&SessionTarget, Column)>,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let menu_id = id.to_owned();
        let remote = remote.map(|(s, column)| (s.clone(), column));
        button(gpui::SharedString::from(format!("more-{id}")), "⋯")
            .h(px(AVATAR))
            .px(px(T::S4))
            .flex_shrink_0()
            .text_color(T::color(T::muted()))
            .invisible()
            .group_hover(group, |s| s.visible())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_card_menu(&menu_id, remote.as_ref().map(|(s, c)| (s, *c)), cx);
            }))
    }

    pub(super) fn board_menu(
        &self,
        id: &str,
        remote: Option<&SessionTarget>,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let opened = self.card_menu_for(id, remote)?;
        Some(
            gpui::deferred(
                self.session_actions(id, opened, cx)
                    .absolute()
                    .top(px(T::ROW + T::S6))
                    .right(px(T::S8))
                    .occlude(),
            )
            .priority(1)
            .into_any_element(),
        )
    }

    pub(in crate::workbench) fn board_card(
        &self,
        session: &AgentSession,
        column: Column,
        now: u64,
        animate: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let enter = session.clone();
        // 要你处理's cards say what they wait on: the status, its age and the question.
        let state = status_of(&self.workspace, session);
        let asks_you = (column == Column::Needs).then_some(state);
        let content = self.workspace.content.get(&session.id);
        let space_id = self
            .workspace
            .session_space(session)
            .unwrap_or(not_ui!("外部"));
        let space_name = self
            .workspace
            .spaces
            .iter()
            .find(|s| s.id == space_id)
            .map_or(t!("外部"), |s| s.name.as_str());
        // The id's tail: ids share prefixes (dates, `visual-`), their ends differ.
        let alnum: Vec<char> = session
            .cli_session_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        let short: String = alnum[alnum.len().saturating_sub(4)..]
            .iter()
            .collect::<String>()
            .to_uppercase();
        let running_since = (column == Column::Running && asks_you.is_none())
            .then(|| self.turn_started(session))
            .flatten();
        let when = match running_since {
            Some(at) => super::layout::turn_clock(now.saturating_sub(at)),
            None => short_ago(self.session_updated(session), now),
        };
        let branch = self.git_branch(&session.cwd, cx);
        let asks = content.map_or(0, |c| c.asks.len());
        let hover_group = gpui::SharedString::from(format!("board-card-{}", session.id));

        let status_pill = |g: Status| {
            let (dot, ink, _) = g.colors();
            pill(g.label(), dot.opacity(0.42), Some(dot), ink)
        };
        let pr = self.pr_status(session, cx);
        let repo = RepoLabel::for_card(column, branch.as_deref(), pr.as_deref());
        let mut left: Vec<gpui::AnyElement> = vec![];
        match (column, asks_you) {
            (_, Some(group)) => {
                let (dot, _, _) = group.colors();
                left.push(
                    wait_bars(now.saturating_sub(self.session_updated(session)), dot)
                        .into_any_element(),
                );
                left.push(status_pill(group).into_any_element());
            }
            (Column::Stale, None) => left.push(status_pill(Status::Stale).into_any_element()),
            (Column::Review, None) if state == Status::Paused => {
                left.push(status_pill(Status::Paused).into_any_element());
            }
            _ => {}
        }
        let standalone = match repo {
            Some(label @ RepoLabel::PullRequest(_)) => Some(label.render(&session.id)),
            Some(label) => {
                left.push(label.render(&session.id).into_any_element());
                None
            }
            None => None,
        };
        let title = self.session_title(session);
        let quote = card_quote_in(&self.workspace, session, column, asks_you.is_some(), &title);

        let lit = session.task.is_some() && self.overview.hover_task == session.task;
        card_frame(gpui::SharedString::from(format!("card-{}", session.id)))
            .when(lit, |d| d.border_color(T::color(T::link())))
            .when_some(session.task.clone(), |d, t| {
                d.on_hover(cx.listener(move |this, on: &bool, _, cx| this.hover_task(&t, *on, cx)))
            })
            .group(hover_group.clone())
            .map(|card| super::super::render::session_keys::session_control(card, &title, state))
            .tab_stop(false)
            .when(
                self.overview.keyboard_card.as_ref() == Some(&session.id),
                |card| card.track_focus(&self.overview.card_focus),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.overview.card_menu = None;
                this.overview.drawer = Some(enter.id.clone());
                cx.notify();
            }))
            .on_drag(
                super::board_drawer::DraggedCard::local(self, session, title.clone(), column),
                super::board_drawer::lift_card(cx.entity().downgrade()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S6))
                    .text_size(px(T::META))
                    .text_color(T::color(T::muted()))
                    .child(agent_mark(session.runtime, T::color(T::muted())))
                    .child(div().text_color(T::color(T::secondary())).child(short))
                    .child(
                        svg()
                            .path("icons/clock.svg")
                            .size(px(T::BOARD_CLOCK))
                            .text_color(T::color(T::muted())),
                    )
                    .child(when)
                    .child(div().flex_1())
                    .child(self.board_more(&session.id, hover_group, None, cx))
                    .child(
                        mesh(self.space_mesh(space_id), AVATAR)
                            .id(gpui::SharedString::from(format!("space-{}", session.id)))
                            .tooltip(super::diagnostics::tip(vec![space_name.to_owned()])),
                    ),
            )
            .child(title_with_pr(title.clone(), standalone))
            .when_some(quote, |d, q| d.child(session_quote(column, q)))
            .children(self.continue_row(&session.id, true, None, cx))
            .children(self.pass_on_row(&session.id, true, None, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(T::S6))
                    .children(left)
                    .child(div().flex_1())
                    .when_some(self.context_ring(session), |d, ring| d.child(ring))
                    .when(column == Column::Done, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(T::META))
                                .text_color(Status::Closed.colors().1)
                                .child(format!("✓ {}", Status::Closed.label())),
                        )
                    })
                    .when(asks > 0, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(T::S4))
                                .text_size(px(T::META))
                                .text_color(T::color(T::muted()))
                                .child(
                                    svg()
                                        .path("icons/turn.svg")
                                        .size(px(MARK))
                                        .text_color(T::color(T::muted())),
                                )
                                .child(asks.to_string()),
                        )
                    }),
            )
            .when(column == Column::Running && animate, |d| {
                d.children(self.sweep_probe(Status::Running.colors().0))
            })
            .children(self.board_menu(&session.id, None, cx))
            .when(self.overview.here.as_ref() == Some(&session.id), |d| {
                d.child(self.here_card(session, false, cx))
            })
    }
}

/// Keep the action when one is known. Only quote progress from this turn.
pub(super) fn running_quote(content: Option<&fibo_core::content::Content>, title: &str) -> String {
    content
        .and_then(|c| {
            c.doing_recorded()
                .map(|d| t!("正在{d}", d))
                .or_else(|| c.turn_progress())
        })
        .filter(|line| line != title.trim())
        .unwrap_or_else(|| t!("等待进度更新").into())
}

/// A question in Needs, a progress line in Running, no subtitle elsewhere.
pub(super) fn card_quote_in(
    w: &Workspace,
    session: &AgentSession,
    column: Column,
    asks_you: bool,
    title: &str,
) -> Option<String> {
    match (asks_you, column) {
        (true, _) => Some(super::super::sessions::session_line_in(w, session))
            .filter(|q| !q.trim().is_empty() && q.trim() != title.trim()),
        (false, Column::Running) => Some(running_quote(
            w.content.get(&session.id).map(|c| c.as_ref()),
            title,
        )),
        (false, _) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::pr_status::{Checks, PrState};

    #[test]
    fn every_session_column_keeps_the_pr_even_without_a_local_branch() {
        let pr = PrStatus {
            number: 47,
            url: "https://example.test/pull/47".into(),
            state: PrState::Open,
            checks: Checks {
                failed: 1,
                pending: 1,
                passed: 0,
            },
            failing: Vec::new(),
        };
        for column in [
            Column::Needs,
            Column::Stale,
            Column::Review,
            Column::Running,
            Column::Done,
        ] {
            let render = |branch, pr| RepoLabel::for_card(column, branch, pr);
            let standalone = Some(RepoLabel::PullRequest(&pr));
            assert_eq!(render(None, Some(&pr)), standalone);
            assert_eq!(render(None, None), None);
            if matches!(column, Column::Needs | Column::Stale) {
                assert_eq!(render(Some("fibo/task"), Some(&pr)), standalone);
                assert_eq!(render(Some("fibo/task"), None), None);
            } else {
                assert_eq!(
                    render(Some("fibo/task"), Some(&pr)),
                    Some(RepoLabel::Branch("fibo/task", Some(&pr)))
                );
                assert_eq!(
                    render(Some("fibo/task"), None),
                    Some(RepoLabel::Branch("fibo/task", None))
                );
            }
        }
    }
}
