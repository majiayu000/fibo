use super::*;

#[test]
fn an_interrupted_replacement_restores_the_previous_version_to_its_actual_directory() {
    for (phase, moved_old, moved_new) in [
        ("before-rename", false, false),
        ("after-previous-rename", true, false),
        ("after-candidate-rename", true, true),
    ] {
        let root = tmp(phase);
        let plugins = root.join("plugins");
        let target = plugins.join("a manually named directory");
        let pending = plugins.join(".pending-install-recovery");
        let old = pending.join("old");
        let stage = plugins.join(".installing-recovery-99999999-0");
        for (dir, version) in [(&target, "1.0.0"), (&stage, "2.0.0")] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(
                dir.join("plugin.json"),
                format!(
                    r#"{{"api":1,"id":"recovery","name":"Recovery","version":"{version}","provides":["effects"]}}"#
                ),
            )
            .unwrap();
            std::fs::write(
                dir.join("effects.json"),
                r#"{"api":1,"complete":{"style":"sweep"}}"#,
            )
            .unwrap();
        }
        std::fs::create_dir_all(&pending).unwrap();
        std::fs::write(
            pending.join("pending.json"),
            serde_json::to_vec(&serde_json::json!({
                "target": target.file_name().unwrap(),
                "replaced": true,
                "new_setup": false,
                "old_setup": false,
            }))
            .unwrap(),
        )
        .unwrap();
        if moved_old {
            std::fs::rename(&target, &old).unwrap();
        }
        if moved_new {
            std::fs::rename(&stage, &target).unwrap();
        }

        recover(&plugins);
        let installed = plugin::check(&target).unwrap();
        assert_eq!(installed.version.as_deref(), Some("1.0.0"), "{phase}");
        assert_eq!(entries(&plugins), 1, "{phase}");
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn recovery_keeps_committed_files_and_disables_an_interrupted_first_install() {
    let root = tmp("recover-first-and-completed");
    let catalog = root.join("catalog");
    let plugins = root.join("plugins");
    let offer = |id| {
        offer_of(
            &catalog,
            &format!(r#"{{"api":1,"id":"{id}","name":"P","provides":["effects"]}}"#),
            &[("effects.json", r#"{"api":1,"complete":{"style":"sweep"}}"#)],
        )
    };
    let done = offer("done").install_into(&plugins).unwrap();
    let first = offer("first").install_into(&plugins).unwrap();
    // The prior files are left after the commit point and will be removed on restart.
    let completed = plugins.join(".pending-install-done");
    std::fs::create_dir_all(completed.join("old")).unwrap();
    // The first install was interrupted after the package moved, before setup committed.
    let unfinished = plugins.join(".pending-install-first");
    std::fs::create_dir_all(&unfinished).unwrap();
    std::fs::write(
        unfinished.join("pending.json"),
        serde_json::to_vec(&serde_json::json!({
            "target": first.file_name().unwrap(),
            "replaced": false,
            "old_setup": false,
            "new_setup": false,
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(
        plugin::discover(&plugins)
            .iter()
            .any(|f| f.dir == first && f.result.is_err())
    );

    recover(&plugins);
    assert!(plugin::check(&done).is_ok());
    assert!(!plugin::turned_off(&plugins, "done"));
    assert!(plugin::check(&first).is_ok());
    assert!(plugin::turned_off(&plugins, "first"));
    assert!(!completed.exists());
    assert!(!unfinished.exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn host_killed_during_plugin_setup_restores_the_old_plugin_and_runs_recovery_scripts() {
    use std::process::Command;
    use std::time::{Duration, Instant};

    const TEST: &str = "market::install_tests::recovery::host_killed_during_plugin_setup_restores_the_old_plugin_and_runs_recovery_scripts";
    const CHILD_ROOT: &str = "FIBO_TEST_CRASH_PLUGIN_ROOT";
    const ID: &str = "recovering";
    let pkg = |root: &Path, version: &str, setup: &str, teardown: &str| {
        offer_of(
            &root.join("catalog"),
            &format!(
                r#"{{"api":1,"id":"{ID}","name":"Recovery","version":"{version}","provides":["setup"]}}"#
            ),
            &[(
                "setup.json",
                &serde_json::json!({
                    "api": 1, "setup": setup, "teardown": teardown,
                })
                .to_string(),
            )],
        )
    };
    let note = |root: &Path, line: &str| {
        format!(
            "echo {line} >> {}",
            crate::plugin_command::sh_path(&root.join("effects"))
        )
    };
    if let Some(root) = std::env::var_os(CHILD_ROOT).map(PathBuf::from) {
        let done = crate::plugin_command::sh_path(&root.join("release"));
        let on = format!(
            "{}; for i in $(seq 100); do [ -f {done} ] && exit 0; sleep 0.05; done",
            note(&root, "new-started")
        );
        let off = note(&root, "new-undone");
        pkg(&root, "2.0.0", &on, &off)
            .install_into(&root.join("plugins"))
            .unwrap();
        panic!("installer must be stopped while setup runs");
    }

    let root = tmp("killed-during-plugin-setup");
    let plugins = root.join("plugins");
    let installed = pkg(&root, "1.0.0", &note(&root, "old-setup"), "true")
        .install_into(&plugins)
        .unwrap();
    let alias = plugins.join("renamed plugin");
    std::fs::rename(installed, &alias).unwrap();

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", TEST])
        .env(CHILD_ROOT, &root)
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    let effects = root.join("effects");
    let started = loop {
        if std::fs::read_to_string(&effects)
            .unwrap_or_default()
            .contains("new-started")
        {
            break true;
        }
        if child.try_wait().unwrap().is_some() || Instant::now() >= until {
            break false;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let _ = child.kill();
    std::fs::write(root.join("release"), []).unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(started, "child never began the new setup");
    assert_eq!(
        plugin::check(&alias).unwrap().version.as_deref(),
        Some("2.0.0")
    );

    recover(&plugins);
    assert_eq!(
        plugin::check(&alias).unwrap().version.as_deref(),
        Some("1.0.0")
    );
    assert_eq!(entries(&plugins), 1);
    assert_eq!(
        std::fs::read_to_string(effects)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["old-setup", "new-started", "new-undone", "old-setup"]
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_marketplace_update_checks_the_copy_shown_before_preparation() {
    let plugins = tmp("early-change-plugins");
    let catalog = tmp("early-change-catalog");
    super::sweep_offer(&catalog, "1.0.0")
        .install_into(&plugins)
        .unwrap();
    let shown = plugin::discover(&plugins).remove(0);
    super::sweep_offer(&catalog, "3.0.0")
        .install_into(&plugins)
        .unwrap();
    let next = super::sweep_offer(&catalog, "2.0.0");
    let result = next
        .prepare_for(&plugins, Some(&shown.target))
        .and_then(Prepared::commit);
    assert!(result.is_err(), "{shown:?} {result:?}");
    assert!(next.prepare_for(&plugins, None).is_err());
    let kept = plugin::check(&plugins.join("sweep")).unwrap();
    assert_eq!(kept.version.as_deref(), Some("3.0.0"));
    // An explicit CLI version selection can still downgrade intentionally.
    next.install_into(&plugins).unwrap();
    std::fs::remove_dir_all(catalog).unwrap();
    std::fs::remove_dir_all(plugins).unwrap();
}
