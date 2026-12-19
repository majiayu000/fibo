use super::*;
#[test]
fn every_registered_cli_has_valid_bundled_rules() {
    for agent in Agent::all() {
        let rules = bundled(agent);
        assert!(!rules.rules.is_empty(), "{}", agent.key());
    }
    assert_eq!(default_rules().id, "claude");
}
#[test]
fn an_override_wins_only_when_it_reads_and_validates() {
    let dir = std::env::temp_dir().join(format!("fibo-rules-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("screen-rules")).unwrap();
    let agent = Agent::all()[0];
    let stem = agent.key().to_lowercase();
    let file = dir.join("screen-rules").join(format!("{stem}.json"));
    assert!(load_override(agent, &dir).is_none(), "no file, no override");

    assert_eq!(active(agent, Some(&dir)).source, Source::Bundled);

    std::fs::write(&file, b"\xff\xfe{}").unwrap();
    let err = load_override(agent, &dir).unwrap().unwrap_err();
    assert!(err.contains(&file.display().to_string()), "{err}");

    std::fs::write(&file, "{ not json").unwrap();
    assert!(load_override(agent, &dir).unwrap().is_err());
    // A broken file is reported and the bundled rules read the screen.
    let fallback = active(agent, Some(&dir));
    assert_eq!(fallback.source, Source::Bundled);
    assert_eq!(fallback.version, bundled(agent).version);
    let wrong_state = format!(
        r#"{{"id":"{stem}","version":"1","bottom_lines":16,"rules":[{{"id":"x","name":"x","state":"working","anchor":{{"contains":["a"]}},"menu":{{"side":"below"}},"ask":"anchor"}}]}}"#
    );
    std::fs::write(&file, wrong_state).unwrap();
    let err = load_override(agent, &dir).unwrap().unwrap_err();
    assert!(err.contains("state"), "{err}");

    // A valid override that also refuses screens showing a transcript viewer.
    let text = crate::agents::DEFAULT_SCREEN_RULES
        .replace("\"id\": \"claude\"", &format!("\"id\": \"{stem}\""))
        .replace("\"version\": \"2026.12.19.1\"", "\"version\": \"test.1\"")
        .replace(
            "\"not\": [",
            "\"not\": [{ \"contains\": [\"Showing detailed transcript\"] },",
        );
    std::fs::write(&file, text).unwrap();
    let rules = Arc::new(active(agent, Some(&dir)));
    assert_eq!(rules.version, "test.1");
    assert_eq!(rules.source, Source::Override(file.clone()));
    let approval = "Do you want to proceed?\n❯ 1. Yes\n  2. No\n";
    assert!(explain(Arc::clone(&rules), approval).waiting());
    let viewer = format!("{approval}showing detailed transcript · ctrl+o to toggle\n");
    let e = explain(Arc::clone(&rules), &viewer);
    assert!(!e.waiting());
    assert!(matches!(&e.found, Err(m) if matches!(m[2], Miss::Excluded(_))));
    assert!(e.fallback().contains("排除行"), "{}", e.fallback());
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn a_match_names_its_rule_and_lines_and_a_miss_says_why() {
    let rules = default_rules();
    let e = explain(
        Arc::clone(&rules),
        "⏺ Bash(ls)\n│ Do you want to proceed? │\n│ ❯ 1. Yes │\n│   2. No │\n",
    );
    assert_eq!(e.rule().map(|r| r.id.as_str()), Some("approval"));
    assert_eq!(
        e.found.as_ref().unwrap().evidence,
        ["Do you want to proceed?", "❯ 1. Yes", "2. No"]
    );
    assert_eq!(
        e.detail(),
        "规则：approval 审批（claude 内置 2026.12.19.1）\n看到：Do you want to proceed? / ❯ 1. Yes / 2. No"
    );
    let idle = explain(Arc::clone(&rules), "$ ls\nsrc\n$ ");
    assert_eq!(
        idle.fallback(),
        "没认出提问框（底部没有计划或审批或选择题的提示；规则 claude 内置 2026.12.19.1）"
    );
    let answered = explain(
        Arc::clone(&rules),
        "Do you want to proceed?\n❯ 1. Yes\n  2. No\n⏺ Bash(ls)\n  ⎿ a\n  ⎿ b\n  ⎿ c\n  ⎿ d\n",
    );
    assert!(
        answered.fallback().contains("审批——选项下面还有输出"),
        "{}",
        answered.fallback()
    );
    let report = answered.to_json();
    let approval = report["misses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["rule"] == "approval")
        .unwrap();
    assert_eq!(approval["reason"], "output_after_menu");
}
/// The phone's 「总是允许」 on real menus: Codex's letter, Claude Code's number, and
/// nothing on a menu without such an option.
#[test]
fn always_takes_the_dont_ask_again_option_or_nothing() {
    let screen = |cli: &str, name: &str| {
        let path = format!(
            "{}/tests/fixtures/screens/{cli}/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(path).unwrap()
    };
    let codex = explain(
        bundled(Agent::Codex),
        &screen("codex", "approval-cargo-test.txt"),
    );
    assert_eq!(codex.always_key().as_deref(), Some("a"));
    let bash = explain(default_rules(), &screen("claude", "approval-bash.txt"));
    assert_eq!(bash.always_key().as_deref(), Some("2"));
    let write = explain(default_rules(), &screen("claude", "approval-write-r9.txt"));
    assert_eq!(write.always_key().as_deref(), Some("2"));
    let plain = explain(
        default_rules(),
        "Do you want to proceed?\n❯ 1. Yes\n  2. No\n",
    );
    assert!(plain.approval().is_some());
    assert_eq!(plain.always_key(), None);
    let idle = explain(default_rules(), "$ ls\n");
    assert_eq!(idle.always_key(), None);
    // Handing over every later prompt is not 「不再询问这一条」, whatever it says.
    let auto = explain(
        default_rules(),
        "Do you want to proceed?\n❯ 1. Yes\n  2. Yes, and switch to auto mode · don't ask again\n  3. No\n",
    );
    assert!(auto.approval().is_some());
    assert_eq!(auto.always_key(), None);
}

#[test]
fn invalidate_cache_replaces_cached_rules_without_leaking() {
    let before = bundled(Agent::Claude);
    let same = bundled(Agent::Claude);
    assert!(Arc::ptr_eq(&before, &same));
    invalidate_cache();
    let after = bundled(Agent::Claude);
    assert!(!Arc::ptr_eq(&before, &after));
}

#[test]
fn claude_multi_page_and_checkbox_prompts_cannot_be_answered_with_one_digit() {
    for (option, footer) in [
        ("[ ] Alpha", "space to toggle"),
        ("Yes", "←/→ to switch · enter to select"),
    ] {
        let menu = format!("Do you want to proceed?\n❯ 1. {option}\n2. Beta\n↑/↓ to navigate · {footer} · esc to cancel");
        let seen = explain(default_rules(), &menu);
        assert!(seen.display_only(), "{footer}");
        assert!(seen.approval().is_none());
    }
    let yes = "Do you want to proceed?\n❯ 1. Yes\n2. No\n↑/↓ to navigate · enter to select · esc to cancel";
    assert_eq!(explain(default_rules(), yes).rule().unwrap().id, "choice");
}
