use fibo_core::layout::{Axis, Layout};
use fibo_core::model::{Edit, ProcessState, Space, Tab, Terminal, Workspace};

fn snapshot() -> Workspace {
    let mut w = Workspace::default();
    for id in ["a", "b"] {
        w.edit(Edit::AddSpace(Space {
            id: id.into(),
            name: id.into(),
            cwd: format!("/example/{id}"),
        }))
        .unwrap();
    }
    w
}

fn race(rename_first: bool) {
    let mut w = snapshot();
    let original = w.spaces[0].clone();
    let mut rename = Edit::RenameSpace {
        id: original.id.clone(),
        seen: original.name,
        name: "new".into(),
    };
    let mut relocate = Edit::SetSpaceDir {
        id: original.id,
        seen: original.cwd,
        cwd: "/example/new".into(),
    };
    w.stamp(&mut rename);
    w.stamp(&mut relocate);
    let order = if rename_first {
        [rename, relocate]
    } else {
        [relocate, rename]
    };
    for command in order {
        w.edit(command).unwrap();
    }
    assert_eq!(
        (w.spaces[0].name.as_str(), w.spaces[0].cwd.as_str()),
        ("new", "/example/new")
    );
}
#[test]
fn rename_then_relocate() {
    race(true);
}
#[test]
fn relocate_then_rename() {
    race(false);
}

#[test]
fn space_edits_accept_the_same_value_but_refuse_a_third_value() {
    let mut w = snapshot();
    let original = w.spaces[0].clone();
    let rename = |name: &str| Edit::RenameSpace {
        id: original.id.clone(),
        seen: original.name.clone(),
        name: name.into(),
    };
    let relocate = |cwd: &str| Edit::SetSpaceDir {
        id: original.id.clone(),
        seen: original.cwd.clone(),
        cwd: cwd.into(),
    };
    for _ in 0..2 {
        w.edit(rename("chosen")).unwrap();
        w.edit(relocate("/chosen")).unwrap();
    }
    let revision = w.revision;
    for mut stale in [rename("other"), relocate("/other")] {
        // A refreshed copy must not replace what the field showed when it opened.
        w.stamp(&mut stale);
        assert!(w.edit(stale).is_err());
        assert_eq!(w.revision, revision);
    }
    assert_eq!(w.spaces[0].name, "chosen");
    assert_eq!(w.spaces[0].cwd, "/chosen");
    assert_eq!(w.spaces[1], snapshot().spaces[1]);
}

#[test]
fn a_space_edit_needs_the_original_field_even_for_an_unpinned_folder() {
    let mut w = snapshot();
    w.spaces[0].cwd.clear();
    w.space_last_cwd.insert("a".into(), "/last".into());
    let set = Edit::SetSpaceDir {
        id: "a".into(),
        seen: String::new(),
        cwd: "/pinned".into(),
    };
    w.edit(set).unwrap();
    assert_eq!(w.space_start_dir("a"), "/pinned");
    for old in [
        r#"{"UpdateSpace":{"id":"a","name":"before","cwd":"/before"}}"#,
        r#"{"RenameSpace":{"id":"a","name":"new"}}"#,
        r#"{"SetSpaceDir":{"id":"a","cwd":"/new"}}"#,
    ] {
        assert!(serde_json::from_str::<Edit>(old).is_err(), "{old}");
    }
}

fn add_terminal(w: &mut Workspace, terminal: &str) {
    w.terminals.push(Terminal {
        id: terminal.into(),
        space: "a".into(),
        argv: vec!["/bin/sh".into()],
        cwd: "/example/a".into(),
        pid: None,
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    });
}

fn add_tab(w: &mut Workspace, terminal: &str) {
    add_terminal(w, terminal);
    w.edit(Edit::CreateTab {
        tab: Tab {
            id: format!("tab-{terminal}"),
            space: "a".into(),
            default_task: None,
            title: "work".into(),
            layout: Some(Layout::Leaf(terminal.into())),
        },
    })
    .unwrap();
}

#[test]
fn remove_space_must_reconfirm_new_tab() {
    let mut w = snapshot();
    assert!(w.tabs.is_empty());
    let mut remove = Edit::DeleteSpace(w.space_removal("a"));
    w.stamp(&mut remove);
    add_tab(&mut w, "new");
    let before = w.tab_terminals("tab-new");
    let result = w.edit(remove);
    let after = w.tab_terminals("tab-new");
    assert!(
        result.is_err() && before == after,
        "remove={result:?}, terminals before={before:?}, after={after:?}"
    );
    assert_eq!(w.spaces, snapshot().spaces);
}

#[test]
fn remove_space_checks_tab_and_pane_identity_even_at_the_same_count() {
    let mut original = snapshot();
    add_tab(&mut original, "old");
    add_terminal(&mut original, "new");
    let confirmed = Edit::DeleteSpace(original.space_removal("a"));
    for change in [
        Edit::SplitPane {
            target: "old".into(),
            terminal: "new".into(),
            axis: Axis::Right,
            before: false,
            share: 5000,
            forced: true,
        },
        Edit::ReplacePane {
            old: "old".into(),
            new: "new".into(),
        },
        // Same terminal in a different tab, with the original tab now gone.
        Edit::CreateTab {
            tab: Tab {
                id: "replacement".into(),
                ..original.tabs[0].clone()
            },
        },
    ] {
        let mut w = original.clone();
        w.edit(change).unwrap();
        assert_eq!(w.tabs.len(), 1);
        w.space_last_cwd.insert("a".into(), "/last".into());
        let before = serde_json::to_value(&w).unwrap();
        let mut remove = confirmed.clone();
        // The window can have refreshed before the user presses confirm.
        w.stamp(&mut remove);
        assert!(w.edit(remove).is_err());
        assert_eq!(serde_json::to_value(&w).unwrap(), before);
        w.edit(Edit::DeleteSpace(w.space_removal("a"))).unwrap();
        assert!(w.tabs.is_empty());
        assert!(!w.space_last_cwd.contains_key("a"));
    }
}

#[test]
fn removing_the_confirmed_tabs_ignores_order_titles_and_other_spaces() {
    let mut w = snapshot();
    add_tab(&mut w, "one");
    add_tab(&mut w, "two");
    let confirmed = w.space_removal("a");
    w.edit(Edit::MoveTab {
        id: "tab-one".into(),
        before: None,
    })
    .unwrap();
    w.edit(Edit::RenameTab {
        id: "tab-two".into(),
        title: "renamed".into(),
    })
    .unwrap();
    add_terminal(&mut w, "outside");
    w.edit(Edit::CreateTab {
        tab: Tab {
            id: "kept".into(),
            space: "b".into(),
            layout: Some(Layout::Leaf("outside".into())),
            ..w.tabs[0].clone()
        },
    })
    .unwrap();
    let remove = Edit::DeleteSpace(confirmed);
    let wire = serde_json::to_value(&remove).unwrap();
    assert!(wire.get("RemoveSpace").is_none());
    assert!(serde_json::from_str::<Edit>(r#"{"RemoveSpace":{"id":"a"}}"#).is_err());
    assert!(serde_json::from_str::<Edit>(r#"{"DeleteSpace":{"id":"a"}}"#).is_err());
    w.edit(serde_json::from_value(wire).unwrap()).unwrap();
    assert_eq!(w.tabs.len(), 1);
    assert_eq!(w.tab_terminals("kept"), ["outside"]);
    assert_eq!(w.spaces.len(), 1);
    assert_eq!(w.spaces[0].id, "b");
}

#[test]
fn close_tab_with_changed_contents_is_refused_as_a_control() {
    let mut w = snapshot();
    add_tab(&mut w, "new");
    let result = w.edit(Edit::CloseTab {
        id: "tab-new".into(),
        expect: Some(vec!["earlier".into()]),
    });
    assert!(result.is_err());
    assert_eq!(w.tab_terminals("tab-new"), ["new"]);
}
