//! Read the location, recorded edits and evidence on the task's own host.
use super::overview::quiet;
use super::*;
use fibo_core::{
    content::Source,
    protocol::SessionLocation,
    turn_diff::{LineKind, TurnChanges},
};

mod branch;

pub(super) struct Record {
    parent: String,
    session: String,
    source: Source,
    text: Option<Result<String, String>>,
}

pub(super) struct Handoff {
    session: String,
    revision_key: (u64, u64),
    location: Option<Result<SessionLocation, String>>,
    changes: Option<Result<TurnChanges, String>>,
    preview: Option<Preview>,
    branch: Option<branch::BranchReview>,
}

struct Preview {
    index: usize,
    text: Option<Result<String, String>>,
}

fn explanation(reply: std::io::Result<Reply>) -> String {
    match reply {
        Ok(Reply::Error(e)) => e,
        Err(e) => e.to_string(),
        _ => t!("执行端没有返回这项记录").to_owned(),
    }
}

impl Workbench {
    pub(super) fn handoff_view(&self, s: &AgentSession, cx: &Context<Self>) -> gpui::Div {
        let id = s.id.clone();
        let detail = self
            .overview
            .review_handoff
            .as_ref()
            .filter(|h| h.session == id && h.revision_key == self.handoff_turn(&id));
        let open = detail.is_some();
        div()
            .flex()
            .flex_col()
            .gap(px(T::S6))
            .child(
                div()
                    .flex()
                    .gap(px(T::S8))
                    .items_center()
                    .child(label(format!("{} · {}", self.host.name(), s.cwd)))
                    .child(
                        quiet(button(
                            "handoff",
                            if open {
                                t!("收起执行记录")
                            } else {
                                t!("执行位置和产物")
                            },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if open {
                                this.overview.review_handoff = None;
                            } else {
                                this.read_handoff(id.clone(), this.handoff_turn(&id), cx);
                            }
                            cx.notify();
                        })),
                    ),
            )
            .when(self.store.link_down(), |d| {
                d.child(label(t!("执行端已断线，以下为已读记录")))
            })
            .children(detail.map(|h| self.handoff_detail(h, cx)))
    }

    fn handoff_turn(&self, id: &str) -> (u64, u64) {
        self.workspace
            .content
            .get(id)
            .map_or((0, 0), |c| c.turn_key())
    }

    pub(super) fn read_handoff(
        &mut self,
        session: String,
        turn: (u64, u64),
        cx: &mut Context<Self>,
    ) {
        self.overview.review_handoff = Some(Handoff {
            session: session.clone(),
            revision_key: turn,
            location: None,
            changes: None,
            preview: None,
            branch: None,
        });
        let location = cx.background_spawn(self.store.send(Request::SessionLocation {
            session: session.clone(),
        }));
        let changes = cx.background_spawn(self.store.send(Request::TurnChanges {
            session: session.clone(),
        }));
        cx.spawn(async move |this, cx| {
            let location = match location.await {
                Ok(Reply::SessionLocation(value)) => Ok(value),
                other => Err(explanation(other)),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(open) = this.handoff_mut(&session, turn) {
                    open.location = Some(location);
                    cx.notify();
                }
            });
            let changes = match changes.await {
                Ok(Reply::TurnChanges(value)) => Ok(value),
                other => Err(explanation(other)),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(open) = this.handoff_mut(&session, turn) {
                    open.changes = Some(changes);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    #[cfg(feature = "visual-test")]
    pub(super) fn visual_handoff(&self) -> (bool, bool) {
        let Some(h) = self.overview.review_handoff.as_ref() else {
            return (false, false);
        };
        (
            matches!(&h.location, Some(Ok(location)) if location.repository.as_ref().is_some_and(|repo| repo.head.is_some())),
            matches!(&h.changes, Some(Ok(changes)) if changes.files.iter().any(|f| f.path.ends_with("keys.rs") && !f.lines.is_empty())),
        )
    }

    fn handoff_mut(&mut self, session: &str, turn: (u64, u64)) -> Option<&mut Handoff> {
        let h = self.overview.review_handoff.as_mut()?;
        (h.session == session && h.revision_key == turn).then_some(h)
    }

    fn handoff_detail(&self, h: &Handoff, cx: &Context<Self>) -> gpui::Div {
        let mut body = div().flex().flex_col().gap(px(T::S6)).pl(px(T::S12));
        body = body.child(match h.location.as_ref() {
            None => label(t!("正在查询执行端…")),
            Some(Err(e)) => label(t!("执行位置暂不可读：{e}", e)),
            Some(Ok(location)) => {
                let mut block = div().flex().flex_col().gap(px(T::S4));
                if let Some(repo) = &location.repository {
                    let place = if repo.linked_worktree {
                        t!("关联工作树")
                    } else {
                        t!("仓库工作区")
                    };
                    block = block.child(label(format!("{place} · {}", repo.root)));
                    if let Some(branch) = &repo.branch {
                        block = block.child(label(t!("当前分支 {branch}", branch)));
                    }
                    if let Some(head) = &repo.head {
                        block = block.child(label(t!("当前提交 {head}", head)));
                    }
                } else {
                    block = block.child(label(t!("无法确认此目录当前的 Git 位置")));
                }
                if let Some(commit) = &location.turn_commit {
                    block = block.child(label(t!("本轮记录的提交 {commit}", commit)));
                }
                let from = format!("{} · {}", self.host.name(), location.transcript);
                let copy = from.clone();
                block.child(
                    div()
                        .flex()
                        .gap(px(T::S8))
                        .items_center()
                        .child(label(from).flex_1().min_w_0().truncate())
                        .when(!location.transcript.is_empty(), |d| {
                            d.child(
                                quiet(button(
                                    "handoff-copy",
                                    self.copy_label("handoff-copy", t!("复制原文位置")),
                                ))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.copy_text("handoff-copy", copy.clone(), cx);
                                    },
                                )),
                            )
                        }),
                )
            }
        });
        if let Some(head) = h
            .location
            .as_ref()
            .and_then(|location| location.as_ref().ok()?.repository.as_ref()?.head.as_ref())
        {
            body = body.child(self.handoff_scope(h, head, cx));
        }
        if let Some(branch) = &h.branch {
            return body.child(self.handoff_branch(h, branch, cx));
        }
        match &h.changes {
            None => body.child(label(t!("正在读取本轮改动…"))),
            Some(Err(e)) => body.child(label(t!("本轮产物暂不可读：{e}", e))),
            Some(Ok(changes)) if changes.files.is_empty() => {
                body.child(label(t!("本轮没有文件产物记录")))
            }
            Some(Ok(changes)) => {
                let list = div()
                    .id("handoff-artifacts")
                    .max_h(px(T::REVIEW_ARTIFACTS_HEIGHT))
                    .overflow_y_scroll()
                    .children(changes.files.iter().enumerate().map(|(index, file)| {
                        let request = Request::TurnFile {
                            session: h.session.clone(),
                            log: changes.log,
                            path: file.path.clone(),
                            lines: file.lines.clone(),
                        };
                        let id = h.session.clone();
                        let turn = h.revision_key;
                        let name = format!("{}  +{} −{}", file.path, file.added, file.removed);
                        div().child(if file.lines.is_empty() {
                            label(name)
                        } else {
                            div().child(quiet(button(("handoff-file", index), name)).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.read_handoff_file(
                                        id.clone(),
                                        turn,
                                        index,
                                        request.clone(),
                                        cx,
                                    );
                                }),
                            ))
                        })
                    }));
                body.child(list).children(h.preview.as_ref().map(|p| {
                    let text = readable(p.text.as_ref());
                    div()
                        .id("handoff-preview")
                        .max_h(px(T::REVIEW_DIFF_HEIGHT))
                        .overflow_y_scroll()
                        .whitespace_normal()
                        .text_size(px(T::SMALL))
                        .child(text)
                }))
            }
        }
    }

    fn read_handoff_file(
        &mut self,
        session: String,
        turn: (u64, u64),
        index: usize,
        request: Request,
        cx: &mut Context<Self>,
    ) {
        let Some(h) = self.handoff_mut(&session, turn) else {
            return;
        };
        h.preview = Some(Preview { index, text: None });
        cx.notify();
        let read = cx.background_spawn(self.store.send(request));
        cx.spawn(async move |this, cx| {
            let text = match read.await {
                Ok(Reply::TurnFile(file)) => {
                    let mut lines: Vec<_> = file
                        .hunks
                        .iter()
                        .flat_map(|h| h.lines.iter())
                        .map(|line| {
                            let sign = match line.kind {
                                LineKind::Same => ' ',
                                LineKind::Removed => '-',
                                LineKind::Added => '+',
                            };
                            format!("{sign}{}", line.text)
                        })
                        .collect();
                    if file.cut {
                        lines.push(t!("其余改动未显示").to_owned());
                    }
                    Ok(lines.join("\n"))
                }
                other => Err(explanation(other)),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(preview) = this
                    .handoff_mut(&session, turn)
                    .and_then(|h| h.preview.as_mut())
                    .filter(|p| p.index == index)
                {
                    preview.text = Some(text);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn show_review_record(
        &mut self,
        session: String,
        source: Source,
        cx: &mut Context<Self>,
    ) {
        let request = Request::SessionRecord {
            session: session.clone(),
            source: source.clone(),
        };
        let Some(parent) = self
            .nav
            .task_detail
            .as_ref()
            .or_else(|| self.overview.cleanup.get(self.overview.cleanup_index))
        else {
            return;
        };
        self.overview.review_record = Some(Record {
            parent: parent.clone(),
            session: session.clone(),
            source: source.clone(),
            text: None,
        });
        let read = cx.background_spawn(self.store.send(request));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = match read.await {
                Ok(Reply::Text(text)) => Ok(text),
                other => Err(explanation(other)),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(open) = &mut this.overview.review_record
                    && open.session == session
                    && open.source == source
                {
                    open.text = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn raw_review_record(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        let open = self.overview.review_record.as_ref()?;
        let current = self
            .nav
            .task_detail
            .as_ref()
            .or_else(|| self.overview.cleanup.get(self.overview.cleanup_index))?;
        if &open.parent != current {
            return None;
        }
        let (source, text) = (&open.source, &open.text);
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(T::S6))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(T::S8))
                        .child(
                            label(format!("{} @ {}", source.path, source.offset))
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(quiet(button("review-close-raw", t!("收起原文"))).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.overview.review_record = None;
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .id("review-raw")
                        .max_h(px(T::REVIEW_RECORD_HEIGHT))
                        .overflow_y_scroll()
                        .text_size(px(T::SMALL))
                        .child(readable(text.as_ref())),
                ),
        )
    }
}

fn readable(text: Option<&Result<String, String>>) -> String {
    match text {
        None => t!("正在读取原消息…").to_owned(),
        Some(Err(e)) => t!("执行端原始记录暂不可读：{e}", e),
        Some(Ok(text)) => text.clone(),
    }
}
