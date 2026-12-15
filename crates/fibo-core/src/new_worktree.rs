//! Where a session's own git worktree goes and what its branch is called (#600,
//! docs/worktree-sessions/spec.md): beside the repository in `<repo>.worktrees/<name>`, on a
//! new `fibo/<name>` branch. The host makes it; every entry (window, `fibo run`, phone)
//! names it here.
use std::path::{Path, PathBuf};

/// Marks a branch Fibo made for a session, so cleanup can tell it from the user's own.
pub const BRANCH_PREFIX: &str = "fibo/";
/// The name when a title leaves nothing usable.
const FALLBACK: &str = "session";
const MAX_CHARS: usize = 40;

/// Pick once per untitled launch so the dialog can keep its preview stable.
/// The host handles collisions the same way as for a user-supplied name.
pub fn random_name() -> String {
    const ADJECTIVES: [&str; 16] = [
        "amber", "blue", "calm", "coral", "dawn", "dusty", "golden", "green", "lucky", "misty",
        "quiet", "red", "silver", "snowy", "sunny", "swift",
    ];
    const ANIMALS: [&str; 16] = [
        "bear", "cat", "crane", "deer", "duck", "falcon", "fox", "hare", "koala", "lynx", "otter",
        "owl", "panda", "seal", "tiger", "whale",
    ];
    let id = uuid::Uuid::new_v4().as_bytes()[0] as usize;
    format!("{}-{}", ADJECTIVES[id >> 4], ANIMALS[id & 15])
}

/// A branch- and folder-safe name from a to-do title or a task's first sentence: letters
/// and digits in any script, everything else one `-`. Never empty.
pub fn name(title: &str) -> String {
    let first = title
        .split(['\n', '。', '！', '？', '!', '?'])
        .next()
        .unwrap_or_default();
    let mut out = String::new();
    for c in first.chars() {
        if out.chars().count() >= MAX_CHARS {
            break;
        }
        if c.is_alphanumeric() || c == '_' {
            out.extend(c.to_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        FALLBACK.to_owned()
    } else {
        out.to_owned()
    }
}

/// The folder holding a repository's session worktrees: `<parent>/<repo>.worktrees`, outside
/// the repository so nothing has to be ignored. `main_root` is the main worktree's folder.
pub fn folder(main_root: &Path) -> Option<PathBuf> {
    let repo = main_root.file_name()?.to_string_lossy();
    Some(main_root.parent()?.join(format!("{repo}.worktrees")))
}

/// The `n`-th place to try (0 first): `name`, then `name-2`, `name-3`… A taken folder or
/// branch moves on to the next; nothing existing is reused or overwritten.
pub fn candidate(folder: &Path, name: &str, n: usize) -> (PathBuf, String) {
    let name = match n {
        0 => name.to_owned(),
        n => format!("{name}-{}", n + 1),
    };
    (folder.join(&name), format!("{BRANCH_PREFIX}{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_names_are_two_readable_words_and_survive_normalization() {
        let generated = random_name();
        let (first, second) = generated.split_once('-').unwrap();
        for word in [first, second] {
            assert!(!word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase()));
        }
        assert_eq!(name(&generated), generated);
    }

    #[test]
    fn names_keep_words_in_any_script_and_drop_the_rest() {
        assert_eq!(name("Fix the login page"), "fix-the-login-page");
        assert_eq!(name("修登录页。然后再看别的"), "修登录页");
        assert_eq!(name("  ..feat: a/b~c^d:e  "), "feat-a-b-c-d-e");
        assert_eq!(name("v0.1.lock"), "v0-1-lock");
        assert_eq!(name("…"), "session");
        assert_eq!(name(""), "session");
        assert_eq!(name(&"a".repeat(90)).len(), 40);
    }

    #[test]
    fn places_sit_beside_the_repository_and_count_up() {
        let folder = folder(Path::new("/code/fibo")).unwrap();
        assert_eq!(folder, Path::new("/code/fibo.worktrees"));
        assert_eq!(
            candidate(&folder, "fix", 0),
            (folder.join("fix"), "fibo/fix".to_owned())
        );
        assert_eq!(
            candidate(&folder, "fix", 1),
            (folder.join("fix-2"), "fibo/fix-2".to_owned())
        );
        assert_eq!(super::folder(Path::new("/")), None);
    }
}
