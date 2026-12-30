//! What 总管 is told, and the folder it runs in: its rules, written by Fibo at every start,
//! and the user's own beside them, which Fibo only creates.
use fibo_core::i18n::{self, Lang};
use fibo_core::model::MANAGER_RULES as MINE;
use fibo_platform::fs;
use std::io;
use std::path::{Path, PathBuf};

/// `fibo --skill manager`: the same rules, to read.
pub fn rules() -> &'static str {
    match i18n::lang() {
        Lang::Zh => include_str!("rules.md"),
        Lang::En => include_str!("rules_en.md"),
    }
}
fn mine() -> &'static str {
    match i18n::lang() {
        Lang::Zh => include_str!("mine.md"),
        Lang::En => include_str!("mine_en.md"),
    }
}
/// Fibo's own commands 总管 works with. Its CLI runs them without asking each time, in this
/// folder only; `close`, `split`, `key` and `send` still ask as that CLI is set to. What the
/// user has to be asked, Fibo asks (`control/handoff.rs`): no CLI's own rules can say when,
/// and each says it another way.
const COMMANDS: [&str; 10] = [
    "spaces", "list", "read", "wait", "events", "step", "todo", "run", "prompt", "handoff",
];
/// How to write them, for a CLI that asks before a command it was not told of.
const HELP: [&str; 3] = ["--help", "--skill", "--version"];

fn claude_settings() -> String {
    let allow: Vec<String> = COMMANDS
        .into_iter()
        .chain(HELP)
        .map(|c| format!("Bash(fibo {c}:*)"))
        .collect();
    let settings = serde_json::json!({ "permissions": { "allow": allow } });
    format!("{settings:#}\n")
}
fn codex_rules() -> String {
    let commands: Vec<&str> = COMMANDS.into_iter().chain(HELP).collect();
    let commands = serde_json::json!(commands);
    format!(
        r#"prefix_rule(
    pattern = ["fibo", {commands}],
    decision = "allow",
)
"#
    )
}

/// Writes 总管's folder in the runtime directory `root`; its real path. Its rules are written
/// again each time, so they are the ones of the Fibo that runs; the user's stay as they are.
pub fn write_folder(root: &Path) -> io::Result<PathBuf> {
    let folder = root.join("manager");
    for dir in [
        folder.clone(),
        folder.join(".claude"),
        folder.join(".codex/rules"),
    ] {
        fs::create_private_dir(&dir)?;
    }
    let claude = format!("{}\n@{MINE}\n", rules());
    // Every CLI but Claude Code reads AGENTS.md, which has no way to take another file in.
    let written: [(&str, &str); 4] = [
        ("CLAUDE.md", &claude),
        ("AGENTS.md", rules()),
        (".claude/settings.json", &claude_settings()),
        (".codex/rules/fibo.rules", &codex_rules()),
    ];
    for (name, text) in written {
        let path = folder.join(name);
        if std::fs::read(&path).is_ok_and(|now| now == text.as_bytes()) {
            continue;
        }
        fs::write_private(&path, text.as_bytes())?;
    }
    let own = folder.join(MINE);
    if !own.exists() {
        fs::write_private(&own, mine().as_bytes())?;
    }
    fs::canonical(&folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_rules_follow_fibo_and_the_users_own_stay() {
        let root = std::env::temp_dir().join(format!("kl-mgr-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let folder = write_folder(&root).unwrap();
        let read = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap();
        assert!(read("CLAUDE.md").ends_with("\n@mine.md\n"));
        assert_eq!(read("AGENTS.md"), rules());
        let settings: serde_json::Value =
            serde_json::from_str(&read(".claude/settings.json")).unwrap();
        let allow = settings["permissions"]["allow"].as_array().unwrap();
        assert!(allow.iter().any(|a| a == "Bash(fibo run:*)"));
        assert!(!allow.iter().any(|a| a.as_str().unwrap().contains("close")));
        assert!(allow.iter().any(|a| a == "Bash(fibo prompt:*)"));
        // Fibo asks before an answer for the user, so no CLI has to: Codex never asking
        // refused every message to a conversation (2026-12-30).
        assert_eq!(settings["permissions"]["ask"], serde_json::Value::Null);
        let codex = read(".codex/rules/fibo.rules");
        for command in COMMANDS {
            assert!(allow
                .iter()
                .any(|a| *a == format!("Bash(fibo {command}:*)")));
            assert!(codex.contains(&format!("{command:?}")), "{command}");
        }
        assert!(codex.matches("decision").count() == 1 && codex.contains(r#""allow""#));
        assert!(!codex.contains("close") && !codex.contains("\"send\""));

        std::fs::write(folder.join("AGENTS.md"), "an older Fibo's").unwrap();
        std::fs::write(folder.join(MINE), "只用 Codex 改代码").unwrap();
        assert_eq!(write_folder(&root).unwrap(), folder);
        assert_eq!(read("AGENTS.md"), rules());
        assert_eq!(read(MINE), "只用 Codex 改代码");
        std::fs::remove_dir_all(root).unwrap();
    }
}
