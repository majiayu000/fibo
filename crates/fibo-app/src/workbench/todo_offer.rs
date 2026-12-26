//! Marking a session done asks about the todos it is tied to (noted in it, or worked on by
//! it): 一起完成 completes them. Only what core links (`session_todos`); nothing guessed,
//! and nothing is put in front of an Agent.
use super::*;
use requests::{PendingMark, Receipt};

/// Long enough to read a title and decide.
pub(super) const OFFER_FOR: Duration = Duration::from_secs(10);

/// Keep the original links and outcome versions until the user confirms.
/// A refresh can unlink, close or reopen a todo while the button is visible.
#[derive(PartialEq, Eq)]
pub(super) struct Offer {
    pub(super) session: String,
    pub(super) todos: Vec<(String, String)>,
}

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
        if let PendingMark::Todo(close) = mark {
            self.settle_todo_close(close, receipt, cx);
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

    pub(super) fn session_todo_offer(&self, session: &str) -> Option<(String, Offer)> {
        let todos = self.workspace.session_todos(session, now());
        let title = &todos.first()?.title;
        let text = match todos.len() {
            1 => t!("这个会话关联的待办「{title}」也完成吗？", title).to_owned(),
            n => t!("这个会话关联的 {n} 条待办也完成吗？", n).to_owned(),
        };
        let todos = todos
            .into_iter()
            .map(|t| Some((t.id.clone(), self.workspace.task_outcome_version(&t.id)?)))
            .collect::<Option<_>>()?;
        Some((
            text,
            Offer {
                session: session.into(),
                todos,
            },
        ))
    }

    pub(super) fn offer_session_todos(&mut self, session: &str, cx: &mut Context<Self>) {
        if let Some((text, offer)) = self.session_todo_offer(session) {
            self.put_toast(text, None, false, Some(offer), OFFER_FOR, cx);
        }
    }
}
