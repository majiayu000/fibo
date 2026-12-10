//! A window attached from another machine installs plugins on the machine it shows: that
//! machine's host lists its own plugins and installs from the catalog there
//! (`Request::Plugins`, `Request::InstallPlugin`), asking first when the plugin runs commands.
use super::*;

/// The catalog this repository ships, as the host would find beside its program.
pub(super) fn catalog() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins")
}

fn installed(h: &Host) -> Vec<(String, String)> {
    match h.call(Request::Plugins).unwrap() {
        Reply::Plugins(list) => list.into_iter().map(|p| (p.id, p.version)).collect(),
        x => panic!("{x:?}"),
    }
}

#[test]
fn an_attached_window_installs_on_the_machine_it_shows() {
    let h = Host::start_bare();
    assert_eq!(installed(&h), vec![]);

    // One that runs commands is asked about, with what it will do there; nothing changes.
    let quota = Request::InstallPlugin {
        id: "claude-quota".into(),
        version: "0.4.0".into(),
        confirmed: false,
    };
    match h.call(quota).unwrap() {
        Reply::PluginInstall(PluginInstall::Ask(lines)) => assert!(!lines.is_empty()),
        x => panic!("{x:?}"),
    }
    assert_eq!(installed(&h), vec![]);
    assert!(!h.root.join("plugins/claude-quota").exists());

    // One that runs nothing goes in at once, into this host's own plugins, and is loaded.
    let theme = Request::InstallPlugin {
        id: "theme-paper".into(),
        version: "0.1.0".into(),
        confirmed: false,
    };
    assert!(matches!(
        h.call(theme).unwrap(),
        Reply::PluginInstall(PluginInstall::Done)
    ));
    assert_eq!(
        installed(&h),
        vec![("theme-paper".to_owned(), "0.1.0".to_owned())]
    );
    assert!(h.root.join("plugins/theme-paper/plugin.json").is_file());
}
