//! Marking a session done asks about the todos it is tied to (noted in it, or worked on by
//! it): 一起完成 completes them. Only what core links (`session_todos`); nothing guessed,
//! and nothing is put in front of an Agent.
use super::*;
use requests::{PendingMark, Receipt};

/// Long enough to read a title and decide.
pub(super) const OFFER_FOR: Duration = Duration::from_secs(10);

impl Workbench {
    /// A refusal, unknown result or superseded completion consumes the pending close too.
    pub(super) fn settle_mark(
        &mut self,
        request: &Request,
        receipt: &mut Receipt,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(mark) = receipt
            .id
            .as_ref()
            .and_then(|id| self.layout.pending_marks.remove(id))
        else {
            return false;
        };
        if let PendingMark::Todo(panes) = mark {
            self.settle_todo(panes, receipt, cx);
        } else if let Some(version) = &receipt.applied {
            if let PendingMark::Animation(terminal, seq) = mark
                && let Some(animation) = self
                    .layout
                    .completing
                    .get_mut(&terminal)
                    .filter(|r| r.seq == seq)
            {
                animation.applied = Some(version.clone());
            }
            if let Request::DecideOutcome { edit, .. } | Request::DecideRunOutcome { edit, .. } =
                request
            {
                self.offer_completed_session(edit, cx);
            }
        }
        true
    }

    fn settle_todo(
        &mut self,
        panes: Vec<Option<ShownSession>>,
        receipt: &mut Receipt,
        cx: &mut Context<Self>,
    ) {
        if let Some(reason) = &receipt.error {
            receipt.error = Some(t!("未能确认待办完成，已保留关联画面（{reason}）", reason));
            return;
        }
        let Some(version) = &receipt.applied else {
            receipt
                .notice
                .get_or_insert_with(|| t!("无法核对这次待办完成记录，已保留关联画面").into());
            return;
        };
        let mut kept = 0;
        for pane in panes {
            let Some((run, turn, input, failed_at)) =
                pane.as_ref().and_then(ShownSession::close_target)
            else {
                kept += 1;
                continue;
            };
            // Join the queue behind any newer actions. The host checks this exact
            // decision and execution under the same input pause as a pane completion.
            self.store.hold(
                Request::Edit {
                    request: Some(RequestId::fresh()),
                    edit: Edit::CloseCompleted {
                        run,
                        turn,
                        input,
                        failed_at,
                        version: version.clone(),
                    },
                },
                None,
            );
        }
        if kept > 0 {
            let note = t!("待办完成了，有 {kept} 个画面仍在忙或无法确认，已保留", kept);
            if self.hosts.embedded {
                receipt.notice = Some(note);
            } else {
                self.show_toast(note, None, false, cx);
            }
        }
    }

    /// An ordinary edit's own confirmation, with no board action attached.
    pub(super) fn offer_completed_session(&mut self, edit: &Edit, cx: &mut Context<Self>) {
        let id = match edit {
            Edit::SetOutcome {
                id,
                outcome: Outcome::Completed,
                ..
            }
            | Edit::CleanupSession {
                id,
                outcome: Outcome::Completed,
                ..
            }
            | Edit::AcceptReview { id, .. } => id,
            _ => return,
        };
        self.offer_session_todos(id, cx);
    }

    pub(super) fn session_todo_offer(&self, session: &str) -> Option<(String, Vec<String>)> {
        let todos = self.workspace.session_todos(session, now());
        let title = &todos.first()?.title;
        let text = match todos.len() {
            1 => t!("这个会话关联的待办「{title}」也完成吗？", title).to_owned(),
            n => t!("这个会话关联的 {n} 条待办也完成吗？", n).to_owned(),
        };
        Some((text, todos.into_iter().map(|t| t.id.clone()).collect()))
    }

    pub(super) fn offer_session_todos(&mut self, session: &str, cx: &mut Context<Self>) {
        if let Some((text, ids)) = self.session_todo_offer(session) {
            self.put_toast(text, None, false, ids, OFFER_FOR, cx);
        }
    }
}
