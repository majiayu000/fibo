use fibo_core::layout::Layout;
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
    let mut rename = Edit::UpdateSpace(Space {
        name: "new".into(),
        ..original.clone()
    });
    let mut relocate = Edit::UpdateSpace(Space {
        cwd: "/example/new".into(),
        ..original
    });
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

fn add_tab(w: &mut Workspace, terminal: &str) {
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
    let mut remove = Edit::RemoveSpace { id: "a".into() };
    w.stamp(&mut remove);
    add_tab(&mut w, "new");
    let before = w.tab_terminals("tab-new");
    let result = w.edit(remove);
    let after = w.tab_terminals("tab-new");
    assert!(
        result.is_err() && before == after,
        "remove={result:?}, terminals before={before:?}, after={after:?}"
    );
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
