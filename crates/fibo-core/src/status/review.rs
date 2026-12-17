//! Review is a display state. Ending a pane also needs evidence that it is safe to stop.
use super::*;
use crate::content::LeftBehind;

/// Only a live pane can lose a server when closed.
pub fn left_behind(w: &Workspace, s: &AgentSession) -> Option<String> {
    left_behind_detail(w, s).map(LeftBehind::into_text)
}

pub fn left_behind_detail(w: &Workspace, s: &AgentSession) -> Option<LeftBehind> {
    live_terminal(w, s)?;
    w.content.get(&s.id)?.left_behind_detail()
}

/// Reverting a recorded turn keeps its existing eligibility, independent of auto-close.
pub fn can_revert_turn(w: &Workspace, s: &AgentSession, now: u64) -> bool {
    of(w, s, now) == Status::Review && left_behind_detail(w, s).is_none()
}

/// The same reason is shown on a queued card and returned to a late requester.
pub fn review_refusal(w: &Workspace, s: &AgentSession, now: u64) -> Option<String> {
    if let Some(reason) = close_refusal(w, s) {
        return Some(reason);
    }
    let state = of(w, s, now);
    (state != Status::Review).then(|| {
        t!(
            "它现在{label}，这里不能标记：打开看看或跳过",
            label = state.label()
        )
    })
}

pub fn can_complete_review(w: &Workspace, s: &AgentSession, now: u64) -> bool {
    review_refusal(w, s, now).is_none()
}

/// Called before a program report overwrites the turn and on the final projection.
pub(crate) fn pending_work(c: &Content) -> bool {
    matches!(c.turn, Turn::Running | Turn::Waiting | Turn::Error)
        || c.background.is_some_and(|b| b.keeps_working() || b.wakes())
}

pub(crate) fn close_refusal(w: &Workspace, s: &AgentSession) -> Option<String> {
    live_terminal(w, s)?;
    if !w.agent_runs.contains_key(&s.id) {
        return Some(t!("还没确认这个 Agent 的进程，已保留画面，请刷新后再试").into());
    }
    if w.content
        .get(&s.id)
        .is_none_or(|c| c.live_pending || pending_work(c))
    {
        return Some(t!("终端里还有提问或未结束的工作，已保留画面").into());
    }
    left_behind(w, s).map(|left| t!("{left}，已保留画面", left))
}
