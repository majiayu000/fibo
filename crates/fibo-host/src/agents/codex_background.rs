//! What Codex's screen says about background terminals. Its hooks list none, and the state
//! it reports through the terminal is gone after a host restart; the footer stays.

/// The idle footer: 「1 background terminal running · /ps to view · /stop to close」, with no
/// turn ticking. A running turn writes the same words after 「esc to interrupt」.
pub(super) fn left_running(tail: &str) -> bool {
    reports_running(tail) && !bottom(tail).any(|l| l.contains("esc to interrupt"))
}

/// Codex can cover the entire footer with this menu immediately after Esc.
/// Nothing on the menu says a command survived, or that it stopped.
pub(super) fn check_interrupt(tail: &str) -> std::io::Result<bool> {
    if bottom(tail).any(|l| l.trim() == "Approaching rate limits")
        && bottom(tail).any(|l| l.contains("Keep current model"))
        && bottom(tail).any(|l| l.contains("enter select · esc back"))
    {
        return Err(std::io::Error::other(t!(
            "Codex 正在询问是否换模型，暂时无法确认后台命令是否还在运行。请打开终端查看"
        )));
    }
    Ok(reports_running(tail))
}

/// Codex can wrap the shortcuts or clip the line after `/ps to view` in a narrow pane.
fn reports_running(tail: &str) -> bool {
    let close = bottom(tail).any(|l| l.contains("/stop to close"));
    bottom(tail).any(|l| {
        l.contains("background terminal") && (close || l.contains(" running · /ps to view"))
    })
}

fn bottom(tail: &str) -> impl Iterator<Item = &str> {
    // A narrow pane can put the quota warning and a three-line title below the shortcut.
    tail.lines().rev().filter(|l| !l.trim().is_empty()).take(8)
}

#[cfg(test)]
mod tests {
    use super::left_running;

    #[test]
    fn a_narrow_side_pane_cuts_off_the_close_shortcut() {
        let footer = "1 background terminal running · /ps to view · /s";
        assert!(super::reports_running(footer));
        assert!(left_running(footer));
        assert!(left_running("2 background terminals running · /ps to view"));
        assert!(left_running(
            "1 background terminal running\n/stop to close"
        ));
        assert!(!left_running(&format!("esc to interrupt · {footer}")));
        assert!(!left_running("› explain background terminals\n/ps to view"));
    }

    #[test]
    fn a_wrapped_title_and_quota_warning_move_the_footer_up() {
        let footer = "1 background terminal running · /ps to view · /s\n\
                      ⚠ weekly limit: 16% left\n\
                      › Ask Codex to do anything\n\
                      GPT-6.3 Astra low · /private/tmp/fibo-\n\
                      qa/phone-walk · Create phone-\n\
                      walk codex file\n\
                      ← for agents           ⚠ 1 warning · f2 to view";
        assert!(super::check_interrupt(footer).unwrap());
        assert!(left_running(footer));
        assert!(!left_running(&format!("esc to interrupt · {footer}")));
    }

    #[test]
    fn a_quota_warning_alone_does_not_hide_the_interrupt_result() {
        let idle = "Approaching rate limits\n⚠ weekly limit: 8% left\n› Ask Codex to do anything";
        assert!(!super::check_interrupt(idle).unwrap());
    }

    /// The strategy, not the host, says who reads the screen: the host never names a CLI.
    #[test]
    fn only_codex_reads_its_screen_for_background_commands() {
        use crate::agents::{adapter, BackgroundCommands};
        use fibo_core::model::Agent;
        let screen = |a| {
            matches!(
                adapter(a).background_commands(),
                BackgroundCommands::Screen(_)
            )
        };
        assert!(screen(Agent::Codex));
        assert!(!screen(Agent::Claude));
    }
    /// Bottom lines as a real Codex 0.167 drew them, 2026-11-06.
    #[test]
    fn only_a_turn_that_ended_leaves_a_background_terminal() {
        let idle = "  1 background terminal running · /ps to view · /stop to close\n\n\
                    › Ask Codex to do anything\n\n  GPT-6-Astra low · ~/x\n  ← for agents";
        assert!(left_running(idle));
        let working = "• Working (12s • esc to interrupt) · 1 background terminal running · /ps to view · /stop to close\n\n\
                       › Ask Codex to do anything\n\n  GPT-6-Astra high · ~/x\n  ← for agents";
        assert!(!left_running(working));
        assert!(!left_running(
            "› Ask Codex to do anything\n\n  GPT-6-Astra low · ~/x"
        ));
    }
}
