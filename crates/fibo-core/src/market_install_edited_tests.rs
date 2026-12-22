//! An update asks before it overwrites a file somebody edited in an installed plugin.
use super::*;

const EFFECT: &str = r#"{"api":1,"complete":{"style":"sweep"}}"#;
const NEWER: &str = r#"{"api":1,"complete":{"style":"stamp"}}"#;
const MINE: &str = r#"{"api":1,"complete":{"style":"none"}}"#;

fn package(catalog: &Path, version: &str, effect: &str) -> Offer {
    let manifest =
        format!(r#"{{"api":1,"id":"m","name":"M","version":"{version}","provides":["effects"]}}"#);
    offer_of(catalog, &manifest, &[("effects.json", effect)])
}

/// `m` 1.0.0 installed in a place of its own, and 2.0.0 of it on offer.
fn installed(name: &str) -> (PathBuf, Offer) {
    let root = tmp(name);
    let (catalog, plugins) = (root.join("catalog"), root.join("plugins"));
    std::fs::create_dir_all(&catalog).unwrap();
    (package(&catalog, "1.0.0", EFFECT))
        .install_into(&plugins)
        .unwrap();
    let _ = std::fs::remove_dir_all(&catalog);
    std::fs::create_dir_all(&catalog).unwrap();
    (plugins, package(&catalog, "2.0.0", NEWER))
}
fn asks_about_effects(plugins: &Path, offer: &Offer) -> bool {
    let prepared = offer.prepare(plugins).unwrap();
    let named = prepared.lines().iter().any(|l| l.contains("effects.json"));
    assert_eq!(prepared.must_ask, named, "{:?}", prepared.lines());
    named
}
/// The record as a build before the hashes wrote it.
fn without_hashes(plugins: &Path) {
    let record = crate::setup::data_dir(plugins, "m").join(SOURCE_FILE);
    let mut source: InstalledFrom =
        serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    assert!(!source.hashes.is_empty());
    source.hashes.clear();
    std::fs::write(&record, serde_json::to_vec(&source).unwrap()).unwrap();
}
fn edit(plugins: &Path, later: bool) {
    let path = plugins.join("m/effects.json");
    std::fs::write(&path, MINE).unwrap();
    if later {
        let at = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(at).unwrap();
    }
}

#[test]
fn an_update_asks_before_overwriting_an_edited_file() {
    let (plugins, offer) = installed("edited-untouched");
    assert!(!asks_about_effects(&plugins, &offer), "nobody edited it");
    offer.install_into(&plugins).unwrap();

    let (plugins, offer) = installed("edited-by-hand");
    edit(&plugins, false);
    assert!(asks_about_effects(&plugins, &offer));
    let kept = std::fs::read_to_string(plugins.join("m/effects.json")).unwrap();
    assert_eq!(kept, MINE, "asking changes nothing");
}

#[test]
fn an_edit_between_the_question_and_the_install_is_asked_about_again() {
    let (plugins, offer) = installed("edited-late");
    let prepared = offer.prepare(&plugins).unwrap();
    assert!(!prepared.must_ask);
    edit(&plugins, false);
    assert!(prepared.commit().is_err());
    let kept = std::fs::read_to_string(plugins.join("m/effects.json")).unwrap();
    assert_eq!(kept, MINE);
}

#[test]
fn installs_recorded_without_hashes_or_not_at_all_are_covered() {
    let (plugins, offer) = installed("edited-old-record");
    without_hashes(&plugins);
    assert!(!asks_about_effects(&plugins, &offer), "not changed since");
    edit(&plugins, true);
    assert!(asks_about_effects(&plugins, &offer));

    // Copied in by hand: nothing says the files are as they came.
    let (plugins, offer) = installed("edited-no-record");
    std::fs::remove_dir_all(crate::setup::data_dir(&plugins, "m")).unwrap();
    assert!(asks_about_effects(&plugins, &offer));
    // What the package brings is already there word for word: nothing to lose.
    std::fs::write(plugins.join("m/effects.json"), NEWER).unwrap();
    std::fs::write(
        plugins.join("m/plugin.json"),
        std::fs::read(offer_dir(&offer).join("plugin.json")).unwrap(),
    )
    .unwrap();
    assert!(!asks_about_effects(&plugins, &offer));
}

fn offer_dir(offer: &Offer) -> PathBuf {
    let Source::Bundled(catalog) = &offer.source else {
        panic!("a bundled fixture")
    };
    catalog.join(&offer.entry.id)
}
