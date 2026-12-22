use super::*;

fn tmp(name: &str) -> PathBuf {
    // A parent of its own: a plugin's records live beside the plugins directory.
    let root = std::env::temp_dir().join(format!("kl-plugin-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let d = root.join("at");
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn plugin(root: &Path, dir: &str, manifest: &str, files: &[(&str, &str)]) {
    let d = root.join(dir);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("plugin.json"), manifest).unwrap();
    for (f, body) in files {
        let p = d.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
}

#[test]
fn a_bad_plugin_is_reported_and_the_rest_load() {
    let root = tmp("discover");
    plugin(
        &root,
        "a-aider",
        r#"{"api":1,"id":"aider","name":"Aider","provides":["agent"]}"#,
        &[("agent.json", "{}"), ("agents/extra.json", "{}")],
    );
    plugin(&root, "b-broken", "{not json", &[]);
    plugin(
        &root,
        "c-future",
        r#"{"api":2,"id":"future","name":"F","provides":["agent"]}"#,
        &[("agent.json", "{}")],
    );
    plugin(
        &root,
        "d-empty",
        r#"{"api":1,"id":"empty","name":"E","provides":["agent"]}"#,
        &[],
    );
    plugin(
        &root,
        "e-dup",
        r#"{"api":1,"id":"aider","name":"Again","provides":["agent"]}"#,
        &[("agent.json", "{}")],
    );
    std::fs::create_dir_all(root.join("f-nomanifest")).unwrap();
    let found = discover(&root);
    let results: Vec<_> = found
        .iter()
        .map(|f| f.result.as_ref().map(|p| p.id.clone()))
        .collect();
    assert_eq!(results[0], Ok("aider".into()));
    assert!(results[1].as_ref().unwrap_err().contains("格式不对"));
    assert!(results[2].as_ref().unwrap_err().contains("api 2"));
    assert!(results[3].as_ref().unwrap_err().contains("没有它的文件"));
    assert!(results[4].as_ref().unwrap_err().contains("重名"));
    assert!(
        results[5]
            .as_ref()
            .unwrap_err()
            .contains("缺少 plugin.json")
    );
    let aider = found[0].result.as_ref().unwrap();
    let files = aider.files(Kind::Agent);
    assert_eq!(files.len(), 2);
    assert!(files[0].ends_with("agent.json"), "agent.json loads first");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn shipped_example_plugins_load() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    let found = discover(&root);
    assert!(found.len() >= 3);
    for f in &found {
        let p = f.result.as_ref().unwrap_or_else(|e| panic!("{e}: {f:?}"));
        let (_, actions) = crate::action::load(p.files(Kind::Actions));
        let (_, rules) = crate::rule::load(p.files(Kind::Rules));
        let (_, sidebar) = crate::sidebar::load(p.files(Kind::Sidebar));
        let (_, hooks) = crate::hook::load(p.files(Kind::Hooks));
        let (_, decorations) = crate::decoration::load(p.files(Kind::Decorations));
        let (_, effects) = crate::effect::load(p.files(Kind::Effects));
        let (_, quota) = crate::quota::load(p.files(Kind::Quota));
        let setup = crate::setup::load(p.files(Kind::Setup));
        for loaded in actions
            .iter()
            .chain(&rules)
            .chain(&sidebar)
            .chain(&hooks)
            .chain(&decorations)
            .chain(&effects)
            .chain(&quota)
            .chain(&setup)
        {
            assert!(loaded.result.is_ok(), "{loaded:?}");
        }
    }
}

#[test]
fn a_turned_off_plugin_is_listed_but_loads_nothing() {
    let root = tmp("switch");
    plugin(
        &root,
        "a-aider",
        r#"{"api":1,"id":"aider","name":"Aider","provides":["agent"]}"#,
        &[("agent.json", "{}")],
    );
    let file = switches(&root);
    let loaded = || discover(&root).pop().unwrap().result.unwrap();
    assert_eq!(
        loaded().files(Kind::Agent),
        [root.join("a-aider/agent.json")]
    );

    let saved = r#"["aider"]"#;
    std::fs::write(&file, saved).unwrap();
    assert_eq!(discover(&root).len(), 1, "the switch file is not a plugin");
    assert!(!loaded().enabled);
    assert!(loaded().files(Kind::Agent).is_empty());

    let broken = "not json";
    std::fs::write(&file, broken).unwrap();
    assert!(!loaded().enabled);
    assert!(loaded().files(Kind::Agent).is_empty());
    let why = disabled(&root).unwrap_err().to_string();
    assert!(why.contains("disabled.json"), "{why}");
    assert!(uninstall_in(&root, "aider", true).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), broken);
    assert!(root.join("a-aider/agent.json").is_file());

    std::fs::write(&file, saved).unwrap();
    assert!(!loaded().enabled);
    set_enabled_in(&root, "aider", true, false).unwrap();
    assert!(loaded().enabled);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn no_plugins_directory_is_no_plugins() {
    assert!(discover(Path::new("/nonexistent/mooring/plugins")).is_empty());
}

#[test]
fn a_plugin_for_a_newer_mooring_loads_what_this_one_knows() {
    let root = tmp("newer");
    plugin(
        &root,
        "a-mixed",
        r#"{"api":1,"id":"mixed","name":"M","provides":["actions","canvas"],"homepage":"x"}"#,
        &[("actions.json", "{}")],
    );
    plugin(
        &root,
        "b-only-new",
        r#"{"api":1,"id":"only-new","name":"N","provides":["canvas"]}"#,
        &[],
    );
    plugin(
        &root,
        "c-level",
        r#"{"api":1,"id":"level","name":"L","provides":["actions"],"mooring":99}"#,
        &[("actions.json", "{}")],
    );
    plugin(
        &root,
        "d-quota",
        r#"{"api":1,"id":"quota","name":"Q","provides":["quota"]}"#,
        &[("quota.json", "{}")],
    );
    let found = discover(&root);
    let mixed = found[0].result.as_ref().unwrap();
    assert_eq!(mixed.provides, [Kind::Actions]);
    assert_eq!(mixed.warnings.len(), 2, "{:?}", mixed.warnings);
    assert!(mixed.warnings[0].contains("canvas"));
    assert!(mixed.warnings[1].contains("homepage"));
    assert_eq!(mixed.level, 1);
    assert!(found[1].result.as_ref().unwrap_err().contains("更新 Fibo"));
    assert!(
        found[2]
            .result
            .as_ref()
            .unwrap_err()
            .contains("插件级别 99")
    );
    assert_eq!(
        found[3].result.as_ref().unwrap().level,
        2,
        "quota came in level 2"
    );
    let _ = std::fs::remove_dir_all(&root);
}

fn with_setup(root: &Path, id: &str, setup: &str, teardown: &str) {
    plugin(
        root,
        id,
        &format!(r#"{{"api":1,"id":"{id}","name":"x","provides":["setup"],"touches":["~/.x"]}}"#),
        &[(
            "setup.json",
            &format!(r#"{{"api":1,"setup":"{setup}","teardown":"{teardown}"}}"#),
        )],
    );
}

/// A broken teardown must not trap a plugin: asked plainly it stays and says why, forced
/// it goes and says what may be left.
#[test]
fn a_failing_teardown_can_be_overruled() {
    let config = tmp("stuck");
    let plugins = dir(&config);
    std::fs::create_dir_all(&plugins).unwrap();
    with_setup(&plugins, "stuck", "true", "exit 3");
    let err = set_enabled_in(&plugins, "stuck", false, false).unwrap_err();
    assert!(err.contains("退出码 3"), "{err}");
    assert!(!turned_off(&plugins, "stuck"));
    let warned = set_enabled_in(&plugins, "stuck", false, true)
        .unwrap()
        .unwrap();
    assert!(warned.contains("~/.x"), "{warned}");
    assert!(turned_off(&plugins, "stuck"));
    // Back on: its setup runs, and uninstalling meets the same teardown.
    assert_eq!(set_enabled_in(&plugins, "stuck", true, false), Ok(None));
    assert!(
        uninstall_in(&plugins, "stuck", false)
            .unwrap_err()
            .contains("没有卸载")
    );
    assert!(plugins.join("stuck").exists());
    let warned = uninstall_in(&plugins, "stuck", true).unwrap().unwrap();
    assert!(warned.contains("~/.x"), "{warned}");
    assert!(!plugins.join("stuck").exists());
    let _ = std::fs::remove_dir_all(&config);
}

/// A plugin that does not load has nothing else that could ever remove it.
#[test]
fn a_plugin_that_does_not_load_can_be_removed_by_its_directory() {
    let config = tmp("broken-remove");
    let plugins = dir(&config);
    plugin(
        &plugins,
        "broken",
        r#"{"api":1,"id":"broken-id","name":"x","provides":["hooks"],"mooring":99}"#,
        &[("setup.json", "{}")],
    );
    let data = crate::setup::data_dir(&plugins, "broken-id");
    std::fs::create_dir_all(&data).unwrap();
    for bad in ["../broken", "nothing", ".lock"] {
        assert!(uninstall_in(&plugins, bad, false).is_err(), "{bad}");
    }
    let warned = uninstall_in(&plugins, "broken", false).unwrap().unwrap();
    assert!(warned.contains("teardown"), "{warned}");
    assert!(!plugins.join("broken").exists() && !data.exists());
    let _ = std::fs::remove_dir_all(&config);
}

/// A setup that fails on the way on leaves it off and undoes what it did.
#[test]
fn a_setup_that_fails_when_turned_on_leaves_it_off() {
    let config = tmp("on-fails");
    let plugins = dir(&config);
    std::fs::create_dir_all(&plugins).unwrap();
    let mark = config.join("undone");
    with_setup(
        &plugins,
        "p",
        "exit 9",
        &format!("touch {}", crate::plugin_command::sh_path(&mark)),
    );
    std::fs::write(switches(&plugins), r#"["p"]"#).unwrap();
    assert!(
        set_enabled_in(&plugins, "p", true, false)
            .unwrap_err()
            .contains("退出码 9")
    );
    assert!(turned_off(&plugins, "p"));
    assert!(mark.exists());
    let _ = std::fs::remove_dir_all(&config);
}

/// Switches that cannot be read are never replaced by a list holding only this plugin, which
/// would turn every other plugin back on; and its setup does not run either.
#[test]
fn a_switch_file_that_cannot_be_read_is_never_saved_over() {
    let config = tmp("bad-switches");
    let plugins = dir(&config);
    let ran = plugins.join("setup-ran");
    plugin(
        &plugins,
        "p",
        r#"{"api":1,"id":"p","name":"P","provides":["setup"]}"#,
        &[(
            "setup.json",
            &format!(
                r#"{{"api":1,"setup":"touch '{}'","teardown":"true"}}"#,
                ran.display()
            ),
        )],
    );
    let bad = r#"["one","tw"#;
    std::fs::write(switches(&plugins), bad).unwrap();
    assert!(set_enabled_in(&plugins, "p", true, false).is_err());
    assert!(set_enabled_in(&plugins, "p", false, true).is_err());
    assert!(mark_off(&plugins, "p").is_err());
    assert_eq!(std::fs::read_to_string(switches(&plugins)).unwrap(), bad);
    assert!(!ran.exists());
    let _ = std::fs::remove_dir_all(&config);
}

/// Taking a plugin away takes its secrets out of the keychain too.
#[test]
fn uninstalling_removes_its_secrets() {
    let config = tmp("secret-gone");
    let plugins = dir(&config);
    plugin(
        &plugins,
        "s",
        r#"{"api":1,"id":"s","name":"S","provides":["hooks"],"options":[
          {"key":"token","title":"t","type":"string","default":"","secret":true}]}"#,
        &[(
            "hooks.json",
            r#"{"api":1,"hooks":[{"id":"h","on":["done"],"command":"true"}]}"#,
        )],
    );
    crate::plugin_context::set(&plugins, "s", "token", "abc".into()).unwrap();
    assert_eq!(crate::secret::get("s", "token").as_deref(), Some("abc"));
    assert!(check(&plugins.join("s")).unwrap().level >= 3);
    uninstall_in(&plugins, "s", false).unwrap();
    assert_eq!(crate::secret::get("s", "token"), None);
    let _ = std::fs::remove_dir_all(&config);
}

#[test]
fn a_confirmed_uninstall_must_not_run_the_replacements_teardown() {
    let root = tmp("old-confirmation");
    let plugins = dir(&root);
    with_setup(&plugins, "x", "true", "true");
    let shown = discover(&plugins).remove(0).target;
    std::fs::rename(plugins.join("x"), plugins.join(".replaced")).unwrap();
    with_setup(&plugins, "x", "true", "echo ran > ../unexpected");
    let result = PluginChange::Uninstall.apply_in(&plugins, &shown.id, Some(&shown), false);
    assert!(!plugins.join("unexpected").exists(), "{result:?}");
    assert!(result.is_err() && plugins.join("x/plugin.json").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn forcing_a_failed_switch_cannot_disable_another_copy() {
    let root = tmp("old-force");
    let plugins = dir(&root);
    with_setup(&plugins, "x", "true", "exit 3");
    let shown = discover(&plugins).remove(0).target;
    let change =
        |force| PluginChange::SetEnabled(false).apply_in(&plugins, &shown.id, Some(&shown), force);
    assert!(change(false).unwrap().unwrap_err().contains("退出码 3"));
    with_setup(&plugins, "x", "true", "echo ran > ../unexpected");
    let result = change(true);
    assert!(!plugins.join("unexpected").exists(), "{result:?}");
    assert!(result.is_err() && !turned_off(&plugins, "x"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_switch_for_a_missing_row_cannot_predisable_a_future_install() {
    let root = tmp("old-switch");
    let plugins = dir(&root);
    with_setup(&plugins, "x", "true", "true");
    let shown = discover(&plugins).remove(0).target;
    std::fs::remove_dir_all(plugins.join("x")).unwrap();
    let result = PluginChange::SetEnabled(false).apply_in(&plugins, &shown.id, Some(&shown), false);
    assert!(!turned_off(&plugins, "x"), "{result:?}");
    assert!(result.is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn same_version_reinstall_loses_the_old_identity_and_missing_proof_is_refused() {
    let root = tmp("same-version");
    let plugins = dir(&root);
    with_setup(&plugins, "x", "true", "true");
    let shown = discover(&plugins).remove(0).target;
    std::fs::rename(plugins.join("x"), plugins.join(".previous")).unwrap();
    with_setup(&plugins, "x", "true", "true");
    let mut current = discover(&plugins).remove(0).target;
    let change = |target| PluginChange::Uninstall.apply_in(&plugins, "x", Some(target), true);
    assert!(change(&shown).is_err());
    current.revision = None;
    assert!(change(&current).is_err());
    assert!(plugins.join("x/plugin.json").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_failed_teardown_can_still_be_overruled_for_the_same_copy() {
    let root = tmp("same-force");
    let plugins = dir(&root);
    with_setup(&plugins, "x", "true", "exit 3");
    let shown = discover(&plugins).remove(0).target;
    let retry = |force| {
        PluginChange::Uninstall
            .apply_in(&plugins, "x", Some(&shown), force)
            .unwrap()
    };
    assert!(retry(false).is_err());
    set_enabled_in(&plugins, "another", false, false).unwrap();
    assert!(retry(true).unwrap().is_some());
    assert!(!plugins.join("x").exists());
    std::fs::remove_dir_all(root).unwrap();
}
