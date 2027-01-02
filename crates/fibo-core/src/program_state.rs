//! What a state reported through OSC 7501 means, the one reading of it: for a terminal
//! with no conversation (`status::of_program`) and for a conversation's turn (`apply`).
use crate::content::{Content, Turn};
use crate::protocol::ProgramReport;
use crate::status::Status;

/// The turn a reported state stands for. `idle` (and a word the protocol lacks) is a
/// program that stopped without finishing a turn: 停下了, not 等你验收.
fn turn(state: &str) -> Turn {
    match state {
        "working" => Turn::Running,
        "blocked" => Turn::Waiting,
        "error" => Turn::Error,
        "done" => Turn::Completed,
        _ => Turn::Interrupted,
    }
}

/// A terminal with no conversation whose program reports its own state, read as the
/// state its turn would give a conversation.
pub fn of_program(state: &str) -> Status {
    match turn(state) {
        Turn::Running => Status::Running,
        Turn::Waiting => Status::Waiting,
        Turn::Error => Status::Error,
        Turn::Completed => Status::Review,
        _ => Status::Paused,
    }
}

/// A conversation's turn as its program reported it. `idle` ends no turn: it only stops
/// one left running or asking (a new prompt clears working and blocked, the protocol
/// says) and otherwise leaves what the log says, a background in flight included.
/// `working` starts no turn either: it resumes one asking you, while a turn its log has
/// not begun or has ended stays as the log says. Codex reports a few seconds of
/// working between turns, unprompted; a real turn is in its log within moments.
/// Even a report that does not start a visible turn can veto automatic closure.
pub fn apply(c: &mut Content, r: &ProgramReport) {
    let turn = turn(&r.state);
    c.live_pending |= r.child_pending
        // The visible failure itself is checked by CloseCompleted. Keep every
        // independent reason to retain this pane, including an unfinished log.
        || matches!(turn, Turn::Running | Turn::Waiting)
        || crate::status::pending_work(c)
        // A program's done report cannot dismiss a failure it hides from the user.
        || (c.turn == Turn::Error && turn == Turn::Completed)
        || c.left_behind_detail().is_some();
    let idle = turn == Turn::Interrupted;
    let in_turn = matches!(c.turn, Turn::Running | Turn::Waiting);
    if (idle || turn == Turn::Running) && !in_turn {
        return;
    }
    let said = if r.msg.is_empty() { &r.title } else { &r.msg };
    if c.turn != turn {
        if turn == Turn::Running {
            c.turn_started = r.since;
        }
        if turn == Turn::Waiting {
            c.waiting = if said.is_empty() {
                t!("程序说在等你").into()
            } else {
                t!("{said}（程序上报）", said)
            };
            c.begin_wait();
        }
        if turn == Turn::Error && c.error.is_empty() {
            c.error = if said.is_empty() {
                t!("程序上报出错").into()
            } else {
                said.clone()
            };
        }
        let before = std::mem::replace(&mut c.turn, turn);
        c.end_wait(before, r.since);
    }
    // `done` ends the turn and says nothing of what it left: Claude Code sends it with a
    // server up or a wake-up scheduled, which only its Stop hook lists.
    if matches!(turn, Turn::Waiting | Turn::Error) {
        c.background = None;
    }
    c.signal = not_ui!("程序上报").into();
    c.signal_at = r.since;
    c.signal_detail = t!("终端里的程序报告 {state}（OSC 7501）", state = &r.state);
}

/// What the host ends a question with that it read off the screen.
pub const FROM_SCREEN: &str = not_ui!("（画面上的提示）");

/// What a conversation stands at, out of `Content::waiting`.
#[derive(Debug, PartialEq, Eq)]
pub enum Wait<'a> {
    /// Its CLI asks to be let do this.
    Approval(&'a str),
    Question(&'a str),
}
/// Without how it became known and the word its CLI puts before it, which are not for a
/// reader.
pub fn wait(waiting: &str) -> Wait<'_> {
    let mark = t!("{said}（程序上报）", said = "");
    let marks = [mark.as_str(), not_ui!("（程序上报）"), FROM_SCREEN];
    let said = (marks.iter())
        .fold(waiting.trim(), |s, mark| s.strip_suffix(mark).unwrap_or(s))
        .trim();
    match said.strip_prefix("approve ") {
        Some(what) => Wait::Approval(what),
        None => Wait::Question(said.strip_prefix("answer: ").unwrap_or(said)),
    }
}

pub fn pending(state: &str) -> bool {
    matches!(state, "working" | "blocked" | "error")
}

#[cfg(test)]
#[path = "program_state_tests.rs"]
mod tests;
