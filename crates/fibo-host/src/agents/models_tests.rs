use super::*;
use serde_json::json;
use std::fs;

struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("fibo-models-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("cache/model-catalog")).unwrap();
        Self(dir)
    }
    fn write(&self, name: &str, value: &Value) {
        fs::write(self.0.join(name), value.to_string()).unwrap();
    }
    /// A catalog naming one model per `(id, section)`, as Claude Code 2.1.357 keeps it.
    fn catalog(&self, file: &str, fetched: u64, models: &[(&str, &str)]) {
        let models: Vec<Value> = (models.iter())
            .map(|(id, section)| {
                json!({ "id": id, "name": id.to_uppercase(), "section": section,
                    "description": "For work", "runtime": { "effort_levels": ["low", "high"] } })
            })
            .collect();
        self.write(
            &format!("cache/model-catalog/{file}"),
            &json!({ "version": 2, "fetchedAt": fetched, "catalog": { "surface": "cc",
                "state": { "model": "claude-in-use" },
                "config": { "models": models,
                    "provider_alias_targets": { "opus": { "default": "claude-opus-5-6" } } } } }),
        );
    }
    fn claude(&self) -> Models {
        claude_in(&self.0, &self.0.join(".claude.json"))
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn keys(m: &Models) -> Vec<&str> {
    m.list.iter().map(|m| m.key.as_str()).collect()
}

#[test]
fn claude_offers_the_newest_list_of_the_account_signed_in() {
    let d = Dir::new();
    d.write(
        ".claude.json",
        &json!({ "oauthAccount": { "organizationUuid": "org-a" } }),
    );
    d.catalog("org-a-1-cc.json", 10, &[("old", "main")]);
    d.catalog(
        "org-a-2-cc.json",
        20,
        &[("claude-opus-5-6", "main"), ("claude-opus-5", "overflow")],
    );
    // Another account's, the desktop app's, and what is no catalog.
    d.catalog("org-b-1-cc.json", 99, &[("theirs", "main")]);
    d.catalog("org-a-2-ccd.json", 99, &[("desktop", "main")]);
    d.write(
        "cache/model-catalog/org-a-2-cc.badges.json",
        &json!({ "fetchedAt": 99 }),
    );
    fs::write(d.0.join("cache/model-catalog/org-a-3-cc.json"), "{ half").unwrap();
    let got = d.claude();
    assert_eq!(keys(&got), ["claude-opus-5-6", "claude-opus-5"]);
    assert_eq!(got.list[0].label, "CLAUDE-OPUS-5-6");
    assert_eq!(got.list[0].efforts, ["low", "high"]);
    assert_eq!([got.list[0].older, got.list[1].older], [false, true]);
    assert_eq!(got.default.as_deref(), Some("claude-in-use"));
}

#[test]
fn claudes_default_is_what_its_settings_say_now() {
    let d = Dir::new();
    d.catalog("tok-1-cc.json", 1, &[("claude-opus-5-6", "main")]);
    for (said, want) in [
        ("opus", "claude-opus-5-6"),
        ("opus[1m]", "claude-opus-5-6"),
        ("claude-sonnet-5-6", "claude-sonnet-5-6"),
        ("default", "claude-in-use"),
    ] {
        d.write("settings.json", &json!({ "model": said }));
        assert_eq!(d.claude().default.as_deref(), Some(want), "{said}");
    }
}

#[test]
fn a_claude_without_a_list_still_offers_its_aliases() {
    let d = Dir::new();
    d.write("settings.json", &json!({ "model": "opus[1m]" }));
    let got = d.claude();
    assert_eq!(keys(&got), ["opus", "sonnet", "haiku", "fable"]);
    assert_eq!(got.default.as_deref(), Some("opus"));
}

#[test]
fn codex_offers_what_its_menu_lists_in_its_order() {
    let d = Dir::new();
    assert_eq!(codex_in(&d.0), Models::default(), "no list, no picker");
    let model = |slug: &str, visibility: &str, priority: i64| {
        json!({ "slug": slug, "display_name": slug.to_uppercase(), "description": "d",
            "visibility": visibility, "priority": priority,
            "supported_reasoning_levels": [{ "effort": "low" }, { "effort": "ultra" }] })
    };
    d.write(
        "models_cache.json",
        &json!({ "models": [
        model("gpt-b", "list", 3), model("gpt-hidden", "hide", 1), model("gpt-a", "list", 2),
    ] }),
    );
    let config = "# model = \"no\"\nmodel_provider = \"x\"\nmodel = \"gpt-b\" # mine\n[profiles.p]\nmodel = \"gpt-a\"\n";
    fs::write(d.0.join("config.toml"), config).unwrap();
    let got = codex_in(&d.0);
    assert_eq!(keys(&got), ["gpt-a", "gpt-b"]);
    assert_eq!(got.list[0].efforts, ["low", "ultra"]);
    assert_eq!(got.default.as_deref(), Some("gpt-b"));
    assert_eq!(codex_default("[profiles.p]\nmodel = \"gpt-a\"\n"), None);
}

#[test]
fn only_what_is_listed_reaches_the_command_line() {
    let model = |key: &str, efforts: &[&str]| Model {
        key: key.into(),
        label: key.into(),
        detail: String::new(),
        efforts: efforts.iter().map(|e| (*e).to_owned()).collect(),
        older: false,
    };
    let known = Models {
        list: vec![model("m-1", &["low", "high"]), model("m[1m]", &[])],
        default: Some("m-1".into()),
    };
    let of = |agent, model, effort| flags_of(agent, &known, model, effort).ok();
    let said = |s: &str| Some(s.to_owned());
    assert_eq!(
        of("claude", Some("m-1"), Some("high")),
        said(" --model m-1 --effort high")
    );
    assert_eq!(
        of("codex", Some("m-1"), Some("low")),
        said(" --model m-1 -c model_reasoning_effort=low")
    );
    // The shell would read the brackets as a pattern.
    let quoted = format!(" --model {}", fibo_platform::shell::quote("m[1m]"));
    assert_eq!(of("claude", Some("m[1m]"), None), Some(quoted));
    // On the default model, whose levels are known.
    assert_eq!(of("claude", None, Some("low")), said(" --effort low"));
    for (model, effort) in [
        (Some("m-1; rm -rf ~"), None),
        (Some("--dangerously-skip-permissions"), None),
        (Some("m-1"), Some("max")),
        (Some("m[1m]"), Some("low")),
        (None, Some("$(id)")),
    ] {
        assert!(
            of("claude", model, effort).is_none(),
            "{model:?} {effort:?}"
        );
    }
    assert!(
        flags("grok", Some("grok-4"), None).is_err(),
        "it lists none"
    );
    assert_eq!(flags("grok", None, None).unwrap(), "");
}
