use super::*;

#[gpui::test]
fn audit_parity_history_cutoff_after_space_selection(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    for count in [49, 50, 52] {
        let mut ws = crate::workbench::tests::fixture();
        ws.tabs.clear();
        ws.terminals.clear();
        ws.spaces.push(Space {
            id: "b".into(),
            name: "B".into(),
            cwd: "/second".into(),
        });
        let sample = ws.agent_sessions[0].clone();
        ws.agent_sessions.clear();
        for i in 0..=count {
            let mut s = sample.clone();
            s.id = format!("h{i}");
            s.cli_session_id = format!("cli-{i}");
            s.terminal = Some(format!("missing-{i}"));
            s.cwd = if i == 0 {
                "/tmp".into()
            } else {
                "/second".into()
            };
            s.outcome = Outcome::Open;
            s.updated = now() - 1000 + i;
            ws.content.insert(
                s.id.clone(),
                Content {
                    interactive: true,
                    turn: Turn::Completed,
                    updated: s.updated,
                    ..Default::default()
                }
                .into(),
            );
            ws.agent_sessions.push(s);
        }
        let local = bench(cx, "here", Workspace::default());
        let remote = bench(cx, "same-instance", ws);
        remote.update(cx, |owner, _| {
            owner.hosts.embedded = true;
            owner.store.begin_busy(None);
        });
        local.update_in(cx, |w, window, cx| {
            let route = alias("far");
            route.view.lock().unwrap().spaces =
                fibo_core::remote_cards::spaces(&remote.read(cx).workspace).0;
            w.machines.push(route);
            w.hosts.views.push(("far".into(), remote.clone()));
            w.sidebar.preset = "recent".into();
            w.sidebar.machine_scope = Some("far".into());
            w.sidebar.space_filter = Some(SpaceFilter::new(Some("far"), "space"));
            assert_eq!(w.machine_scope(), Some(0));
            assert_eq!(w.machine_space_of(0).unwrap().id, "space");
            let owner = remote.read(cx);
            let local_count = owner
                .workspace
                .agent_sessions
                .iter()
                .filter(|s| {
                    owner.session_hidden(s).is_none()
                        && owner.session_closed(s)
                        && owner.workspace.session_space(s) == Some("space")
                })
                .count();
            assert_eq!(local_count, 1);
            let selected = w.listed_remote_rows(cx).pop().unwrap();
            assert_eq!(
                selected.pinned.len() + selected.open.len() + selected.closed.len(),
                local_count,
                "{count} newer sessions in a different space"
            );
            assert_eq!(selected.closed[0].l.0.id, "h0");
            assert!(selected.overflow == 0);
            w.sidebar.preset = "machine-rail".into();
            assert_eq!(w.listed_remote_rows(cx)[0].closed[0].l.0.id, "h0");
            if count == 52 {
                w.sidebar.space_filter = Some(SpaceFilter::new(Some("far"), "b"));
                let selected = w.listed_remote_rows(cx).pop().unwrap();
                assert_eq!(selected.closed.len(), 50);
                assert_eq!(selected.closed[0].l.0.id, "h52");
                assert_eq!(selected.closed[49].l.0.id, "h3");
                assert_eq!((selected.host.as_str(), selected.overflow), ("far", 2));
                w.show_closed(Some("far"), window, cx);
                assert_eq!(w.hosts.showing.as_deref(), Some("far"));
                assert!(!w.overview.closed_only);
                let owner = remote.read(cx);
                assert!(owner.overview.closed_only);
                assert_eq!(owner.overview.local_space(), Some("b"));
                assert_eq!(
                    owner
                        .workspace
                        .agent_sessions
                        .iter()
                        .filter(|s| owner.matches_filter(s))
                        .count(),
                    52
                );
                w.leave_host(cx);
                w.sidebar.preset = "recent".into();
                w.sidebar.machine_scope = None;
                w.sidebar.space_filter = None;
                let mixed = w.listed_remote_rows(cx).pop().unwrap();
                assert_eq!(mixed.closed.len(), 50);
                assert_eq!((mixed.host.as_str(), mixed.overflow), ("far", 3));

                // A link rendered just before disconnect must not open local history.
                w.machines[0].view.lock().unwrap().link = Link::Offline("gone".into());
                w.show_closed(Some("far"), window, cx);
                assert!(w.error.is_some());
                assert!(w.hosts.showing.is_none());
                assert!(!w.overview.closed_only);
            }
        });
    }
}

#[gpui::test]
fn audit_parity_sidebar_todos_follow_the_local_list(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", audit_active());
    local.update(cx, |w, _| {
        w.nav.space = "space".into();
        w.machines.push(alias("far"));
        w.tasks.todos_open = true;
        assert!(w.space_todos().unwrap().0.is_empty());
        for (id, space) in [("open", "space"), ("done", "space"), ("other", "b")] {
            w.workspace.tasks.push(Task {
                id: id.into(),
                space: space.into(),
                title: id.into(),
                description: String::new(),
                acceptance: vec![],
                agent: Agent::Codex,
            });
        }
        w.workspace
            .task_outcomes
            .insert("done".into(), Outcome::Completed);
        for preset in ["recent", "machine-rail"] {
            w.sidebar.preset = preset.into();
            w.sidebar.machine_scope = Some("far".into());
            assert!(w.space_todos().is_none());
            w.sidebar.machine_scope = None;
            let (front, folded) = w.space_todos().unwrap();
            assert_eq!(front.len(), 1);
            assert_eq!(front[0].id, "open");
            assert_eq!(folded[0].id, "done");
            assert!(w.tasks.todos_open);
        }
        w.sidebar.preset = "machine-fold".into();
        w.sidebar.toggled.insert("machine:local".into(), false);
        assert!(w.space_todos().is_none());
    });
}

#[gpui::test]
fn audit_parity_sidebar_pins_and_directory_use_the_same_order(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let mut ws = audit_active();
    let sample = ws.agent_sessions.pop().unwrap();
    ws.terminals[1].state = ProcessState::Running;
    ws.pinned_terminals = Some(vec!["t0".into(), "t2".into()]);
    let at = now();
    for (id, terminal, seconds) in [
        ("old-pin", "t0", 300),
        ("new-pin", "t2", 10),
        ("a", "t1", 30),
        ("b", "t3", 30),
        ("closed", "gone", 20),
        ("settled", "gone-2", 20),
    ] {
        let mut s = sample.clone();
        s.id = id.into();
        s.cli_session_id = id.into();
        s.terminal = Some(terminal.into());
        s.current = !terminal.starts_with("gone");
        if id == "settled" {
            s.outcome = Outcome::Completed;
        }
        let running = id == "old-pin";
        ws.content.insert(
            id.into(),
            Content {
                interactive: true,
                turn: if running {
                    Turn::Running
                } else {
                    Turn::Completed
                },
                turn_started: at - seconds,
                updated: if running { at } else { at - seconds },
                ..Default::default()
            }
            .into(),
        );
        ws.agent_sessions.push(s);
    }
    let local = bench(cx, "here", ws.clone());
    let remote = bench(cx, "same-instance", ws);
    remote.update(cx, |owner, _| owner.hosts.embedded = true);
    local.update(cx, |w, cx| {
        let route = alias("far");
        route.view.lock().unwrap().pins = w.workspace.pinned_terminals.clone();
        w.machines.push(route);
        w.hosts.views.push(("far".into(), remote));
        w.sidebar.preset = "recent".into();
        let home = w.sidebar_rows(None, fibo_core::sidebar::Grouping::Directory);
        let pinned: Vec<_> = home.pinned.iter().map(|l| l.0.id.as_str()).collect();
        let open: Vec<_> = home.open.iter().map(|l| l.0.id.as_str()).collect();
        assert_eq!(pinned, ["new-pin", "old-pin"]);
        assert_eq!(open, ["b", "a"]);
        assert_eq!(home.recent_closed, 1);
        let mixed = w.listed_remote_rows(cx).pop().unwrap();
        assert_eq!(mixed.closed.len(), 2);
        assert_eq!(mixed.overflow, 0);
        let directory = w
            .machine_list(0, None, fibo_core::sidebar::Grouping::Directory, cx)
            .unwrap();
        assert!(directory.closed.is_empty());
        assert_eq!(
            (directory.host.as_str(), directory.recent_closed),
            ("far", 1)
        );
        for rows in [mixed, directory] {
            assert_eq!(
                rows.pinned
                    .iter()
                    .map(|r| r.l.0.id.as_str())
                    .collect::<Vec<_>>(),
                pinned
            );
            assert_eq!(
                rows.open
                    .iter()
                    .map(|r| r.l.0.id.as_str())
                    .collect::<Vec<_>>(),
                open
            );
        }
    });
}

#[gpui::test]
fn audit_parity_sidebar_local_alias_folds_independently(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", Workspace::default());
    local.update(cx, |w, _| {
        assert!(Spec::valid_host("local"));
        w.machines.push(alias("local"));
        w.sidebar.preset = "machine-fold".into();
        let remote = Workbench::machine_section_key("local");
        assert_ne!(remote, "machine:local");
        assert_ne!(
            format!("{remote}:older"),
            Workbench::machine_section_key("local:older")
        );
        w.sidebar.toggled.insert(remote.clone(), false);
        assert!(!w.local_hidden());
        w.sidebar.toggled.insert("machine:local".into(), false);
        w.reveal_machine(Some(0), None);
        assert!(w.local_hidden());
        assert!(w.sidebar.open(&remote, false));
        w.sidebar.toggled.insert(remote.clone(), false);
        w.reveal_machine(None, None);
        assert!(!w.local_hidden());
        assert!(!w.sidebar.open(&remote, true));
    });
}

#[gpui::test]
fn audit_parity_sidebar_space_tag_uses_its_own_chip_color(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let mut ws = audit_active();
    ws.spaces.push(Space {
        id: "other".into(),
        name: "Other".into(),
        cwd: "/other".into(),
    });
    let local = bench(cx, "here", ws.clone());
    ws.spaces[0].name = "Remote".into();
    ws.spaces.reverse();
    let remote = bench(cx, "same-instance", ws);
    local.update(cx, |w, cx| {
        w.machines.push(alias("far"));
        w.hosts.views.push(("far".into(), remote.clone()));
        w.sidebar.preset = "recent".into();
        let rows = w.listed_remote_rows(cx);
        let row = &rows[0].open[0];
        let id = row.from.workspace.session_space(row.l.0).unwrap();
        assert_eq!(id, "space");
        let chip = remote.read(cx).space_mesh(id);
        assert_ne!(chip, w.space_mesh(id));
        assert_eq!(w.row_space_tag(Some(row), id), Some(("Remote", chip)));
        assert_eq!(w.row_space_tag(None, id), Some(("Space", w.space_mesh(id))));
    });
}
