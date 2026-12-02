//! Sources and checks shown before the user marks a queued turn done.
use super::overview::quiet;
use super::*;
use fibo_core::content::{Content, Evidence, Subagent};
use std::path::PathBuf;

pub(super) struct ReviewChild {
    parent: String,
    external: String,
    session: String,
    implementation: Option<String>,
}

impl Workbench {
    /// Recorded facts for the one turn on display. The review decision stays with the user.
    pub(super) fn review_evidence(&self, s: &AgentSession, cx: &Context<Self>) -> gpui::Div {
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(T::S8))
            .border_t(px(T::BORDER_WIDTH))
            .border_color(T::color(T::chip()))
            .pt(px(T::S12));
        let content = self.workspace.content.get(&s.id);
        let task = s
            .task
            .as_ref()
            .and_then(|id| self.workspace.tasks.iter().find(|t| &t.id == id));
        if let Some(task) = task.filter(|t| !t.acceptance.is_empty()) {
            section = section.child(label(t!(
                "验收条件有凭据 {proven}/{total}",
                proven = task.proven(),
                total = task.acceptance.len()
            )));
            for (i, criterion) in task.acceptance.iter().enumerate() {
                section = section.child(self.review_criterion(i, criterion, cx));
            }
        }
        let mut tests = content.into_iter().flat_map(|c| c.turn_tests()).peekable();
        if tests.peek().is_none() {
            section = section.child(label(t!("本轮未记录测试")));
        } else {
            for (i, record) in tests.enumerate() {
                section = section.child(self.review_record(("review-test", i), &s.id, record, cx));
            }
        }
        if let Some(c) = content.filter(|c| !c.subagents.is_empty()) {
            section = section.child(label(t!("子代理")));
            for (i, child) in c.subagents.iter().enumerate() {
                section = section.child(self.review_child(s, i, child, cx));
            }
        }
        let terminal = live_terminal(&self.workspace, s)
            .filter(|t| self.workspace.terminal_tab(&t.id).is_some());
        let mut links = div().flex().flex_wrap().gap(px(T::S8));
        if let Some((terminal, files)) = terminal
            .zip(content.map(|c| c.turn_file_count()))
            .filter(|(_, n)| *n > 0)
        {
            let (terminal, session) = (terminal.id.clone(), s.id.clone());
            links = links.child(quiet(
                button("review-changes", t!("看本轮改动 · {files} 个文件", files)).on_click(
                    cx.listener(move |this, _, window, cx| {
                        let Some(current) = this
                            .pane_session(&terminal)
                            .filter(|s| s.id == session)
                            .cloned()
                        else {
                            return;
                        };
                        if this.session_reviewable(&current)
                            && this.focus_terminal(&terminal, window, cx)
                            && !this.changes_shown(&terminal)
                        {
                            this.toggle_changes(&terminal, &current, window, cx);
                        }
                    }),
                ),
            ));
        }
        let log = PathBuf::from(&s.transcript);
        if log.is_absolute() && !self.host.attached() {
            links = links.child(quiet(self.review_source("review-log", log, cx)));
        }
        section.child(links).children(self.raw_review_record(cx))
    }

    fn review_criterion(
        &self,
        index: usize,
        criterion: &AcceptanceCriterion,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let (proof, attempt) = latest_records(criterion);
        let state = if proof.is_some() {
            t!("有可核对的凭据")
        } else {
            t!("尚未取得凭据")
        };
        div()
            .flex()
            .flex_col()
            .gap(px(T::S4))
            .pl(px(T::S12))
            .border_l(px(T::BORDER_WIDTH))
            .border_color(T::color(T::chip()))
            .child(
                div()
                    .text_color(T::color(T::primary()))
                    .child(criterion.description.clone()),
            )
            .child(label(state))
            .children(
                proof.map(|r| {
                    self.review_record(("review-proof", index), &r.session, &r.record, cx)
                }),
            )
            .children(
                attempt.map(|r| {
                    self.review_record(("review-attempt", index), &r.session, &r.record, cx)
                }),
            )
    }

    fn review_record(
        &self,
        id: (&'static str, usize),
        session: &str,
        record: &Evidence,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let result = match record.exit_code {
            Some(0) => t!("退出码 0").to_owned(),
            Some(code) => t!("失败（退出码 {code}）", code),
            None => t!("未记录退出码").to_owned(),
        };
        let source = record.source.clone();
        let session = session.to_owned();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(T::S8))
            .child(
                label(format!(
                    "{} · {}",
                    result,
                    fibo_core::content::short(&record.summary, 160)
                ))
                .when(record.exit_code.is_some_and(|code| code != 0), |d| {
                    d.text_color(Tone::Danger.ink())
                }),
            )
            .when(
                PathBuf::from(&source.path).is_absolute() && source.inode != 0,
                |d| {
                    d.child(quiet(button(id, t!("看原文 ↗"))).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.show_review_record(session.clone(), source.clone(), cx);
                        },
                    )))
                },
            )
    }

    fn review_source(
        &self,
        id: impl Into<gpui::ElementId>,
        path: PathBuf,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        button(id, t!("看原文 ↗")).on_click(cx.listener(move |this, _, _, cx| {
            if let Err(e) = fibo_platform::desktop::open_as_text(&path) {
                this.error = Some(t!("无法打开会话原文：{e}", e));
                cx.notify();
            }
        }))
    }

    fn review_child(
        &self,
        parent: &AgentSession,
        index: usize,
        child: &Subagent,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let state = if child.running() {
            Status::Running.label()
        } else if child.stopped {
            t!("已停")
        } else {
            t!("已结束")
        };
        let (session, id) = (parent.id.clone(), child.id.clone());
        let selected = self.review_child_content(&session, &id);
        let caption = if selected.is_some() {
            t!("收起子任务记录")
        } else {
            t!("查看子任务记录")
        };
        let row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(T::S8))
            .child(label(format!("{state} · {}", child.name)))
            .when(!id.is_empty(), |d| {
                let expanded = selected.is_some();
                d.child(quiet(button(("review-child", index), caption).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if expanded {
                            this.overview.review_child = None;
                        } else if let Some(child) = child_session(&this.workspace, &session, &id) {
                            this.overview.review_child = Some(ReviewChild {
                                parent: session.clone(),
                                external: id.clone(),
                                session: child.id.clone(),
                                implementation: None,
                            });
                            this.read_implementation_commit(&session, &id, cx);
                        } else {
                            this.error = Some(t!("这个子任务没有可打开的会话记录").to_owned());
                        }
                        cx.notify();
                    }),
                )))
            });
        div()
            .flex()
            .flex_col()
            .gap(px(T::S4))
            .child(row)
            .children(selected.map(|c| self.review_child_result(parent, child, c, cx)))
    }

    fn read_implementation_commit(&mut self, parent: &str, external: &str, cx: &mut Context<Self>) {
        let parent = parent.to_owned();
        let external = external.to_owned();
        let read = cx.background_spawn(self.store.send(Request::SessionLocation {
            session: parent.clone(),
        }));
        cx.spawn(async move |this, cx| {
            let Ok(Reply::SessionLocation(location)) = read.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(open) = &mut this.overview.review_child
                    && open.parent == parent
                    && open.external == external
                {
                    open.implementation = location.turn_commit;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn review_child_content(&self, parent: &str, id: &str) -> Option<&Content> {
        let open = self.overview.review_child.as_ref()?;
        (open.parent == parent && open.external == id)
            .then(|| {
                self.workspace
                    .content
                    .get(&open.session)
                    .map(|c| c.as_ref())
            })
            .flatten()
    }

    #[cfg(feature = "visual-test")]
    pub(super) fn visual_review_child(&self, parent: &str) -> Option<(&str, &str)> {
        let open = self.overview.review_child.as_ref()?;
        let c = self.review_child_content(parent, &open.external)?;
        Some((&open.external, &c.last_reply))
    }

    fn review_child_result(
        &self,
        parent: &AgentSession,
        child: &Subagent,
        c: &Content,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let reply = if c.last_reply.is_empty() {
            t!("没有留下回复").to_owned()
        } else {
            fibo_core::content::short(&c.last_reply, 1600)
        };
        let session = self
            .overview
            .review_child
            .as_ref()
            .map(|c| c.session.clone())
            .unwrap_or_default();
        let implementation = self
            .overview
            .review_child
            .as_ref()
            .and_then(|child| child.implementation.as_deref());
        let (parent, child) = (parent.id.clone(), child.id.clone());
        div()
            .flex()
            .flex_col()
            .gap(px(T::S4))
            .pl(px(T::S12))
            .border_l(px(T::BORDER_WIDTH))
            .border_color(T::color(T::chip()))
            .child(div().text_color(T::color(T::primary())).child(reply))
            .children(c.turn_tests().enumerate().map(|(i, record)| {
                let mut row = self.review_record(("review-child-test", i), &session, record, cx);
                if let Some(commit) = record.verified_commit() {
                    let note = match implementation {
                        Some(main) if main == commit => t!("与实现记录为同一提交"),
                        Some(_) => t!("复核提交与实现记录不同"),
                        None => t!("实现提交尚未确认"),
                    };
                    row = row.child(label(note));
                }
                row
            }))
            .when(!self.host.attached(), |d| {
                d.child(quiet(
                    button("review-child-source", t!("看原文 ↗")).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let Some(path) = child_session(&this.workspace, &parent, &child)
                                .map(|s| PathBuf::from(&s.transcript))
                                .filter(|p| p.is_absolute())
                            else {
                                this.error = Some(t!("这个子任务没有可打开的会话记录").to_owned());
                                cx.notify();
                                return;
                            };
                            if let Err(e) = fibo_platform::desktop::open_as_text(&path) {
                                this.error = Some(t!("无法打开会话原文：{e}", e));
                                cx.notify();
                            }
                        },
                    )),
                ))
            })
    }
}

/// A failed latest check can coexist with an older receipt. Keep both in view.
fn latest_records(
    criterion: &AcceptanceCriterion,
) -> (Option<&CriterionEvidence>, Option<&CriterionEvidence>) {
    let records = || criterion.evidence.iter();
    (
        records()
            .filter(|r| r.record.proves())
            .max_by_key(|r| r.record.at),
        records()
            .filter(|r| !r.record.proves())
            .max_by_key(|r| r.record.at),
    )
}

/// A child ID is scoped to the CLI and its parent. A missing or ambiguous link cannot open
/// another task. Read on click so a redraw never scans all sessions for every child.
fn child_session<'a>(w: &'a Workspace, parent: &str, id: &str) -> Option<&'a AgentSession> {
    let parent = w.agent_sessions.iter().find(|s| s.id == parent)?;
    let mut found = w.agent_sessions.iter().filter(|s| {
        s.id != parent.id
            && s.runtime == parent.runtime
            && s.cli_session_id == id
            && w.content
                .get(&s.id)
                .is_some_and(|c| c.parent == parent.cli_session_id)
    });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, cli: &str, runtime: Agent) -> AgentSession {
        AgentSession {
            id: id.into(),
            cli_session_id: cli.into(),
            runtime,
            terminal: None,
            current: false,
            task: None,
            outcome: Outcome::Open,
            updated: 0,
            cwd: String::new(),
            transcript: String::new(),
            name: String::new(),
            binding: None,
        }
    }

    #[test]
    fn child_opening_uses_the_parent_and_cli_and_declines_ambiguous_records() {
        let mut w = Workspace::default();
        w.agent_sessions.extend([
            session("parent", "cli-parent", Agent::Codex),
            session("unrelated", "child", Agent::Codex),
            session("different_cli", "child", Agent::Claude),
            session("mine", "child", Agent::Codex),
        ]);
        let card = |parent: &str| {
            std::sync::Arc::new(fibo_core::content::Content {
                parent: parent.into(),
                ..Default::default()
            })
        };
        w.content.insert("unrelated".into(), card("other-parent"));
        w.content.insert("different_cli".into(), card("cli-parent"));
        w.content.insert("mine".into(), card("cli-parent"));
        assert_eq!(
            child_session(&w, "parent", "child").map(|s| s.id.as_str()),
            Some("mine")
        );
        assert!(child_session(&w, "parent", "unknown").is_none());

        w.content.insert("unrelated".into(), card("cli-parent"));
        assert!(child_session(&w, "parent", "child").is_none());
    }

    #[test]
    fn newer_failure_does_not_hide_older_proof_or_borrow_another_criterion() {
        let receipt = |at, code| CriterionEvidence {
            session: "fixture".into(),
            record: Evidence {
                kind: "test".into(),
                summary: "cargo test".into(),
                exit_code: Some(code),
                at,
                source: Default::default(),
            },
        };
        let mut criterion = AcceptanceCriterion {
            id: "check".into(),
            description: "fixture".into(),
            evidence: vec![
                receipt(5, 101),
                receipt(9, 101),
                receipt(3, 0),
                receipt(6, 0),
            ],
        };
        let (proof, attempt) = latest_records(&criterion);
        assert_eq!(proof.map(|e| e.record.at), Some(6));
        assert_eq!(attempt.map(|e| e.record.at), Some(9));
        criterion.evidence.clear();
        assert_eq!(latest_records(&criterion), (None, None));
    }
}
