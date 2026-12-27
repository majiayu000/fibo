//! Drive the same sidebar actions on two hosts whose spaces have the same id.
use super::*;
use crate::{
    machines::{Link, Remote, Spec},
    workbench::tests::bench,
};
use fibo_core::sidebar::Grouping;

fn empty_workspace() -> Workspace {
    let mut w = Workspace::default();
    w.spaces.push(Space {
        id: "space".into(),
        name: "Shared".into(),
        cwd: "/project".into(),
    });
    w
}

fn hosts(cx: &mut gpui::VisualTestContext) -> Entity<Workbench> {
    let here = bench(cx, "here", empty_workspace());
    for name in ["a", "b"] {
        let ws = empty_workspace();
        add_remote(cx, &here, name, ws);
    }
    here
}

fn add_remote(
    cx: &mut gpui::VisualTestContext,
    here: &Entity<Workbench>,
    name: &str,
    ws: Workspace,
) {
    let spaces = fibo_core::remote_cards::spaces(&ws).0;
    let far = bench(cx, name, ws);
    far.update(cx, |w, _| w.store.begin_busy(None));
    here.update(cx, |w, _| {
        let machine = Remote::new(Spec::new(name.to_owned()));
        {
            let mut v = machine.view.lock().unwrap();
            v.link = Link::Online;
            v.snapshot = Some((name.into(), 1));
            v.spaces = spaces;
        }
        w.machines.push(machine);
        w.hosts.views.push((name.to_owned(), far));
        w.refresh_remote_waiting();
    });
}

#[gpui::test]
fn scope_follows_visible_host(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let here = hosts(cx);
    here.update(cx, |w, cx| {
        w.sidebar.apply_preset("machine-rail");
        w.set_machine_scope(Some("b".into()));
        w.sidebar.apply_preset("machine-fold");
        let old = SpaceFilter::new(Some("a"), "space");
        w.click_space_chip(old.clone(), cx);
        w.sidebar.apply_preset("machine-rail");
        let rows = w.listed_remote_rows(cx);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].host, "b");
        assert!(
            w.session_list(Default::default(), None, &[], cx)
                .0
                .is_empty()
        );
        assert_eq!(w.empty_space_target(w.local_hidden()), None);
        assert!(w.sidebar.space_filter.is_none());
        w.click_space_chip(SpaceFilter::new(Some("b"), "space"), cx);
        let target = w.empty_space_target(w.local_hidden()).unwrap().clone();
        assert_eq!(target.host.as_deref(), Some("b"));
        w.open_empty_space(&old, "a", cx);
        w.open_empty_space(&target, "retired", cx);
        assert!(
            w.hosts
                .views
                .iter()
                .all(|(_, owner)| owner.update(cx, |o, _| {
                    o.store.end_busy();
                    let no_launch = o.store.next_launch().is_none();
                    o.store.begin_busy(None);
                    no_launch
                }))
        );
        w.open_empty_space(&target, "b", cx);
        for (host, owner) in &w.hosts.views {
            owner.update(cx, |owner, _| {
                owner.store.end_busy();
                assert_eq!(owner.store.next_launch().is_some(), host == "b");
                if host == "b" {
                    assert_eq!(owner.nav.space, "space");
                }
            });
        }
    });
}

#[gpui::test]
fn local_alias_fold_isolated(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let here = bench(cx, "here", empty_workspace());
    here.update(cx, |w, _| {
        assert!(Spec::valid_host("local"));
        w.machines.push(Remote::new(Spec::new("local".to_owned())));
        w.sidebar.apply_preset("machine-fold");
        let remote = Workbench::machine_section_key("local");
        w.sidebar.toggled.insert(remote.clone(), false);
        assert!(!w.local_hidden());
        w.sidebar.toggled.insert(remote.clone(), true);
        w.sidebar.toggled.insert("machine:local".into(), false);
        w.sidebar.space_filter = Some(SpaceFilter::local("space".into()));
        assert!(w.local_hidden());
        assert!(w.empty_space_target(w.local_hidden()).is_none());
        assert!(w.sidebar.open(&remote, false));
        w.sidebar.toggled.insert("machine:local".into(), true);
        assert!(w.empty_space_target(w.local_hidden()).is_some());
    });
}

#[gpui::test]
fn overflow_reveals_target(cx: &mut gpui::TestAppContext) {
    use fibo_core::layout::Layout;
    let cx = cx.add_empty_window();
    let mut ws = fibo_core::sample::every_state();
    ws.agent_sessions.retain(|s| s.id == "running");
    ws.tabs.retain(|t| t.id == "tab-running");
    ws.terminals.retain(|t| t.id == "pty-running");
    let mut w = ws.clone();
    for i in 0..100 {
        let mut s = ws.agent_sessions[0].clone();
        let mut terminal = ws.terminals[0].clone();
        let mut tab = ws.tabs[0].clone();
        s.id = format!("running-{i}");
        terminal.id = format!("pty-{i}");
        tab.id = format!("tab-{i}");
        tab.layout = Some(Layout::Leaf(terminal.id.clone()));
        s.terminal = Some(terminal.id.clone());
        w.content
            .insert(s.id.clone(), ws.content["running"].clone());
        w.agent_sessions.push(s);
        w.tabs.push(tab);
        w.terminals.push(terminal);
    }
    let here = bench(cx, "here", w.clone());
    add_remote(cx, &here, "b", w);
    here.update(cx, |w, cx| {
        w.store.begin_busy(None);
        w.sidebar.apply_preset("directory");
        w.sidebar.space_filter = Some(SpaceFilter::local("space".into()));
        w.overview.filter_space = Some(SpaceFilter::local("else".into()));
        w.overview.changed_only = true;
        w.overview.agent = Some(Agent::Codex);
        let rows = w.sidebar_rows(w.space_filter(), Grouping::Directory);
        assert_eq!(rows.open.len(), 101);
        assert_eq!(w.session_list(rows, None, &[], cx).1, 1);
        w.local_overflow(false, cx);
        assert!(
            w.workspace
                .agent_sessions
                .iter()
                .all(|s| w.matches_filter(s))
        );
        assert_eq!(w.overview.local_space(), Some("space"));
        assert_eq!(w.overview.agent, None);
        assert!(!w.overview.changed_only);

        w.sidebar.space_filter = Some(SpaceFilter::new(Some("b"), "space"));
        let space = w.machine_space_of(0).unwrap().id;
        let rows = w
            .machine_list(0, Some(&space), Grouping::Directory, cx)
            .unwrap();
        assert_eq!(rows.open.len(), 101);
        let remote = w.sidebar_owner(0).unwrap();
        remote.update(cx, |owner, _| {
            owner.overview.filter_space = Some(SpaceFilter::local("else".into()));
            owner.overview.agent = Some(Agent::Codex);
            owner.overview.changed_only = true;
        });
        assert!(!w.remote_overflow("b", "retired", Some(space.clone()), false, cx));
        assert_eq!(remote.read(cx).overview.local_space(), Some("else"));
        assert!(w.remote_overflow("b", "b", Some(space), false, cx));
        let owner = remote.read(cx);
        assert_eq!(owner.overview.local_space(), Some("space"));
        assert!(
            owner
                .workspace
                .agent_sessions
                .iter()
                .all(|s| owner.matches_filter(s))
        );
        assert!(!owner.overview.changed_only && owner.overview.agent.is_none());
    });
}

/// Re-run one seed with FIBO_SCOPE_SEED=<seed>. No global preferences are written.
#[gpui::test]
fn switch_refresh_replay(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let single = std::env::var("FIBO_SCOPE_SEED")
        .ok()
        .map(|s| s.parse::<u64>().unwrap());
    for seed in single.map_or(0..=31, |s| s..=s) {
        let here = hosts(cx);
        here.update(cx, |w, cx| {
            let mut state = seed;
            let mut steps = Vec::new();
            let mut selected: Option<&str> = None;
            let mut scoped = true;
            w.sidebar.apply_preset("recent");
            for step in 0..32 {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                let action = (state >> 32) % 9;
                match action {
                    0..=3 => {
                        let preset = ["machine-rail", "machine-fold", "recent", "directory"]
                            [action as usize];
                        scoped = matches!(preset, "machine-rail" | "recent");
                        w.sidebar.apply_preset(preset);
                        steps.push(preset.to_owned());
                    }
                    4..=6 if scoped => {
                        let host = [Some("a"), Some("b"), None][(action - 4) as usize];
                        selected = host;
                        w.set_machine_scope(host.map(str::to_owned));
                        w.sidebar.space_filter = None;
                        steps.push(format!("select {host:?}"));
                    }
                    7 => {
                        let index = (state % 2) as usize;
                        let mut v = w.machines[index].view.lock().unwrap();
                        let name = v.spec.host.clone();
                        v.snapshot = Some((name.clone(), step + 2));
                        drop(v);
                        w.refresh_remote_waiting();
                        steps.push(format!("refresh {name}"));
                    }
                    _ => {
                        let host = if scoped {
                            selected
                        } else {
                            [None, Some("a"), Some("b")][(state % 3) as usize]
                        };
                        if host.is_none() {
                            selected = None;
                        }
                        w.click_space_chip(SpaceFilter::new(host, "space"), cx);
                        steps.push(format!("space {host:?}"));
                    }
                }
                let visible = selected.filter(|_| scoped);
                if let Some(host) = visible {
                    let lists = w.listed_remote_rows(cx);
                    assert_eq!(
                        lists
                            .iter()
                            .map(|list| list.host.as_str())
                            .collect::<Vec<_>>(),
                        [host],
                        "seed {seed}, step {step}: {steps:?}"
                    );
                }
                if let Some(target) = w.empty_space_target(w.local_hidden()) {
                    assert_eq!(
                        target.host.as_deref(),
                        visible,
                        "seed {seed}, step {step}: {steps:?}"
                    );
                }
            }
        });
    }
}
