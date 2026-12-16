//! A window attached from another machine installs plugins on the machine it shows: that
//! machine's host lists its own plugins and installs from the catalog there
//! (`Request::Plugins`, `Request::InstallPlugin`), asking first when the plugin runs commands.
use super::*;

/// The plugins this repository ships, as the host would find them beside its program, with
/// the index made from the files as they are: the signed `index.json` only catches up after a
/// change is merged, so a branch that changes a plugin would otherwise fail here (12-11, the
/// claude-quota 0.4.1 branch). Unsigned is allowed; only a bad signature is refused.
pub(super) fn catalog() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        let dir = std::env::temp_dir().join(format!("fibo-catalog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for id in ["claude-quota", "theme-paper"] {
            copy(&shipped.join(id), &dir.join(id));
        }
        let index = fibo_core::market::index_of(&dir).unwrap();
        std::fs::write(dir.join("index.json"), fibo_core::market::render(&index)).unwrap();
        dir
    })
    .clone()
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            copy(&path, &to.join(entry.file_name()));
        } else {
            std::fs::copy(&path, to.join(entry.file_name())).unwrap();
        }
    }
}

fn target(h: &Host, id: &str) -> Option<fibo_core::plugin::PluginTarget> {
    match h.call(Request::Plugins).unwrap() {
        Reply::Plugins(rows) => rows.into_iter().find(|p| p.id == id).map(|p| p.target()),
        reply => panic!("{reply:?}"),
    }
}

fn install(h: &Host, id: &str, confirmation: Option<String>) -> Request {
    use fibo_core::market::{self, Offer, Publisher, Source};
    let entry = market::index_of(&catalog())
        .unwrap()
        .plugins
        .into_iter()
        .find(|e| e.id == id)
        .unwrap();
    let offer = Offer {
        entry,
        source: Source::Bundled(catalog()),
        publisher: Publisher::Official,
    };
    Request::InstallPlugin {
        id: id.into(),
        package: offer.fingerprint(),
        replacing: target(h, id),
        version: offer.entry.version,
        confirmation,
    }
}

fn installed(h: &Host) -> Vec<(String, String)> {
    match h.call(Request::Plugins).unwrap() {
        Reply::Plugins(list) => list.into_iter().map(|p| (p.id, p.version)).collect(),
        x => panic!("{x:?}"),
    }
}

#[test]
fn switching_and_removing_the_same_id_affect_only_the_owner() {
    let here = Host::start_bare();
    let there = Host::start_bare();
    for h in [&here, &there] {
        h.call(install(h, "theme-paper", None)).unwrap();
    }
    let first = target(&there, "theme-paper").unwrap();
    let change = |change| {
        there.call(Request::ChangePlugin {
            target: target(&there, "theme-paper").unwrap_or_else(|| first.clone()),
            change,
            force: false,
        })
    };
    let enabled = |h: &Host| match h.call(Request::Plugins).unwrap() {
        Reply::Plugins(list) => {
            assert_eq!(list.len(), 1);
            assert!(list[0].provides.contains(&fibo_core::plugin::Kind::Themes));
            list[0].enabled
        }
        x => panic!("{x:?}"),
    };
    for on in [false, true] {
        assert!(matches!(
            change(PluginChange::SetEnabled(on)).unwrap(),
            Reply::PluginChanged(Ok(None))
        ));
        let reinstalled = there.call(install(&there, "theme-paper", None)).unwrap();
        assert!(
            matches!(reinstalled, Reply::PluginInstall(PluginInstall::Done {
            enabled, reload_error: None,
        }) if enabled == on)
        );
        assert_eq!(enabled(&there), on);
        assert!(enabled(&here));
    }
    assert!(matches!(
        change(PluginChange::Uninstall).unwrap(),
        Reply::PluginChanged(Ok(None))
    ));
    assert!(installed(&there).is_empty());
    assert!(!there.root.join("plugins/theme-paper").exists());
    assert!(change(PluginChange::SetEnabled(false)).is_err());
    assert!(enabled(&here));
    assert!(here.root.join("plugins/theme-paper/plugin.json").is_file());
}

#[test]
fn an_attached_window_installs_on_the_machine_it_shows() {
    let h = Host::start_bare();
    assert_eq!(installed(&h), vec![]);

    // One that runs commands is asked about, with what it will do there; nothing changes.
    match h.call(install(&h, "claude-quota", None)).unwrap() {
        Reply::PluginInstall(PluginInstall::Ask {
            lines,
            confirmation,
        }) => {
            assert!(!lines.is_empty() && !confirmation.is_empty());
        }
        x => panic!("{x:?}"),
    }
    assert_eq!(installed(&h), vec![]);
    assert!(!h.root.join("plugins/claude-quota").exists());

    // One that runs nothing goes in at once, into this host's own plugins, and is loaded.
    let mut changed = install(&h, "theme-paper", None);
    if let Request::InstallPlugin { package, .. } = &mut changed {
        *package = "a different package at the same version".to_owned();
    }
    let why = h.call(changed).unwrap_err().to_string();
    assert!(why.contains("权限"), "{why}");
    assert_eq!(installed(&h), vec![]);
    assert!(matches!(
        h.call(install(&h, "theme-paper", None)).unwrap(),
        Reply::PluginInstall(PluginInstall::Done {
            enabled: true,
            reload_error: None
        })
    ));
    assert_eq!(
        installed(&h),
        vec![("theme-paper".to_owned(), "0.1.0".to_owned())]
    );
    assert!(h.root.join("plugins/theme-paper/plugin.json").is_file());
}

#[test]
fn a_confirmation_does_not_allow_different_replacement_losses() {
    let h = Host::start_bare();
    let attempt = |confirmation| h.call(install(&h, "theme-paper", confirmation));
    attempt(None).unwrap();
    let plugin = h.root.join("plugins/theme-paper");
    std::fs::write(plugin.join("first.txt"), "first").unwrap();
    let ask = || match attempt(None).unwrap() {
        Reply::PluginInstall(PluginInstall::Ask {
            lines,
            confirmation,
        }) => {
            assert!(lines.join("").contains("first.txt"));
            confirmation
        }
        other => panic!("{other:?}"),
    };
    let first = ask();
    std::fs::write(plugin.join("second.txt"), "second").unwrap();
    let result = attempt(Some(first));
    assert!(result.is_err(), "{result:?}");
    assert!(plugin.join("first.txt").is_file() && plugin.join("second.txt").is_file());

    let reviewed = ask();
    assert!(matches!(
        attempt(Some(reviewed.clone())).unwrap(),
        Reply::PluginInstall(PluginInstall::Done {
            enabled: true,
            reload_error: None
        })
    ));
    // The operation no longer asks anything. Its stale answer still cannot apply.
    assert!(attempt(Some(reviewed)).is_err());
}

#[test]
fn cli_install_reports_the_disabled_switch_even_without_a_host() {
    let home = std::env::temp_dir().join(format!("kl-cli-{}", uuid::Uuid::new_v4().simple()));
    let plugins = home.join(".config/fibo/plugins");
    fs::create_dir_all(&plugins).unwrap();
    fs::write(plugins.join("disabled.json"), r#"["theme-paper"]"#).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_fibo"))
        .env_clear()
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("MOORING_RUNTIME", &home)
        .env("MOORING_PLUGIN_CATALOG", catalog())
        .env("MOORING_LANG", "zh")
        .args(["plugins", "install", "theme-paper"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(text.contains("停用") && !text.contains("生效"), "{text}");
    assert!(plugins.join("theme-paper/plugin.json").is_file());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_attached_change_keeps_the_version_from_its_row() {
    let h = Host::start_bare();
    h.call(install(&h, "theme-paper", None)).unwrap();
    let shown = match h.call(Request::Plugins).unwrap() {
        Reply::Plugins(mut rows) => rows.remove(0),
        other => panic!("{other:?}"),
    };
    let change = |change, force| {
        h.call(Request::ChangePlugin {
            target: shown.target(),
            change,
            force,
        })
    };
    let update = install(&h, "theme-paper", None);
    let file = h.root.join("plugins/theme-paper/plugin.json");
    let mut p: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    p["version"] = "2.0.0".into();
    fs::write(&file, serde_json::to_vec(&p).unwrap()).unwrap();
    assert!(h.call(update).is_err());
    let off = change(PluginChange::SetEnabled(false), false);
    let removed = change(PluginChange::Uninstall, true);
    assert!(
        off.is_err() && removed.is_err() && file.exists(),
        "{off:?} {removed:?}"
    );
    assert!(!fibo_core::plugin::turned_off(
        &h.root.join("plugins"),
        "theme-paper"
    ));
}
