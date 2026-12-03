//! A prompt the hook announced that the log never recorded. Esc right after sending puts
//! it back in the input box: Claude Code writes no prompt and no interruption, and no Stop
//! hook fires, so nothing in the log or the hooks ends the turn the hook started.
//!
//! Sometimes it does record the prompt, and then nothing: no reply, no interruption, no
//! end (2.1.334, 12-03, 「在跑」for hours while `claude agents --json` said idle).
use super::*;

/// How long such a prompt may go unrecorded before the CLI is asked whether it runs.
/// The log normally records it within the same second.
pub const PROMPT_UNREAD_HOLD: u64 = 10;

/// The turn rests on the prompt hook alone: its log has recorded no prompt for it. Cheap
/// enough for the host to ask on every quiet screen; `Parser::prompt_unread` is exact.
pub fn prompt_unread(c: &Content) -> bool {
    c.turn == Turn::Running
        && c.signal == "Hook"
        && c.signal_detail == "事件：UserPromptSubmit"
        // A prompt the log recorded replaces the hook's `<at>:<offset>` key with its id.
        && c.turn_key.starts_with(&format!("{}:", c.turn_started))
}

/// How long a running turn may have nothing in its log past its prompt before a quiet
/// screen asks the CLI. Long enough that the official state no longer lags the prompt
/// (`official_status_only_settles_dialogs`); a turn this old that runs has written something
/// or keeps its working line ticking.
pub const PROMPT_UNANSWERED_HOLD: u64 = 60;

/// The turn has read nothing past its prompt: no reply, no tool call, no end. The prompt's
/// own hook and record may arrive a few seconds apart, so those seconds still count as
/// nothing. Cheap, for the host's quiet-screen check.
pub fn prompt_unanswered(c: &Content) -> bool {
    c.turn == Turn::Running && c.updated <= c.turn_started + PROMPT_UNREAD_HOLD
}

/// When a turn with nothing past its prompt has waited long enough to ask the CLI.
pub fn ask_after(c: &Content) -> u64 {
    c.turn_started + PROMPT_UNANSWERED_HOLD
}

impl Parser {
    /// No prompt was read for the running turn since the hook started it.
    pub(super) fn prompt_unread(&self) -> bool {
        prompt_unread(&self.card) && self.turn_id != self.last_user_turn
    }
    /// The running turn has had nothing past its prompt for `PROMPT_UNANSWERED_HOLD` at `at`.
    pub(super) fn prompt_unanswered(&self, at: u64) -> bool {
        prompt_unanswered(&self.card) && at >= ask_after(&self.card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::model::Agent;

    fn sent(p: &mut Parser, at: u64) {
        p.hook(
            "UserPromptSubmit",
            &HookFacts::default(),
            at,
            Source::default(),
        );
    }

    #[test]
    fn esc_before_the_prompt_is_recorded_ends_the_turn_once_the_cli_is_idle() {
        let s = Source::default();
        let mut p = Parser::default();
        p.add(
            Agent::Claude,
            r#"{"type":"user","uuid":"u1","timestamp":"2026-11-10T11:00:00Z","message":{"content":"推广还差什么"}}"#.as_bytes(),
            s.clone(),
        );
        p.hook("Stop", &HookFacts::default(), 1_794_000_100, s.clone());
        // Sent, then taken back with Esc: only the hook and a mode attachment arrive.
        sent(&mut p, 1_794_480_674);
        p.add(
            Agent::Claude,
            br#"{"type":"attachment","timestamp":"2026-11-12T10:51:14Z","attachment":{"type":"auto_mode"}}"#,
            s.clone(),
        );
        assert_eq!(p.card.turn, Turn::Running);
        assert!(prompt_unread(&p.card) && p.prompt_unread());
        // Busy changes nothing; idle ends it like any other Esc.
        p.official(&Official::Busy, 1_794_480_690, s.clone());
        assert_eq!(p.card.turn, Turn::Running);
        p.official(&Official::Idle, 1_794_480_700, s.clone());
        assert_eq!(p.card.turn, Turn::Interrupted);
        assert_eq!(p.card.signal, "官方状态");
    }

    #[test]
    fn a_prompt_the_log_recorded_is_not_ended_by_an_idle_report() {
        let s = Source::default();
        let mut p = Parser::default();
        sent(&mut p, 1_794_480_674);
        p.add(
            Agent::Claude,
            r#"{"type":"user","uuid":"u2","timestamp":"2026-11-12T10:51:14Z","message":{"content":"再看一下"}}"#.as_bytes(),
            s.clone(),
        );
        assert!(!prompt_unread(&p.card) && !p.prompt_unread());
        // The official state can lag the log: the turn the log shows keeps running.
        p.official(&Official::Idle, 1_794_480_700, s);
        assert_eq!(p.card.turn, Turn::Running);
    }

    /// The 12-03 log: a prompt, the request, then only metadata lines for hours.
    fn recorded_then_silent() -> (Parser, u64) {
        let s = Source::default();
        let mut p = Parser::default();
        p.add(
            Agent::Claude,
            r#"{"type":"user","uuid":"u1","timestamp":"2026-12-03T02:33:55Z","message":{"content":"再跑一遍"}}"#.as_bytes(),
            s.clone(),
        );
        p.add(
            Agent::Claude,
            r#"{"type":"assistant","timestamp":"2026-12-03T02:34:01Z","message":{"model":"claude-opus-5-5","stop_reason":"end_turn","content":[{"type":"text","text":"第 5 轮没跑成"}]}}"#.as_bytes(),
            s.clone(),
        );
        p.add(
            Agent::Claude,
            r#"{"type":"user","uuid":"u2","timestamp":"2026-12-03T05:59:13Z","message":{"content":"他们在哪里确认这些呢"}}"#.as_bytes(),
            s.clone(),
        );
        // The hook can land a second after the record; it is still the prompt.
        let hook_at = p.card.turn_started + 1;
        sent(&mut p, hook_at);
        for line in [
            r#"{"type":"api-request","sessionId":"x","timestamp":"2026-12-03T05:59:13.877Z"}"#,
            r#"{"type":"last-prompt","lastPrompt":"他们在哪里确认这些呢","sessionId":"x"}"#,
            r#"{"type":"ai-title","aiTitle":"HIG超算调研聊天记录","sessionId":"x"}"#,
        ] {
            p.add(Agent::Claude, line.as_bytes(), s.clone());
        }
        let started = p.card.turn_started;
        assert_eq!(p.card.turn, Turn::Running);
        assert!(!prompt_unread(&p.card) && prompt_unanswered(&p.card));
        (p, started)
    }

    #[test]
    fn a_recorded_prompt_nothing_answered_ends_once_the_cli_is_idle_a_minute_on() {
        let s = Source::default();
        let (mut p, started) = recorded_then_silent();
        // Within the hold the idle report may still lag the prompt.
        p.official(
            &Official::Idle,
            started + PROMPT_UNANSWERED_HOLD - 1,
            s.clone(),
        );
        assert_eq!(p.card.turn, Turn::Running);
        p.official(&Official::Busy, started + PROMPT_UNANSWERED_HOLD, s.clone());
        assert_eq!(p.card.turn, Turn::Running);
        p.official(&Official::Idle, started + 8_000, s);
        assert_eq!(p.card.turn, Turn::Interrupted);
        assert_eq!(p.card.signal, "官方状态");
    }

    #[test]
    fn a_turn_that_wrote_past_its_prompt_is_not_ended_by_an_idle_report() {
        let s = Source::default();
        let (mut p, started) = recorded_then_silent();
        p.add(
            Agent::Claude,
            r#"{"type":"assistant","timestamp":"2026-12-03T05:59:40Z","message":{"model":"claude-opus-5-5","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"sleep 600"}}]}}"#.as_bytes(),
            s.clone(),
        );
        assert!(!prompt_unanswered(&p.card));
        p.official(&Official::Idle, started + 8_000, s);
        assert_eq!(p.card.turn, Turn::Running);
    }
}
