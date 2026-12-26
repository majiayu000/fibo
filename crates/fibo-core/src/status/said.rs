//! What the window says beside a state, for the phone's cards to say too.
use super::*;
use crate::content::Content;

/// The whole text behind 出错了: the turn's error, else its terminal's own error or exit code.
pub fn error_text(w: &Workspace, s: &AgentSession) -> Option<String> {
    let terminal = || {
        let t = (w.terminals.iter()).find(|t| s.terminal.as_ref() == Some(&t.id))?;
        (t.error.clone()).or_else(|| t.exit_code.map(|c| crate::t!("终端退出码 {c}", c)))
    };
    (w.content.get(&s.id).map(|c| c.error.clone()))
        .filter(|e| !e.is_empty())
        .or_else(terminal)
        .filter(|e| !e.trim().is_empty())
}

/// The line under a state that says what it is on: what a running turn does, what will wake
/// one in the background, what an ended one left running, what a failed one stopped on.
pub fn doing_line(w: &Workspace, s: &AgentSession, state: Status, now: u64) -> Option<String> {
    let c: &Content = w.content.get(&s.id)?;
    match state {
        Status::Running => c.waits_for_subagents().or_else(|| c.doing_recorded()),
        Status::Background => c.background?.describe(),
        Status::Review | Status::Paused => left_behind(w, s),
        Status::Error => crate::quota_limit::stopped_on(c, now),
        _ => None,
    }
}

/// How many conversations wait for you in a space put aside, as the window's 先不管 line
/// counts them: open in a running terminal, in their CLI's background, or lost with the host.
pub fn quiet_space_waiting(w: &Workspace, space: &str, now: u64) -> usize {
    let open = |s: &AgentSession| {
        live_terminal(w, s).is_some()
            || w.background_job(s).is_some()
            || (w.lost_agents.values().flatten()).any(|lost| *lost == s.id)
    };
    (w.agent_sessions.iter())
        // The space last: finding it can walk every folder, and few conversations wait.
        .filter(|s| asks_for_you(w, s, now) && open(s) && w.session_home(s) == Some(space))
        .count()
}

/// The conversations working on a todo that need you, as its card on the board counts them.
pub fn todo_waiting<'a>(w: &'a Workspace, task: &str, now: u64) -> Vec<&'a AgentSession> {
    let mut waiting: Vec<_> = (w.agent_sessions.iter().map(|s| &**s))
        .filter(|s| s.task.as_deref() == Some(task) && needs_you(w, s, now))
        .collect();
    // The first reachable one is the todo's target, regardless of its terminal.
    waiting.sort_by_key(|s| crate::status_group::needs_order(of(w, s, now)));
    waiting
}

/// `2 个要你处理`, on a todo's card here and on a phone's row.
pub fn needs_you_count(needs: usize) -> String {
    crate::t!(
        "{needs} 个{needs_you_word}",
        needs,
        needs_you_word = needs_you_word()
    )
}

/// When the reminder that brought this turn back ran out: `reminder_due`, with its moment.
/// The host writes that down with its next change; a reader in between sees a put-off time
/// that has passed, which is the same reminder.
pub fn reminded_at(w: &Workspace, s: &AgentSession, now: u64) -> Option<u64> {
    if let Outcome::Deferred { until, .. } = s.outcome {
        let same = |c: &std::sync::Arc<Content>| c.turn_started_at() <= until;
        return (until <= now && w.content.get(&s.id).is_none_or(same)).then_some(until);
    }
    (w.outcome_history.current_review(&s.id)).filter(|_| reminder_due(w, s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{Background, Turn};
    use crate::model::Edit;
    use std::sync::Arc;

    fn content<'a>(w: &'a mut Workspace, id: &str) -> &'a mut Content {
        Arc::make_mut(w.content.get_mut(id).unwrap())
    }
    fn session<'a>(w: &'a Workspace, id: &str) -> &'a AgentSession {
        w.agent_sessions.iter().find(|s| s.id == id).unwrap()
    }

    #[test]
    fn a_failure_with_no_words_says_its_terminals_own() {
        let mut w = crate::sample::every_state();
        content(&mut w, "review").error = String::new();
        assert_eq!(error_text(&w, session(&w, "review")), None);
        let t = (w.terminals.iter_mut())
            .find(|t| t.id == "pty-review")
            .unwrap();
        t.exit_code = Some(3);
        assert_eq!(
            error_text(&w, session(&w, "review")).as_deref(),
            Some("终端退出码 3")
        );
        content(&mut w, "review").error = "API Error: 529".into();
        assert_eq!(
            error_text(&w, session(&w, "review")).as_deref(),
            Some("API Error: 529")
        );
    }

    #[test]
    fn a_stopped_turn_says_what_wakes_it_or_what_it_left() {
        let mut w = crate::sample::every_state();
        let now = crate::content::now();
        let line = |w: &Workspace| {
            let s = session(w, "review");
            let state = of(w, s, now);
            (state, doing_line(w, s, state, now))
        };
        let c = content(&mut w, "review");
        c.background = Some(Background {
            monitors: 1,
            crons: 2,
            ..Default::default()
        });
        assert_eq!(
            line(&w),
            (
                Status::Background,
                Some("后台仍有监视任务 1 个、已排定唤醒 2 个".into())
            )
        );
        let c = content(&mut w, "review");
        c.turn = Turn::Interrupted;
        c.background = Some(Background {
            shells: 1,
            ..Default::default()
        });
        assert_eq!(line(&w), (Status::Paused, Some("后台留着 1 个进程".into())));
    }

    #[test]
    fn a_reminder_has_the_same_moment_before_and_after_the_host_writes_it_down() {
        let mut w = crate::sample::every_state();
        let now = crate::content::now();
        let at = |w: &Workspace, now| reminded_at(w, session(w, "review"), now);
        assert_eq!(at(&w, now), None);
        let off = Outcome::Deferred {
            reason: "later".into(),
            until: now + 60,
        };
        w.change_outcome("review", off, now, "test").unwrap();
        assert_eq!(at(&w, now + 59), None);
        assert_eq!(at(&w, now + 61), Some(now + 60));
        assert!(w.expire_outcomes(now + 61));
        assert_eq!(at(&w, now + 61), Some(now + 60));
        // A turn begun since is news of its own, not the reminder.
        content(&mut w, "review").turn_started = now + 90;
        assert_eq!(at(&w, now + 99), None);
    }

    #[test]
    fn a_space_put_aside_counts_what_waits_in_it() {
        let mut w = crate::sample::every_state();
        let now = crate::content::now();
        w.spaces.push(crate::model::Space {
            id: "other".into(),
            name: "other".into(),
            cwd: "/other".into(),
        });
        w.edit(Edit::SetSpaceQuiet {
            id: "space".into(),
            quiet: true,
        })
        .unwrap();
        let waits = quiet_space_waiting(&w, "space", now);
        assert!(waits > 1, "the sample has a question and a failure in it");
        assert_eq!(quiet_space_waiting(&w, "other", now), 0);
        assert!(!w.agent_sessions.iter().any(|s| needs_you(&w, s, now)));
        // One whose terminal has exited is not on the window's line either.
        let t = (w.terminals.iter_mut())
            .find(|t| t.id == "pty-waiting")
            .unwrap();
        t.state = ProcessState::Exited;
        assert_eq!(quiet_space_waiting(&w, "space", now), waits - 1);
    }
}
