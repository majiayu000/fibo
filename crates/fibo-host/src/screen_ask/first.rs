//! What a CLI asks before any conversation besides trusting the folder: to update itself, to
//! have changed hooks reviewed.
use super::{filled, trust_screen};
use fibo_core::model::Agent;

/// An Agent asking whether to update itself, before any conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateScreen {
    pub agent: Agent,
    pub question: String,
}

/// That picker when it is the last thing on the screen, as the CLI that draws it says.
pub fn update_screen(tail: &str) -> Option<UpdateScreen> {
    let lines = &filled(tail)[..];
    Agent::all()
        .into_iter()
        .find_map(|agent| crate::agents::adapter(agent).update_screen(lines))
}

/// An Agent asking to have its new or changed hooks reviewed, before any conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HooksScreen {
    pub agent: Agent,
    pub question: String,
}

/// That menu when it is the last thing on the screen, as the CLI that draws it says.
pub fn hooks_screen(tail: &str) -> Option<HooksScreen> {
    let lines = &filled(tail)[..];
    Agent::all()
        .into_iter()
        .find_map(|agent| crate::agents::adapter(agent).hooks_screen(lines))
}

/// Whether keys typed now could trust hooks: that menu, or a page reviewing them.
pub fn hooks_open(tail: &str) -> bool {
    hooks_screen(tail).is_some() || {
        let lines = &filled(tail)[..];
        (Agent::all().into_iter()).any(|agent| crate::agents::adapter(agent).hooks_page(lines))
    }
}

/// Whether the screen asks any of these, or to trust the folder.
pub fn first_ask(tail: &str) -> bool {
    trust_screen(tail).is_some() || update_screen(tail).is_some() || hooks_open(tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOOKS: [&str; 3] = [
        include_str!("../../tests/fixtures/screens/codex/hooks-real.txt"),
        include_str!("../../tests/fixtures/screens/codex/hooks-narrow44-real.txt"),
        include_str!("../../tests/fixtures/screens/codex/hooks-narrow30-real.txt"),
    ];

    #[test]
    fn codex_hooks_menu_is_read_at_every_width() {
        for screen in HOOKS {
            let h = hooks_screen(screen).unwrap_or_else(|| panic!("{screen}"));
            assert_eq!(h.agent, Agent::Codex);
            assert_eq!(h.question, "4 hooks are new or changed.");
            assert!(first_ask(screen) && hooks_open(screen));
            assert!(update_screen(screen).is_none() && trust_screen(screen).is_none());
        }
        // Its source's other wordings: one hook, and an error from trusting them.
        let one = HOOKS[0].replace("4 hooks are", "1 hook is");
        assert_eq!(
            hooks_screen(&one).unwrap().question,
            "1 hook is new or changed."
        );
        let failed = HOOKS[0].replace(
            "trust them.\n",
            "trust them.\n  Failed to trust hooks: config/batchWrite failed.\n",
        );
        assert!(hooks_screen(&failed).is_some());
    }

    #[test]
    fn what_only_looks_like_the_hooks_menu_is_not_one() {
        let busy = HOOKS[0]
            .replace("1. ", "   ")
            .replace("2. ", "   ")
            .replace("3. ", "   ")
            .replace("  enter confirm · esc skip\n", "");
        let answered = format!("{}\n› Ask Codex to do anything\n", HOOKS[0]);
        let other = HOOKS[0].replace("Continue without trusting", "Delete them");
        for screen in [busy, answered, other] {
            assert_eq!(hooks_screen(&screen), None, "{screen}");
        }
    }

    /// `t` on either page trusts: a message typed there must not reach it.
    #[test]
    fn the_pages_that_review_hooks_count_as_open() {
        let all = "  Hooks\n  ⚠ 4 hooks need review before they can run.\n  Stop  1  0  1\n\n  t trust all · enter review · esc close\n";
        let one = "  Stop hooks\n  Trust  New hook - review required\n\n  t trust · esc back\n";
        for page in [all, one] {
            assert!(hooks_open(page) && hooks_screen(page).is_none(), "{page}");
        }
        assert!(!hooks_open("• press t trust all · enter review\n› hi\n"));
    }
}
