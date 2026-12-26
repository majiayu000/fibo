//! How each CLI asks to be trusted with a folder, to update itself, or to have hooks
//! reviewed, before any conversation. Every part must be there. Claude Code numbers nothing and starts on 「No, exit」, so Enter alone would quit.
//! Real screens: Claude Code 2.1.318 (2.1.337 inside a repository not yet trusted) and 2.1.358, Codex 0.166 and 0.169 (macOS); Codex's first-run and
//! Windows footers are from its 0.167 source (`tui/src/onboarding/trust_directory.rs`).
use crate::screen_ask::{HooksScreen, TrustScreen, UpdateScreen};
use fibo_core::model::Agent;

fn cursor(line: &str) -> bool {
    line.starts_with(['❯', '›', '>'])
}
fn plain(line: &str) -> &str {
    line.trim_start_matches(['❯', '›', '>', ' '])
}
fn option<'a>(lines: &[&'a str], text: &str) -> Option<&'a str> {
    lines.iter().copied().find(|l| plain(l) == text)
}
/// A long folder can wrap before the first line of the question.
fn folder(lines: &[&str], label: &str, question: &str) -> Option<String> {
    let start = lines.iter().rposition(|l| *l == label)? + 1;
    let rest = &lines[start..];
    let end = rest.iter().position(|l| l.starts_with(question))?;
    (end > 0).then(|| rest[..end].concat())
}
/// The words from the line opening with `first` up to its menu or a line opening with `stop`.
fn words(lines: &[&str], first: &str, stop: &[&str]) -> Option<String> {
    let at = lines.iter().position(|l| l.starts_with(first))?;
    let end = lines[at..].iter().position(|l| {
        stop.iter().any(|s| l.starts_with(s)) || cursor(l) || plain(l).starts_with("1. ")
    })?;
    Some(lines[at..at + end].join(" "))
}

pub(super) fn claude(lines: &[&str]) -> Option<TrustScreen> {
    if !lines
        .last()?
        .eq_ignore_ascii_case("Enter to confirm · Esc to cancel")
    {
        return None;
    }
    option(lines, "No, exit")?;
    if let Some(short) = claude_short(lines) {
        return Some(short);
    }
    // Inside a repository not yet trusted, yes trusts the whole repository and says so.
    let yes = option(lines, "Yes, I trust this folder")
        .or_else(|| option(lines, "Yes, I trust this folder and its repository"))?;
    let mut question = words(
        lines,
        "Quick safety check:",
        &["Claude Code'll", "Security guide"],
    )?;
    if let Some(repo) = words(
        lines,
        "This folder is part of the repository at:",
        &["No, exit"],
    ) {
        question = format!("{question} {repo}");
    }
    Some(TrustScreen {
        agent: Agent::Claude,
        question,
        folder: folder(lines, "Accessing workspace:", "Quick safety check:")?,
        on_yes: cursor(yes),
        toward_yes: "down",
    })
}

/// Claude Code 2.1.358 asks in one line, of the folder or of the repository it is in.
fn claude_short(lines: &[&str]) -> Option<TrustScreen> {
    const RUNS: &str = "Files here can run code without asking.";
    const FROM: &str = "Opened from ";
    let (ask, yes) = [
        ("Trust this folder?", "Yes, I trust this folder"),
        ("Trust this repository?", "Yes, I trust this repository"),
    ]
    .into_iter()
    .find_map(|(ask, yes)| {
        lines
            .contains(&ask)
            .then(|| option(lines, yes).map(|y| (ask, y)))?
    })?;
    words(lines, RUNS, &[])?;
    // A worktree names its repository, then where it was opened.
    let from = words(lines, FROM, &[RUNS]);
    let folder = folder(lines, ask, if from.is_some() { FROM } else { RUNS })?;
    let question = [Some(ask), from.as_deref(), Some(RUNS)];
    Some(TrustScreen {
        agent: Agent::Claude,
        question: question.into_iter().flatten().collect::<Vec<_>>().join(" "),
        folder,
        on_yes: cursor(yes),
        toward_yes: "down",
    })
}

/// What Esc does on Codex's prompt, as its footer ends: back to the Agent Command Center
/// (the daemon's prompt), quit (the first-run one, the only one on Windows), or keep the
/// task's folder (changing folders inside a task).
const CODEX_ESC: [&str; 3] = ["esc back", "esc quit", "esc cancel"];

pub(super) fn codex(lines: &[&str]) -> Option<TrustScreen> {
    // `enter continue · esc back`, or on Windows `enter continue and create sandbox · esc
    // quit`, which a narrow screen wraps onto a second line.
    let at = lines
        .iter()
        .rposition(|l| l.starts_with("enter continue"))?;
    let footer = lines[at..].join(" ");
    // Codex 0.179 shows a separate quit shortcut after Esc's action.
    let footer = footer.strip_suffix(" · ⌃c quit").unwrap_or(&footer);
    if lines.len() - at > 2 || !CODEX_ESC.iter().any(|esc| footer.ends_with(esc)) {
        return None;
    }
    let yes = option(lines, "1. Trust and continue")?;
    Some(TrustScreen {
        agent: Agent::Codex,
        question: words(lines, "Trust this folder?", &[])?,
        folder: folder(lines, "Folder access", "Trust this folder?")?,
        on_yes: cursor(yes),
        toward_yes: "up",
    })
}

/// Codex's 「Update available」 picker at start, when a newer release is out: it waits for a
/// key before anything else. Real screens: Codex 0.169 at 100, 40 and 27 columns (11-24);
/// its source is `tui/src/update_prompt.rs`. On a narrow screen every part may wrap: the
/// question right after its 「·」, the command in option 1, option 3 and the footer.
pub(super) fn codex_update(lines: &[&str]) -> Option<UpdateScreen> {
    let at = lines
        .iter()
        .rposition(|l| l.starts_with("enter continue"))?;
    if lines.len() - at > 2 || lines[at..].join(" ") != "enter continue · esc skip" {
        return None;
    }
    let options = &lines[..at];
    let update = options
        .iter()
        .rposition(|l| plain(l).starts_with("1. Update now"))?;
    let choices: Vec<&str> = options[update..].iter().map(|l| plain(l)).collect();
    if !choices
        .join(" ")
        .ends_with(" 2. Skip 3. Skip until next version")
    {
        return None;
    }
    Some(UpdateScreen {
        agent: Agent::Codex,
        question: words(&lines[..update], "Update available ·", &["Release notes:"])?,
    })
}

/// Codex's 「Hooks need review」 menu at start, when a plugin's hooks are new or changed: every
/// new conversation stops there until they are reviewed. Real screens: Codex 0.179 at 100, 44
/// and 30 columns (12-24); its source is `tui/src/startup_hooks_review.rs`, which draws no
/// numbers and no footer while it is trusting them, so that is not this menu.
pub(super) fn codex_hooks(lines: &[&str]) -> Option<HooksScreen> {
    let at = lines.iter().rposition(|l| l.starts_with("enter confirm"))?;
    if lines.len() - at > 2 || lines[at..].join(" ") != "enter confirm · esc skip" {
        return None;
    }
    let options = &lines[..at];
    let first = options
        .iter()
        .rposition(|l| plain(l) == "1. Review hooks")?;
    let choices: Vec<&str> = options[first..].iter().map(|l| plain(l)).collect();
    if choices.join(" ")
        != "1. Review hooks 2. Trust all and continue 3. Continue without trusting (hooks won't run)"
    {
        return None;
    }
    let from = (options[..first].iter()).rposition(|l| *l == "Hooks need review")?;
    let words = options[from + 1..first].join(" ");
    let count = &words[..=words.find('.')?];
    (count.contains(" new or changed")).then(|| HooksScreen {
        agent: Agent::Codex,
        question: count.to_owned(),
    })
}

/// The pages behind it and behind `/hooks`: `t` trusts all, or the one selected.
pub(super) fn codex_hooks_page(lines: &[&str]) -> bool {
    let footer = lines[lines.len().saturating_sub(2)..].join(" ");
    (footer.contains("t trust all · ") && footer.ends_with("esc close"))
        || (footer.contains("t trust · ") && footer.ends_with("esc back"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen_ask::trust_screen;

    /// Claude Code 2.1.358's shorter prompt: unread, an Agent handed work in a new folder
    /// showed no state at all, and `fibo key` could have trusted it.
    #[test]
    fn claudes_short_trust_prompt_is_read_too() {
        let fixture = |name: &str| {
            let path = format!(
                "{}/tests/fixtures/screens/claude/{name}.txt",
                env!("CARGO_MANIFEST_DIR")
            );
            std::fs::read_to_string(path).unwrap()
        };
        let plain = fixture("trust-short-real");
        let t = trust_screen(&plain).unwrap();
        assert_eq!(
            (t.agent, t.folder.as_str(), t.on_yes, t.toward_yes),
            (Agent::Claude, "/Users/x/t/new-folder", false, "down")
        );
        assert_eq!(
            t.question,
            "Trust this folder? Files here can run code without asking."
        );
        let moved = plain
            .replace("❯ No, exit", "  No, exit")
            .replace("  Yes, I trust", "❯ Yes, I trust");
        assert!(trust_screen(&moved).unwrap().on_yes);
        let tree = trust_screen(&fixture("trust-short-worktree-real")).unwrap();
        assert_eq!(tree.folder, "/Users/x/t/repo");
        assert_eq!(
            tree.question,
            "Trust this repository? Opened from /Users/x/t/repo-tree Files here can run code without asking."
        );
        for broken in [
            plain.replace("Trust this folder?", "Trust it?"),
            plain.replace("Yes, I trust this folder", "Yes"),
            plain.replace("Files here can run", "Files may run"),
            plain.replace("enter to confirm", "enter to go on"),
            format!("{plain}\n$ ls\n"),
        ] {
            assert_eq!(trust_screen(&broken), None, "{broken}");
        }
    }
}
