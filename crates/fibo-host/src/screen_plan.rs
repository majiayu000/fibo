//! Claude's 「start on this plan?」 menu, when its options match the buttons a phone can
//! offer safely:
//! - Option 1 is auto mode (2.0: auto-accept edits), option 2 asks before each edit,
//!   option 3 modifies the plan -> `PlanMenu::AutoOrManual` (phone offers 2 and 1).
//! - Option 1 switches to bypass permissions, option 2 asks before each edit, option 3
//!   modifies the plan -> `PlanMenu::ManualOnly` (phone hides the bypass option 1 and
//!   offers only 2; older phones fall back to terminal ↑ ↓ Enter keys).
use crate::screen_rules::{option, Explained};
use fibo_core::content::PlanMenu;

/// Both CLIs use the same menu for every plan. Include the surrounding
/// transcript in the comparison even when the numbering does not change.
pub(crate) fn requires_context(seen: &Explained) -> bool {
    is_plan(seen) || seen.rule().is_some_and(|r| r.id == "implement_plan")
}

/// Codex 0.179 presents the names and descriptions in separate columns.
/// A disabled item can change shortcut numbering, so require the complete set.
pub(crate) fn codex_action(question: &str, lines: &[&str]) -> crate::agents::menus::Action {
    use crate::agents::menus::Action;
    let names = [
        "Yes, implement this plan",
        "Yes, clear context and implement",
        "No, stay in Plan mode",
    ];
    let mut options = lines.iter().filter_map(|s| option(s));
    if question == "Implement this plan?"
        && names.iter().enumerate().all(|(index, name)| {
            options.next().is_some_and(|(_, n, label)| {
                n as usize == index + 1 && label.split("  ").next() == Some(*name)
            })
        })
        && options.next().is_none()
        && !lines
            .iter()
            .any(|line| line.contains("unavailable") || line.contains("No approved plan"))
    {
        Action::Choices(names.into_iter().map(String::from).collect())
    } else {
        Action::ViewOnly
    }
}

pub(crate) fn is_plan(seen: &Explained) -> bool {
    seen.rule()
        .is_some_and(|r| matches!(r.id.as_str(), "plan" | "plan-keep-planning"))
}

/// Present only the body bounded by the current plan's own separators.
pub(crate) fn body(tail: &str) -> Option<String> {
    let (_, shown) = tail.rsplit_once("Here is Claude's plan:")?;
    let mut lines = shown
        .lines()
        .map(str::trim_end)
        .skip_while(|l| l.is_empty());
    let separator = |line: &str| line.trim().starts_with("╌╌╌");
    if !separator(lines.next()?) {
        return None;
    }
    let mut body = Vec::new();
    for line in lines {
        if separator(line) {
            let text = body.join("\n").trim().to_owned();
            return (!text.is_empty()).then_some(text);
        }
        body.push(line);
    }
    None
}

/// Classifies Claude's plan-confirmation menu on screen for safe phone buttons.
pub fn auto_or_manual(seen: &Explained) -> PlanMenu {
    let Some(hit) = seen.found.as_ref().ok() else {
        return PlanMenu::None;
    };
    if !is_plan(seen) {
        return PlanMenu::None;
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
    let has_change = hit
        .evidence
        .iter()
        .filter_map(|l| option(l))
        .any(|(_, k, text)| {
            let text = text.to_lowercase();
            k == 3
                && (text.contains("tell claude what to change")
                    || text.contains("no, keep planning"))
        });
    if !says(2, &["manually approve"]) || !has_change {
        return PlanMenu::None;
    }
    // 2.0's option 1 was 「Yes, and auto-accept edits」: the same hand-over, edits unasked.
    if says(1, &["auto mode"]) || says(1, &["auto-accept edits"]) {
        PlanMenu::AutoOrManual
    } else if says(1, &["bypass permissions"]) {
        PlanMenu::ManualOnly
    } else {
        PlanMenu::None
    }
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
        assert_eq!(auto_or_manual(&seen), PlanMenu::AutoOrManual);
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
        assert_eq!(auto_or_manual(&seen), PlanMenu::AutoOrManual);
    }

    /// When Claude allows bypass permissions, option 1 switches to BYPASS PERMISSIONS while
    /// option 2 still asks before edits and option 3 changes the plan (2026-12-10 walk).
    #[test]
    fn bypass_plan_keeps_only_manual_start_and_change_plan() {
        for name in ["plan-wide-real.txt", "plan-narrow-real.txt"] {
            let seen = explain(default_rules(), &screen(name));
            assert_eq!(seen.rule().map(|r| r.id.as_str()), Some("plan"), "{name}");
            assert_eq!(seen.approval(), None, "{name}");
            assert_eq!(auto_or_manual(&seen), PlanMenu::ManualOnly, "{name}");
        }
        let bypass_2_0 = screen("plan-keep-planning-2.0.txt").replace(
            "Yes, and auto-accept edits",
            "Yes, and switch to BYPASS PERMISSIONS",
        );
        let seen_2_0 = explain(default_rules(), &bypass_2_0);
        assert_eq!(
            seen_2_0.rule().map(|r| r.id.as_str()),
            Some("plan-keep-planning")
        );
        assert_eq!(auto_or_manual(&seen_2_0), PlanMenu::ManualOnly);
    }

    #[test]
    fn approval_and_unexpected_plan_options_get_no_plan_buttons() {
        let approval = explain(default_rules(), &screen("approval-bash-tip.txt"));
        assert!(approval.approval().is_some());
        assert_eq!(auto_or_manual(&approval), PlanMenu::None);

        let unknown_opt1 = screen("plan-wide-real.txt").replace(
            "Yes, and switch to BYPASS PERMISSIONS (no further prompts) for this session",
            "Yes, something unexpected",
        );
        assert_eq!(
            auto_or_manual(&explain(default_rules(), &unknown_opt1)),
            PlanMenu::None
        );

        let missing_manual = screen("plan-wide-real.txt")
            .replace("Yes, manually approve edits", "Yes, do something else");
        assert_eq!(
            auto_or_manual(&explain(default_rules(), &missing_manual)),
            PlanMenu::None
        );
    }
}
