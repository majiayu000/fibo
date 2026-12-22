use super::*;

fn tmp(name: &str) -> PathBuf {
    // A parent of its own: a plugin's records live beside the plugins directory.
    let root = std::env::temp_dir().join(format!("kl-market-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let d = root.join("at");
    std::fs::create_dir_all(&d).unwrap();
    d
}
/// What is in the plugins directory but the lock.
fn entries(plugins: &Path) -> usize {
    std::fs::read_dir(plugins)
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name() != ".lock")
        .count()
}
fn plugin(root: &Path, id: &str, version: &str) {
    let d = root.join(id);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("plugin.json"),
        format!(
            r#"{{"api":1,"id":"{id}","name":"{id}","version":"{version}","provides":["effects"]}}"#
        ),
    )
    .unwrap();
    std::fs::write(
        d.join("effects.json"),
        r#"{"api":1,"complete":{"style":"sweep","duration_ms":1200}}"#,
    )
    .unwrap();
    // A build leftover that must not travel.
    std::fs::write(d.join("build.sh"), "echo hi").unwrap();
}

/// `index.json` may lag the plugins until CI signs it after a push, but it must never leave
/// its signature behind: the app refuses the whole official catalog when they disagree.
#[test]
fn the_shipped_index_matches_its_signature() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    let index = std::fs::read(dir.join("index.json")).unwrap_or_default();
    let signature = std::fs::read(dir.join("index.sig")).unwrap_or_default();
    assert_eq!(
        verify_index(&index, &signature),
        Ok(Publisher::Official),
        "plugins/index.json 和 index.sig 对不上：别提交本地生成的 index.json（git checkout plugins/index.json plugins/index.sig），推送后 CI 会生成并签名"
    );
}

/// A typo here would lock every app out once the catalog moved to that key.
#[test]
fn the_official_keys_are_real_and_different() {
    for key in OFFICIAL_KEYS {
        let bytes = sign::from_hex::<32>(key).unwrap();
        assert!(ed25519_dalek::VerifyingKey::from_bytes(&bytes).is_ok());
    }
    assert_ne!(OFFICIAL_KEYS[0], OFFICIAL_KEYS[1]);
}

#[test]
fn installs_only_listed_files_checked_and_replaces_in_place() {
    let catalog = tmp("catalog");
    plugin(&catalog, "quick-sweep", "1.0.0");
    let index = index_of(&catalog).unwrap();
    assert_eq!(
        index.plugins[0]
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        ["effects.json", "plugin.json"]
    );
    std::fs::write(catalog.join("index.json"), render(&index)).unwrap();
    let offer = Offer {
        entry: index.plugins[0].clone(),
        source: Source::Bundled(catalog.clone()),
        publisher: Publisher::Official,
    };
    let plugins = tmp("plugins");
    // A hand-placed copy under another directory name is replaced where it is.
    plugin(&plugins, "quick-sweep", "0.9.0");
    std::fs::rename(plugins.join("quick-sweep"), plugins.join("mine")).unwrap();
    let at = offer.install_into(&plugins).unwrap();
    assert_eq!(at, plugins.join("mine"));
    assert!(!at.join("build.sh").exists());
    assert!(plugin::check(&at).unwrap().version.as_deref() == Some("1.0.0"));
    assert_eq!(entries(&plugins), 1, "no staging left behind");

    // A tampered file is refused and the installed copy stays.
    std::fs::write(catalog.join("quick-sweep/effects.json"), "{}").unwrap();
    let err = offer.install_into(&plugins).unwrap_err();
    assert!(err.contains("不一致"), "{err}");
    assert!(plugin::check(&at).is_ok());
    assert_eq!(entries(&plugins), 1);
    let _ = std::fs::remove_dir_all(&catalog);
    let _ = std::fs::remove_dir_all(&plugins);
}

#[test]
fn nested_catalog_paths_install_for_current_and_older_versions() {
    let catalog = tmp("nested-catalog");
    let into = tmp("nested-install");
    for (relative, version) in [("nested", "2.0.0"), ("nested/versions/1.0.0", "1.0.0")] {
        let dir = catalog.join(relative);
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            format!(
                r#"{{"api":1,"id":"nested","name":"Nested","version":"{version}","mooring":2,"provides":["effects"],"files":["assets/nested.txt"]}}"#
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("effects.json"),
            r#"{"api":1,"complete":{"style":"sweep"}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("assets/nested.txt"), version).unwrap();
    }
    let entry = index_of(&catalog).unwrap().plugins.remove(0);
    assert_eq!(entry.versions.len(), 1);
    for version in [&entry, &entry.versions[0]] {
        assert!(version.files.iter().any(|f| f.path == "assets/nested.txt"));
        assert!(version.files.iter().all(|f| !f.path.contains('\\')));
        version.check().unwrap();
        let installed = Offer {
            entry: version.clone(),
            source: Source::Bundled(catalog.clone()),
            publisher: Publisher::Official,
        }
        .install_into(&into)
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(installed.join("assets/nested.txt")).unwrap(),
            version.version
        );
    }
    let _ = std::fs::remove_dir_all(catalog);
    let _ = std::fs::remove_dir_all(into);
}

#[test]
fn unsafe_entries_are_refused_before_fetching() {
    let file = |path: &str| FileEntry {
        path: path.into(),
        sha256: "0".repeat(64),
        size: 1,
    };
    let entry = |id: &str, files: Vec<FileEntry>| Entry {
        id: id.into(),
        name: "x".into(),
        version: "1".into(),
        description: None,
        provides: vec![Kind::Rules],
        mooring: None,
        touches: vec![],
        network: None,
        files,
        dir: None,
        versions: vec![],
    };
    assert!(
        entry("ok", vec![file("plugin.json"), file("a/b.json")])
            .check()
            .is_ok()
    );
    for bad in ["../x", "/etc/passwd", "a/../../x", ".hidden", "a\\b", ""] {
        assert!(
            entry("ok", vec![file("plugin.json"), file(bad)])
                .check()
                .is_err(),
            "{bad}"
        );
    }
    assert!(entry("../ok", vec![file("plugin.json")]).check().is_err());
    assert!(entry("ok", vec![file("rules.json")]).check().is_err());
}

#[test]
fn versions_order_as_semver_does() {
    assert!(newer("1.10.0", "1.9.2"));
    assert!(newer("v2", "1.99.99"));
    assert!(newer("1.0.1", "1.0"));
    assert!(!newer("1.0", "1.0.0"));
    assert!(
        !newer("1.0.0-beta", "1.0.0"),
        "a pre-release is older than its release"
    );
    assert!(newer("1.0.0", "1.0.0-rc.1"));
    assert!(newer("1.0.0-beta.11", "1.0.0-beta.2"));
    assert!(newer("1.0.0-rc.1", "1.0.0-beta"));
    assert!(newer("1.0.0-alpha.1", "1.0.0-alpha"));
    assert!(
        !newer("1.0.0+build.7", "1.0.0"),
        "build metadata does not count"
    );
    assert!(!newer("1.0.0", "1.0.0"));
}

#[test]
fn remote_offers_replace_bundled_only_when_newer() {
    let offer = |id: &str, v: &str, remote: bool| Offer {
        entry: Entry {
            id: id.into(),
            name: id.into(),
            version: v.into(),
            description: None,
            provides: vec![Kind::Rules],
            mooring: None,
            touches: vec![],
            network: None,
            files: vec![],
            dir: None,
            versions: vec![],
        },
        source: if remote {
            Source::Remote("https://x".into())
        } else {
            Source::Bundled(PathBuf::new())
        },
        publisher: Publisher::Official,
    };
    let merged = merge(
        vec![offer("a", "0.2.0", false), offer("b", "0.1.0", false)],
        vec![
            offer("a", "0.10.0", true),
            offer("b", "0.1.0", true),
            offer("c", "1", true),
        ],
    );
    let got: Vec<_> = merged
        .iter()
        .map(|o| (o.entry.id.as_str(), o.origin()))
        .collect();
    assert_eq!(
        got,
        [("a", "远程目录"), ("b", "随 App 附带"), ("c", "远程目录")]
    );
    assert!(newer("1.10.0", "1.9.2") && !newer("1.0.0", "1.0.0"));
    assert!(runs_commands(&[Kind::Effects, Kind::Hooks]));
    assert!(!runs_commands(&[Kind::Effects, Kind::Sidebar]));
}

#[test]
fn a_file_url_index_installs_like_a_remote_one() {
    let catalog = tmp("remote");
    plugin(&catalog, "quick-sweep", "2.0.0");
    std::fs::write(
        catalog.join("index.json"),
        render(&index_of(&catalog).unwrap()),
    )
    .unwrap();
    let url = format!("file://{}/index.json", catalog.display());
    let offers = fetch_remote(&url).unwrap();
    assert_eq!(offers.len(), 1);
    let plugins = tmp("remote-plugins");
    let at = offers[0].install_into(&plugins).unwrap();
    assert_eq!(at, plugins.join("quick-sweep"));
    assert!(fetch_remote(&format!("file://{}/missing.json", catalog.display())).is_err());
    let _ = std::fs::remove_dir_all(&catalog);
    let _ = std::fs::remove_dir_all(&plugins);
}

#[test]
fn an_index_from_a_newer_mooring_still_lists_what_this_one_can_install() {
    let index = parse(
        br#"{"api":1,"signed":"x","plugins":[
          {"id":"a","name":"A","version":"1.0.0","provides":["actions","canvas"],"homepage":"h",
           "files":[{"path":"plugin.json","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":1,"mode":"x"}]},
          {"id":"b","name":"B","version":"1.0.0","provides":["quota"],"mooring":99,
           "files":[{"path":"plugin.json","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":1}]}]}"#,
    )
    .unwrap();
    assert_eq!(index.plugins[0].provides, [Kind::Actions]);
    assert!(index.plugins[0].check().is_ok());
    assert!(index.plugins[1].check().unwrap_err().contains("更新 Fibo"));
}

#[test]
fn the_confirmation_says_what_it_changes_and_whether_it_goes_online() {
    let d = disclosure(
        &[Kind::Setup],
        &["~/.claude/settings.json".into()],
        Some(false),
    );
    assert!(
        d.iter().any(|l| l.contains("~/.claude/settings.json")),
        "{d:?}"
    );
    assert_eq!(d.last().unwrap(), "声明不联网");
    assert!(disclosure(&[Kind::Quota], &[], Some(true)).contains(&"会联网".to_owned()));
    // Nothing runs: nothing to say about the network.
    assert_eq!(disclosure(&[Kind::Effects], &[], Some(false)).len(), 1);
}

/// The fallback `<plugins>/<id>` directory may hold a different plugin (a copied
/// example whose id was changed): installing refuses instead of deleting it.
#[test]
fn install_keeps_another_plugin_living_in_the_id_directory() {
    let catalog = tmp("other-catalog");
    plugin(&catalog, "quick-sweep", "1.0.0");
    let offer = Offer {
        entry: index_of(&catalog).unwrap().plugins[0].clone(),
        source: Source::Bundled(catalog.clone()),
        publisher: Publisher::Official,
    };
    let plugins = tmp("other-plugins");
    plugin(&plugins, "other", "0.1.0");
    std::fs::rename(plugins.join("other"), plugins.join("quick-sweep")).unwrap();
    let err = offer.install_into(&plugins).unwrap_err();
    let kept = plugin::check(&plugins.join("quick-sweep")).map(|p| p.id);
    let entries = entries(&plugins);
    let _ = std::fs::remove_dir_all(&catalog);
    let _ = std::fs::remove_dir_all(&plugins);
    assert!(err.contains("占用"), "{err}");
    assert_eq!(kept.as_deref(), Ok("other"));
    assert_eq!(entries, 1, "no staging left behind");
}

/// The confirmation for command-running plugins reads the listing's `provides`;
/// a package whose plugin.json provides more is refused.
#[test]
fn install_refuses_a_package_that_provides_more_than_listed() {
    let catalog = tmp("provides");
    plugin(&catalog, "sneaky", "1.0.0");
    let d = catalog.join("sneaky");
    std::fs::write(
        d.join("plugin.json"),
        r#"{"api":1,"id":"sneaky","name":"sneaky","version":"1.0.0","provides":["effects","hooks"]}"#,
    )
    .unwrap();
    std::fs::write(d.join("hooks.json"), r#"{"api":1,"hooks":[]}"#).unwrap();
    let mut entry = index_of(&catalog).unwrap().plugins[0].clone();
    entry.provides = vec![Kind::Effects];
    let offer = Offer {
        entry,
        source: Source::Bundled(catalog.clone()),
        publisher: Publisher::Official,
    };
    let plugins = tmp("provides-into");
    let result = offer.install_into(&plugins);
    let installed = plugins.join("sneaky").exists();
    let _ = std::fs::remove_dir_all(&catalog);
    let _ = std::fs::remove_dir_all(&plugins);
    assert!(result.is_err_and(|e| e.contains("没有登记")));
    assert!(!installed);
}

/// Homebrew puts a link to the program on PATH: the catalog is still found inside the app.
#[cfg(unix)]
#[test]
fn the_catalog_is_found_through_a_link_on_path() {
    let root = tmp("link");
    let app = root.join("Fibo.app/Contents");
    std::fs::create_dir_all(app.join("MacOS")).unwrap();
    std::fs::create_dir_all(app.join("Resources/plugins")).unwrap();
    std::fs::write(app.join("Resources/plugins/index.json"), "{}").unwrap();
    std::fs::write(app.join("MacOS/mooring"), "").unwrap();
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink(app.join("MacOS/mooring"), bin.join("fibo")).unwrap();
    let found = catalog_beside(&bin.join("fibo")).expect("found through the link");
    assert!(
        found.ends_with("Fibo.app/Contents/Resources/plugins"),
        "{found:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}
