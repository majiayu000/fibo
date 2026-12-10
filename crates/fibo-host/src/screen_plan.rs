//! Claude's 「start on this plan?」 menu, when its options are the ones a phone offers as
//! two buttons: 1 starts and switches to auto mode, 2 starts and asks before each edit.
//! 2.1.332's option 1 switched to bypass permissions instead, so its menu gets no buttons
//! and keeps the terminal keys it had.
use crate::screen_rules::{option, Explained};

/// The screen shows the plan menu whose option 1 is auto mode and option 2 asks before edits.
pub fn auto_or_manual(seen: &Explained) -> bool {
    let Some(hit) = seen.found.as_ref().ok() else {
        return false;
    };
    if seen.rule().is_none_or(|r| r.id != "plan") {
        return false;
    }
    let says = |n: u32, words: &[&str]| {
        hit.evidence
            .iter()
            .filter_map(|l| option(l))
            .any(|(_, k, text)| {
                let text = text.to_lowercase();
                k == n && text.starts_with("yes") && words.iter().all(|w| text.contains(w))
            })
    };
    says(1, &["auto mode"]) && says(2, &["manually approve"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen_rules::{default_rules, explain};

    fn screen(name: &str) -> String {
        let path = format!(
            "{}/tests/fixtures/screens/claude/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(path).unwrap()
    }

    /// 2.1.340 asks 「Would you like to proceed?」 like an approval; read as one, a phone's
    /// 允许 pressed 1 and switched the session to auto mode (v0.1.6 walk, card.plan).
    #[test]
    fn the_ready_to_code_plan_is_a_plan_and_no_approval() {
        let seen = explain(default_rules(), &screen("plan-ready-to-code-real.txt"));
        assert_eq!(seen.rule().map(|r| r.id.as_str()), Some("plan"));
        assert_eq!(seen.approval(), None);
        assert!(!seen.blocks_chat_input());
        assert!(auto_or_manual(&seen));
    }

    #[test]
    fn the_bypass_plan_and_an_approval_get_no_plan_buttons() {
        let old = explain(default_rules(), &screen("plan-wide-real.txt"));
        assert_eq!(old.rule().map(|r| r.id.as_str()), Some("plan"));
        assert!(!auto_or_manual(&old));
        let approval = explain(default_rules(), &screen("approval-bash-tip.txt"));
        assert!(approval.approval().is_some());
        assert!(!auto_or_manual(&approval));
    }
}
