//! An explicit, read-only comparison of the session's committed trees.
use super::*;
use crate::ui::field::{Field, FieldEvent};

pub(super) struct BranchReview {
    base: Entity<Field>,
    head: String,
    state: Read,
}

enum Read {
    Idle,
    Loading,
    Done(Result<fibo_core::protocol::SessionBranchChanges, String>),
}

impl Workbench {
    pub(super) fn handoff_scope(
        &self,
        handoff: &Handoff,
        head: &str,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let branches = handoff.branch.is_some();
        let session = handoff.session.clone();
        let turn = handoff.revision_key;
        let head = head.to_owned();
        div()
            .flex()
            .gap(px(T::S8))
            .items_center()
            .child(label(if branches {
                t!("分支改动（已提交）")
            } else {
                t!("本轮改动")
            }))
            .child(
                quiet(button(
                    "handoff-scope",
                    if branches {
                        t!("查看本轮改动")
                    } else {
                        t!("比较分支改动")
                    },
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if branches {
                        if let Some(h) = this.handoff_mut(&session, turn) {
                            h.branch = None;
                        }
                        cx.notify();
                    } else {
                        this.open_handoff_branch(&session, turn, &head, cx);
                    }
                })),
            )
    }

    fn open_handoff_branch(
        &mut self,
        session: &str,
        turn: (u64, u64),
        head: &str,
        cx: &mut Context<Self>,
    ) {
        let base = cx.new(|cx| Field::new(t!("基线分支或提交"), "", cx).compact());
        let Some(h) = self.handoff_mut(session, turn) else {
            return;
        };
        h.branch = Some(BranchReview {
            base: base.clone(),
            head: head.to_owned(),
            state: Read::Idle,
        });
        let session = session.to_owned();
        cx.subscribe(&base, move |this, field, event, cx| {
            if matches!(event, FieldEvent::Submit) {
                this.read_handoff_branch(&session, turn, &field, cx);
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn handoff_branch(
        &self,
        handoff: &Handoff,
        branch: &BranchReview,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let session = handoff.session.clone();
        let turn = handoff.revision_key;
        let field = branch.base.clone();
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(T::S6))
            .child(label(t!("对比提交 {head}", head = &branch.head)))
            .child(
                div()
                    .flex()
                    .gap(px(T::S8))
                    .items_center()
                    .child(div().min_w_0().flex_1().child(field.clone()))
                    .child(
                        quiet(button("handoff-compare", t!("比较已提交内容"))).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.read_handoff_branch(&session, turn, &field, cx);
                            }),
                        ),
                    ),
            );
        match &branch.state {
            Read::Idle => body,
            Read::Loading => body.child(label(t!("正在比较提交…"))),
            Read::Done(Err(e)) => body.child(label(t!("分支改动暂不可读：{e}", e))),
            Read::Done(Ok(result)) => {
                body = body.child(label(t!("基线提交 {base}", base = &result.base)));
                if result.patch.is_empty() {
                    return body.child(label(t!("两次提交之间没有文件改动")));
                }
                body.child(
                    div()
                        .id("handoff-branch-patch")
                        .max_h(px(T::REVIEW_DIFF_HEIGHT))
                        .overflow_y_scroll()
                        .text_size(px(T::SMALL))
                        .font_family(T::mono(cx).family)
                        .child(result.patch.clone()),
                )
                .when(result.truncated, |d| d.child(label(t!("其余改动未显示"))))
            }
        }
    }

    fn branch_mut(
        &mut self,
        session: &str,
        turn: (u64, u64),
        field: &Entity<Field>,
    ) -> Option<&mut BranchReview> {
        self.handoff_mut(session, turn)?
            .branch
            .as_mut()
            .filter(|branch| &branch.base == field)
    }

    fn read_handoff_branch(
        &mut self,
        session: &str,
        turn: (u64, u64),
        field: &Entity<Field>,
        cx: &mut Context<Self>,
    ) {
        let Some(branch) = self.branch_mut(session, turn, field) else {
            return;
        };
        if matches!(branch.state, Read::Loading) {
            return;
        }
        let base = field.read(cx).text.trim().to_owned();
        if base.is_empty() {
            branch.state = Read::Done(Err(t!("请输入基线分支或提交").to_owned()));
            cx.notify();
            return;
        }
        let session = session.to_owned();
        let head = branch.head.clone();
        branch.state = Read::Loading;
        cx.notify();
        let read = cx.background_spawn(self.store.send(Request::SessionBranchChanges {
            session: session.clone(),
            base,
            head: head.clone(),
        }));
        let field = field.clone();
        cx.spawn(async move |this, cx| {
            let result = match read.await {
                Ok(Reply::SessionBranchChanges(changes)) if changes.head == head => Ok(changes),
                other => Err(explanation(other)),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(branch) = this.branch_mut(&session, turn, &field) {
                    branch.state = Read::Done(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub(in crate::workbench) fn visual_branch_field(
        &mut self,
        base: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handoff = self.overview.review_handoff.as_ref().expect("handoff open");
        let location = handoff.location.as_ref().unwrap().as_ref().unwrap();
        let head = location.repository.as_ref().unwrap().head.clone().unwrap();
        let (session, turn) = (handoff.session.clone(), handoff.revision_key);
        self.open_handoff_branch(&session, turn, &head, cx);
        let field = self
            .handoff_mut(&session, turn)
            .unwrap()
            .branch
            .as_ref()
            .unwrap()
            .base
            .clone();
        field.update(cx, |field, cx| {
            field.set_text(base);
            window.focus(&field.focus_handle(cx), cx);
        });
    }

    pub(crate) fn visual_branch_patch(&self) -> Option<&fibo_core::protocol::SessionBranchChanges> {
        let branch = self.overview.review_handoff.as_ref()?.branch.as_ref()?;
        match &branch.state {
            Read::Done(Ok(result)) => Some(result),
            _ => None,
        }
    }
}
