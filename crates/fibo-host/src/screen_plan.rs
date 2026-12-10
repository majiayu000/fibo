//! Claude's 「start on this plan?」 menu, when its options are the ones a phone offers as
//! two buttons: 1 starts and switches to auto mode (2.0: auto-accepts edits), 2 starts and
//! asks before each edit.
//! 2.1.332's option 1 switched to bypass permissions instead, so its menu gets no buttons
//! and keeps the terminal keys it had.
use crate::screen_rules::{option, Explained};

/// The screen shows the plan menu whose option 1 is auto mode and option 2 asks before edits.
pub fn auto_or_manual(seen: &Explained) -> bool {
    let Some(hit) = seen.found.as_ref().ok() else {
        return false;
    };
    if seen
        .rule()
        .is_none_or(|r| !matches!(r.id.as_str(), "plan" | "plan-keep-planning"))
    {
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
    // 2.0's option 1 was 「Yes, and auto-accept edits」: the same hand-over, edits unasked.
    (says(1, &["auto mode"]) || says(1, &["auto-accept edits"])) && says(2, &["manually approve"])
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

    /// 2.0 also asked 「Would you like to proceed?」, with 「No, keep planning」 as its 3 and
    /// 「Yes, and auto-accept edits」 as its 1; read as an approval, 允许 auto-accepted edits.
    #[test]
    fn the_keep_planning_plan_of_2_0_is_a_plan_and_no_approval() {
        let seen = explain(default_rules(), &screen("plan-keep-planning-2.0.txt"));
        assert_eq!(
            seen.rule().map(|r| r.id.as_str()),
            Some("plan-keep-planning")
        );
        assert_eq!(seen.approval(), None);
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
