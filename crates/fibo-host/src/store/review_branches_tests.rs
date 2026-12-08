use super::*;
use fibo_core::{
    model::Edit,
    workspace_delta::{apply, diff},
};

#[test]
fn manual_branch_keeps_its_exact_parent_across_reopen() {
    let root = std::env::temp_dir().join(format!("fibo-branch-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let (store, _) = Store::open(&root).unwrap();
    store.0.execute_batch("DROP TABLE review_branches").unwrap();
    drop(store);

    let (mut store, before) = Store::open(&root).unwrap();
    assert!(before.review_branches.is_empty());
    let mut w = before.clone();
    for id in ["parent", "selected", "other"] {
        w.agent_sessions.push(
            AgentSession {
                id: id.into(),
                runtime: Agent::Codex,
                cli_session_id: format!("cli-{id}"),
                terminal: None,
                current: false,
                task: None,
                outcome: Outcome::Open,
                updated: fibo_core::content::now(),
                cwd: "/tmp".into(),
                transcript: String::new(),
                binding: None,
                name: "Same title".into(),
            }
            .into(),
        );
    }
    let link = |parent: &str, child: &str, attach| Edit::ReviewBranch {
        parent: parent.into(),
        child: child.into(),
        attach,
    };
    assert!(w.edit(link("missing", "selected", true)).is_err());
    assert!(w.edit(link("parent", "parent", true)).is_err());
    w.edit(link("parent", "selected", true)).unwrap();
    assert!(w.edit(link("selected", "parent", true)).is_err());
    assert!(w.edit(link("other", "selected", true)).is_err());
    assert!(w.edit(link("other", "selected", false)).is_err());

    let (full, base) = diff(before.clone(), None, true).unwrap();
    let snapshot = apply(full, None).unwrap();
    let (delta, _) = diff(w.clone(), Some(&base), true).unwrap();
    assert_eq!(
        apply(delta, Some(&snapshot))
            .unwrap()
            .workspace
            .review_branches,
        w.review_branches
    );

    store.save(&before, &w).unwrap();
    drop(store);
    let (mut store, loaded) = Store::open(&root).unwrap();
    assert_eq!(loaded.review_branches, w.review_branches);
    assert_eq!(
        loaded.review_branches.get("selected").map(String::as_str),
        Some("parent")
    );
    assert!(!loaded.review_branches.contains_key("other"));
    let mut unlinked = loaded.clone();
    unlinked.edit(link("parent", "selected", false)).unwrap();
    store.save(&loaded, &unlinked).unwrap();
    drop(store);
    let (store, loaded) = Store::open(&root).unwrap();
    assert!(loaded.review_branches.is_empty());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
