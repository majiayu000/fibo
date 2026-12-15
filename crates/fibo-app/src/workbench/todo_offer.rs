//! Marking a session done asks about the todos it is tied to (noted in it, or worked on by
//! it): 一起完成 completes them. Only what core links (`session_todos`); nothing guessed,
//! and nothing is put in front of an Agent.
use super::*;

/// Long enough to read a title and decide.
pub(super) const OFFER_FOR: Duration = Duration::from_secs(10);

impl Workbench {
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
            | Edit::CompleteReview { id, .. } => id,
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
