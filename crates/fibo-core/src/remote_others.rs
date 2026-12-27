//! Conversations a phone lists beside the running terminals (`remote_cards`): ended ones, those
//! their CLI runs in the background, and those running in another terminal program. The rules
//! are the desktop's own: the state is `status::of`, whether one is listed is the board's
//! `status_group::column`, so an automation run or one in a space put aside is not here either.
//! Also what became of an Agent a terminal was opened to start ([`launch`]).
use crate::content::Content;
use crate::model::*;
use crate::protocol::RecognitionStatus;
use crate::status::{self, Status};
use crate::{remote_cards, status_group};
use fibo_core_types as rp;
use rp::{LaunchState, OtherKind};

/// How far back the ended ones go, and how many are sent at most, attention first.
pub const RECENT_SECS: u64 = 7 * 86_400;
pub const MOST: usize = 40;
/// An Agent nothing was seen of for this long is said to be late: the host's own looks for it
/// (`launch_probe`) end after about a minute.
pub const LATE_SECS: u64 = 60;
/// A start that failed is said for a day, then the terminal is only a shell again.
const FAILED_SECS: u64 = 86_400;
const DETAIL_CHARS: usize = 600;

pub struct Others {
    /// In the workspace's order, so one moving in time does not reorder the rest.
    pub rows: Vec<rp::Other>,
    /// Conversations left out as too old or too many.
    pub more: usize,
}

pub fn others(w: &Workspace, now: u64) -> Others {
    let mut listed: Vec<_> = (w.agent_sessions.iter().enumerate())
        .filter_map(|(i, s)| {
            let (kind, status, needs_you) = place(w, s, now)?;
            Some((i, kind, status, needs_you, w.session_updated(s)))
        })
        .collect();
    let all = listed.len();
    listed.retain(|(_, kind, _, _, at)| {
        *kind != OtherKind::Ended || now.saturating_sub(*at) <= RECENT_SECS
    });
    // Before the cap, keep questions and failures ahead of reviews, and all of
    // those ahead of ordinary runs, however recently those updated.
    listed.sort_by_key(|(_, kind, status, needs, at)| {
        (
            !*needs,
            *kind == OtherKind::Ended,
            *needs && !status.blocked(),
            std::cmp::Reverse(*at),
        )
    });
    listed.truncate(MOST);
    let more = all - listed.len();
    listed.sort_by_key(|(i, ..)| *i);
    let rows = (listed.into_iter())
        .map(|(i, kind, status, needs, at)| {
            row(w, &w.agent_sessions[i], kind, status, needs, at, now)
        })
        .collect();
    Others { rows, more }
}

/// Whether the desktop lists `s` without a running terminal, and as what.
fn place(w: &Workspace, s: &AgentSession, now: u64) -> Option<(OtherKind, Status, bool)> {
    if status::live_terminal(w, s).is_some() || !status_group::shown(w, s) {
        return None;
    }
    let kind = if w.background_job(s).is_some() {
        OtherKind::Background
    } else if s.managed() {
        OtherKind::Ended
    } else {
        OtherKind::External
    };
    let status = status::of(w, s, now);
    let column = status_group::column(w, s, now);
    let listed = match column {
        // Logs alone that went quiet are history, and there are thousands of them.
        Some(status_group::Column::Stale) => kind == OtherKind::Ended,
        Some(_) => true,
        // Off the board while put off, but the phone has a group for those.
        // A live question keeps its Waiting status even while put off.
        None => {
            kind != OtherKind::External
                && matches!(s.outcome, Outcome::Deferred { until, .. } if until > now)
                && !status::task_closed(w, s)
                && !w.session_quiet(s)
        }
    };
    listed.then_some((kind, status, column == Some(status_group::Column::Needs)))
}

fn row(
    w: &Workspace,
    s: &AgentSession,
    kind: OtherKind,
    status: Status,
    needs_you: bool,
    updated: u64,
    now: u64,
) -> rp::Other {
    let content = w.content.get(&s.id).map(std::sync::Arc::as_ref);
    // Settling one that runs elsewhere would say nothing to whoever runs it.
    let settles = kind != OtherKind::External;
    rp::Other {
        session: s.id.clone(),
        kind,
        title: w.session_title(s),
        agent: s.runtime.key().to_lowercase(),
        agent_name: s.runtime.name().to_owned(),
        space: w.session_space(s).unwrap_or_default().to_owned(),
        cwd: s.cwd.clone(),
        phase: match status.phase() {
            status::Phase::Working => rp::Phase::Working,
            status::Phase::Waiting => rp::Phase::Waiting,
            status::Phase::Idle => rp::Phase::Idle,
        },
        status: status.key().to_owned(),
        status_label: status.label().to_owned(),
        needs_you,
        reminder_due: remote_cards::review_reminder(w, s, status, now),
        detail: detail(w, s, kind, status, content, now),
        updated,
        resumable: match kind {
            // Attached to, or not at all: resuming would fork a second copy.
            OtherKind::Background => {
                (w.background_job(s)).is_some_and(|job| s.runtime.attach_command(job).is_some())
            }
            // One already on its way back is not started twice.
            OtherKind::Ended => !w.agent_starts.values().any(|start| start.resumes(s)),
            OtherKind::External => false,
        },
        turn: (content.filter(|_| settles))
            .map(|c| c.turn_key.clone())
            .filter(|t| !t.is_empty()),
        outcome: settles.then(|| remote_cards::outcome_key(&s.outcome).to_owned()),
        outcome_seen: settles.then(|| serde_json::json!(&s.outcome)),
        outcome_version: (settles.then(|| w.session_outcome_version(&s.id))).flatten(),
    }
}

fn detail(
    w: &Workspace,
    s: &AgentSession,
    kind: OtherKind,
    status: Status,
    content: Option<&Content>,
    now: u64,
) -> String {
    let stopped = (content.filter(|_| status == Status::Error))
        .and_then(|c| crate::quota_limit::stopped_on(c, now));
    let doing = (content.filter(|_| status == Status::Running)).and_then(Content::doing_recorded);
    let asks = (content.filter(|_| status == Status::Waiting)).and_then(|c| {
        Some(c.approval.clone())
            .filter(|a| !a.is_empty())
            .or_else(|| remote_cards::asked(c))
            .or_else(|| Some(crate::i18n::say(&c.waiting).to_owned()))
            .filter(|a| !a.is_empty())
    });
    let said = if kind == OtherKind::Ended {
        [Some(how_it_ended(w, s)), stopped]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
    } else {
        asks.or(doing).or(stopped).unwrap_or_default()
    };
    // A question can quote a command with a key in it, as a tool call can.
    crate::redact::redact(&said)
        .chars()
        .take(DETAIL_CHARS)
        .collect()
}

/// What became of the terminal and the Agent of a conversation that has left both.
fn how_it_ended(w: &Workspace, s: &AgentSession) -> String {
    let terminal = (s.terminal.as_ref()).and_then(|id| w.terminals.iter().find(|t| &t.id == id));
    let Some(t) = terminal else {
        return t!("终端已关闭").into();
    };
    match t.state {
        ProcessState::Interrupted => t!("电脑上的 Fibo 重启时断开了").into(),
        ProcessState::Starting | ProcessState::Running | ProcessState::Draining => {
            if w.current_agent(&t.id).is_some() {
                t!("它的终端换成了另一段对话").into()
            } else {
                t!("Agent 已退出").into()
            }
        }
        ProcessState::Exited | ProcessState::Failed => match t.exit_code.filter(|c| *c != 0) {
            Some(code) => t!("终端已退出 · 退出码 {code}", code),
            None => t!("终端已关闭").into(),
        },
    }
}

/// What to say of the Agent `terminal` was opened to start, while nothing of it is known there:
/// no conversation, and no Agent recognized (that one has the card's own `note`).
pub fn launch(
    w: &Workspace,
    seen: &RecognitionStatus,
    terminal: &str,
    now: u64,
) -> Option<rp::Launch> {
    let (start, state, exit, shutdown) = if let Some(start) = w.agent_starts.get(terminal) {
        // A host from before `at` was kept cannot say how long it has been.
        let late = start.at > 0 && now.saturating_sub(start.at) >= LATE_SECS;
        let state = if late {
            LaunchState::Late
        } else {
            LaunchState::Starting
        };
        (start, state, None, false)
    } else {
        let ended = seen.terminal_launches.get(terminal)?;
        // One picked up there since (typed by hand) is what this terminal was used for.
        let used = w.agent_sessions.iter().any(|s| {
            if s.terminal.as_deref() != Some(terminal) {
                return false;
            }
            // The failed resume itself can have bound by argv in the same second.
            let updated = w.session_updated(s);
            updated > ended.at
                || (updated == ended.at && !(ended.server_shutting_down && ended.start.resumes(s)))
        });
        if used || now.saturating_sub(ended.at) > FAILED_SECS {
            return None;
        }
        // 128 and up: a signal ended it, mostly someone's Ctrl-C.
        let failed = ended.exit.is_some_and(|code| (1..128).contains(&code));
        let state = if failed {
            LaunchState::Failed
        } else {
            LaunchState::Exited
        };
        (&ended.start, state, ended.exit, ended.server_shutting_down)
    };
    let agent = start.agent.name();
    let (label, line) = match (state, exit) {
        (LaunchState::Starting, _) => (t!("正在启动"), t!("正在启动 {agent}", agent)),
        (LaunchState::Late, _) => (
            t!("还没起来"),
            t!(
                "{agent} 还没有起来，可能停在它自己的提示上，看一眼终端",
                agent
            ),
        ),
        (LaunchState::Failed, Some(127)) => (
            t!("没启动起来"),
            t!("{agent} 没启动起来：电脑上找不到这个命令", agent),
        ),
        (LaunchState::Failed, Some(code)) if shutdown => (
            t!("没启动起来"),
            t!(
                "Codex 恢复会话失败，服务正在关闭（serverShuttingDown）· 退出码 {code}",
                code
            ),
        ),
        (LaunchState::Failed, code) => (
            t!("没启动起来"),
            t!(
                "{agent} 没启动起来 · 退出码 {code}",
                agent,
                code = code.unwrap_or_default()
            ),
        ),
        (LaunchState::Exited, _) => (t!("已退出"), t!("{agent} 已退出，没有开始对话", agent)),
    };
    Some(rp::Launch {
        state,
        agent: start.agent.key().to_lowercase(),
        agent_name: agent.to_owned(),
        label: label.to_owned(),
        line,
        prompt: start.prompt.clone(),
        session: (w.agent_sessions.iter())
            .find(|s| start.resumes(s))
            .map(|s| s.id.clone()),
    })
}

#[cfg(test)]
#[path = "remote_others_tests.rs"]
mod tests;
