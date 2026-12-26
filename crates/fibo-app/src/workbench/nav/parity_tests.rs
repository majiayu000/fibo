// These tests assert the intended behavior. Everything stays on the test dispatcher.
fn audit_active() -> Workspace {
    let mut w = crate::workbench::tests::fixture();
    let s = &mut w.agent_sessions[0];
    s.current = true;
    s.terminal = Some("t0".into());
    s.outcome = Outcome::Open;
    w.content.insert(
        s.id.clone(),
        Content {
            interactive: true,
            turn: Turn::Completed,
            updated: now(),
            ..Default::default()
        }
        .into(),
    );
    w
}

#[gpui::test]
fn audit_parity_disconnection_drops_only_its_session_editor(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", audit_active());
    let ssh = bench(cx, "same-instance", audit_active());
    let relay = bench(cx, "same-instance", audit_active());
    relay.update(cx, |r, _| {
        r.store.begin_busy(None);
    });
    local.update_in(cx, |w, window, cx| {
        w.machines = vec![alias("ssh"), alias("relay")];
        w.hosts.views = vec![("ssh".into(), ssh), ("relay".into(), relay.clone())];
        w.dispatch_session_action(
            Some("relay"),
            "history",
            &sidebar_list::SessionAction::Rename,
            window,
            cx,
        );
        w.forget_sidebar_controls("ssh", cx);
        let (_, field, _) = relay.read(cx).layout.renaming_session.as_ref().unwrap();
        assert!(field.focus_handle(cx).is_focused(window));
    });
    let old_field = relay.read_with(cx, |r, _| {
        r.layout.renaming_session.as_ref().unwrap().1.clone()
    });
    old_field.update(cx, |f, _| f.set_text("unsaved"));
    local.update_in(cx, |w, window, cx| {
        w.machines[1].view.lock().unwrap().link = Link::Offline("lost".into());
        assert!(w.sidebar_owner(1).is_none());
        w.forget_sidebar_controls("relay", cx);
        assert!(relay.read(cx).layout.renaming_session.is_none());
        assert!(w.nav.pending_focus);
        window.focus(&w.overview.focus, cx);
    });
    // A cached row may still hold its old field until the next paint.
    old_field.update(cx, |_, cx| cx.emit(crate::ui::field::FieldEvent::Submit));
    old_field.update(cx, |_, cx| cx.emit(crate::ui::field::FieldEvent::ClickOut));
    cx.run_until_parked();
    relay.update(cx, |r, _| {
        r.store.end_busy();
        assert!(r.store.next_queued().is_none());
    });
}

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
            let selected = w.listed_remote_rows(cx);
            assert_eq!(
                selected.len(),
                local_count,
                "{count} newer sessions in a different space"
            );
            assert_eq!(selected.closed[0].l.0.id, "h0");
            assert!(selected.closed_links.is_empty());
            w.sidebar.preset = "machine-rail".into();
            assert_eq!(w.listed_remote_rows(cx).closed[0].l.0.id, "h0");
            if count == 52 {
                w.sidebar.space_filter = Some(SpaceFilter::new(Some("far"), "b"));
                let selected = w.listed_remote_rows(cx);
                assert_eq!(selected.closed.len(), 50);
                assert_eq!(selected.closed[0].l.0.id, "h52");
                assert_eq!(selected.closed[49].l.0.id, "h3");
                assert_eq!(selected.closed_links, [("far".to_owned(), 2)]);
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
                let mixed = w.listed_remote_rows(cx);
                assert_eq!(mixed.closed.len(), 50);
                assert_eq!(mixed.closed_links, [("far".to_owned(), 3)]);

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
        let home = w.sidebar_sessions(None);
        let pinned: Vec<_> = home.pinned.iter().map(|l| l.0.id.as_str()).collect();
        let open: Vec<_> = home.open.iter().map(|l| l.0.id.as_str()).collect();
        assert_eq!(pinned, ["new-pin", "old-pin"]);
        assert_eq!(open, ["b", "a"]);
        assert_eq!(home.closed_count(w), 1);
        let mixed = w.listed_remote_rows(cx);
        assert_eq!(mixed.closed.len(), 2);
        assert!(mixed.closed_links.is_empty());
        let mut directory = sidebar_machines::MachineRows::default();
        w.add_machine_rows(0, None, true, &mut directory, cx);
        assert!(directory.closed.is_empty());
        assert_eq!(directory.closed_links, [("far".to_owned(), 1)]);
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
        let row = &rows.open[0];
        let id = row.from.workspace.session_space(row.l.0).unwrap();
        assert_eq!(id, "space");
        let chip = remote.read(cx).space_mesh(id);
        assert_ne!(chip, w.space_mesh(id));
        assert_eq!(w.row_space_tag(Some(row), id), Some(("Remote", chip)));
        assert_eq!(w.row_space_tag(None, id), Some(("Space", w.space_mesh(id))));
    });
}

#[gpui::test]
fn audit_parity_local_peek_supersedes_pending_remote_notice(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", audit_active());
    let far = bench(cx, "same-instance", Workspace::default());
    far.update(cx, |r, _| {
        r.store.begin_busy(None);
    });
    local.update_in(cx, |w, window, cx| {
        cx.set_global(crate::ui::peek::PeekChoice(true));
        w.machines.push(alias("relay"));
        w.hosts.views.push(("relay".into(), far.clone()));
        w.refresh_remote_waiting();
        w.open_notice("fibo-host:same-instance:fork", window, cx);
        assert!(w.pending_route.is_some());
        let from = w.spot(cx);
        let chosen = w.workspace.agent_sessions[0].clone();
        w.click_row(None, &chosen, None, window, cx);
        assert_ne!(w.spot(cx), from);
        assert!(w.pending_route.is_none() && w.error.is_none());
        // Clicking the same preview again must also cancel a newer wait,
        // even though the position is identical before and after the click.
        w.open_notice("fibo-host:same-instance:fork", window, cx);
        assert!(w.pending_route.is_some());
        w.click_row(None, &chosen, None, window, cx);
        assert!(w.pending_route.is_none() && w.error.is_none());
        assert_eq!(w.in_front(cx).as_deref(), Some("history"));
        far.update(cx, |r, _| r.workspace = question());
        w.open_pending_route(window, cx);
        assert_eq!(
            w.in_front(cx).as_deref(),
            Some("history"),
            "after delayed reply, shown host = {:?}",
            w.hosts.showing
        );
        assert_eq!(w.visual_lit_rows(cx), ["history"]);
        assert!(w.visual_peek_focused(window, cx));
    });
}

#[gpui::test]
fn audit_parity_back_restores_the_local_peek_over_its_original_alias(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", audit_active());
    let ssh = bench(cx, "same-instance", audit_active());
    let relay = bench(cx, "same-instance", audit_active());
    for view in [&local, &ssh, &relay] {
        view.update(cx, |w, cx| {
            w.store.begin_busy(None);
            w.open_space_tab("space", cx);
        });
    }
    local.update_in(cx, |w, window, cx| {
        cx.set_global(crate::ui::peek::PeekChoice(true));
        w.machines = vec![alias("ssh"), alias("relay")];
        w.hosts.views = vec![("ssh".into(), ssh), ("relay".into(), relay.clone())];
        w.refresh_remote_waiting();
        w.draw_host("relay".into(), cx);
        let row = w.workspace.agent_sessions[0].clone();
        w.click_row(None, &row, None, window, cx);
        let from = w.spot(cx);
        assert!(w.visual_peek_focused(window, cx));
        w.open_notice("fibo-host:same-instance:history", window, cx);
        assert!(w.shows_host(Some("ssh")));
        assert!(w.peek.is_none());
        w.go_back(window, cx);
        assert!(w.shows_host(Some("relay")));
        w.sync_panes(cx);
        assert_eq!(w.spot(cx), from);
        assert!(relay.read(cx).hosts.go.is_none());
        assert!(w.visual_peek_focused(window, cx));
        assert_eq!(w.visual_lit_rows(cx), ["history"]);
        w.show_home(window, cx);
        assert!(w.shows_host(None) && w.peek.is_none());
    });
}

#[gpui::test]
fn audit_parity_quiet_remote_row_opens_when_peek_enabled(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", audit_active());
    let mut ws = audit_active();
    ws.spaces.push(Space {
        id: "second".into(),
        name: "Second".into(),
        cwd: "/second".into(),
    });
    ws.edit(Edit::SetSpaceQuiet {
        id: "space".into(),
        quiet: true,
    })
    .unwrap();
    assert!(ws.terminal_quiet("t0"));
    let chosen = ws.agent_sessions[0].clone();
    let cards = fibo_core::remote_cards::cards(&ws, &Default::default(), now());
    assert!(!cards.iter().any(|c| c.id == "t0"));
    let remote = bench(cx, "same-instance", ws);
    local.update_in(cx, |w, window, cx| {
        cx.set_global(crate::ui::peek::PeekChoice(true));
        w.store.begin_busy(None);
        w.open_space_tab("space", cx);
        let route = alias("far");
        route.view.lock().unwrap().terminals = cards;
        w.machines.push(route);
        w.hosts.views.push(("far".into(), remote.clone()));
        assert!(w.sidebar_owner(0).is_some());
        w.click_row(Some("far"), &chosen, None, window, cx);
        assert!(
            w.peek.is_some() || w.hosts.showing.is_some() || w.error.is_some(),
            "online quiet row produced no peek, no navigation and no error"
        );
        let peek = w.peek.as_ref().unwrap();
        let target = peek.remote.as_ref().unwrap();
        assert_eq!(target.machine, "far");
        assert_eq!(target.terminal, "t0");
        assert_eq!(peek.session, "history");
        assert_eq!(w.in_front(cx).as_deref(), Some("remote:same-machine:t0"));
        assert!(w.visual_peek_focused(window, cx));
        // A notice for the identical local ids goes home. Back reopens
        // the quiet conversation without making it a listed card.
        w.open_notice("history", window, cx);
        assert_eq!(w.visual_lit_rows(cx), ["history"]);
        w.go_back(window, cx);
        assert_eq!(w.in_front(cx).as_deref(), Some("remote:same-machine:t0"));
        assert!(w.visual_peek_focused(window, cx));
        assert!(remote.read(cx).workspace.terminal_quiet("t0"));
        assert!(w.session_rows_of(0, cx).is_empty());
        assert_eq!(w.remote_needs(0), 0);
    });
}

#[gpui::test]
fn audit_parity_no_unconditional_close_before_task_receipt(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let mut ws = audit_active();
    ws.tasks.push(Task {
        id: "test".into(),
        space: "space".into(),
        title: "fixture".into(),
        description: String::new(),
        acceptance: vec![],
        agent: Agent::Codex,
    });
    ws.agent_sessions[0].task = Some("test".into());
    let owner = bench(cx, "same-instance", ws);
    owner.update(cx, |w, cx| {
        w.nav.zoomed = Some("t0".into());
        w.store.begin_busy(None);
        w.complete_todo("test", cx);
        w.end_busy();
        let first = w.store.next_queued().unwrap().0;
        assert!(matches!(
            first,
            Request::Edit {
                edit: Edit::SetTaskOutcome { .. },
                ..
            }
        ));
        assert_eq!(w.nav.zoomed.as_deref(), Some("t0"));
        assert!(w.store.next_queued().is_none(), "close before receipt");
        // Even an accepted plain edit lacks the original run and version.
        let mut saved = w.workspace.clone();
        if let Request::Edit { edit, .. } = &first {
            saved.edit(edit.clone()).unwrap();
        }
        let mut receipt = requests::Receipt::new(
            &first,
            &fibo_core::delivery::Settled::Confirmed(Reply::Workspace(saved)),
            true,
            SystemTime::now(),
        );
        assert!(w.settle_mark(&first, &mut receipt, cx));
        assert!(receipt.notice.is_some());
        assert!(w.store.next_queued().is_none());
        assert_eq!(w.nav.zoomed.as_deref(), Some("t0"));
    });
}

#[gpui::test]
fn audit_parity_switch_space_clears_incompatible_peek(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let mut ws = audit_active();
    ws.spaces.push(Space {
        id: "b".into(),
        name: "B".into(),
        cwd: "/other".into(),
    });
    ws.tabs[0].layout = Some(Layout::Leaf("t0".into()));
    ws.tabs.push(Tab {
        id: "tab-b".into(),
        title: "B".into(),
        space: "b".into(),
        default_task: None,
        layout: Some(Layout::Leaf("t2".into())),
    });
    ws.terminals[2].space = "b".into();
    let local = bench(cx, "here", ws);
    let far = bench(cx, "same-instance", Workspace::default());
    local.update_in(cx, |w, window, cx| {
        cx.set_global(crate::ui::peek::PeekChoice(true));
        w.store.begin_busy(None);
        w.open_space_tab("space", cx);
        let route = alias("far");
        let card = route.view.lock().unwrap().terminals[0].clone();
        w.machines.push(route);
        w.hosts.views.push(("far".into(), far));
        w.open_remote_peek(0, card, "far", window, cx);
        assert!(w.peek.is_some());
        w.click_space_chip(SpaceFilter::new(None, "b"), cx);
        assert_eq!(w.nav.space, "b");
        assert_eq!(w.nav.focused.as_deref(), Some("t2"));
        assert!(w.layout.panes.contains_key("t2"));
        assert!(w.nav.pending_focus);
        assert_eq!(w.in_front(cx).as_deref(), Some("t2"));
        assert!(
            w.peek.is_none(),
            "focus requested = {}, selected = {:?}, front = {:?}",
            w.nav.pending_focus,
            w.nav.focused,
            w.in_front(cx)
        );
    });
}

#[gpui::test]
fn audit_parity_filtering_keeps_the_peek_but_opening_a_remote_space_replaces_it(
    cx: &mut TestAppContext,
) {
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", audit_active());
    let far = bench(cx, "same-instance", audit_active());
    far.update(cx, |r, _| {
        r.store.begin_busy(None);
    });
    local.update_in(cx, |w, window, cx| {
        cx.set_global(crate::ui::peek::PeekChoice(true));
        w.store.begin_busy(None);
        w.open_space_tab("space", cx);
        w.machines.push(alias("far"));
        w.hosts.views.push(("far".into(), far.clone()));
        w.show_overview(cx);
        let row = w.workspace.agent_sessions[0].clone();
        w.click_row(None, &row, None, window, cx);
        let start = w.spot(cx);
        assert!(start.peek.is_some());
        let target = SpaceFilter::new(Some("far"), "space");
        for filtered in [true, false] {
            w.click_space_chip(target.clone(), cx);
            assert_eq!(w.overview.filter_space.is_some(), filtered);
            assert_eq!(w.spot(cx), start);
            assert!(w.visual_peek_focused(window, cx));
            assert!(far.read(cx).nav.tab.is_none());
        }
        w.dismiss_peek(cx);
        w.leave_overview(cx);
        w.click_row(Some("far"), &row, None, window, cx);
        assert!(w.peek.is_some());
        w.click_space_chip(target, cx);
        assert!(w.peek.is_none());
        assert!(w.shows_host(Some("far")));
        assert_eq!(far.read(cx).nav.tab.as_deref(), Some("tab"));
        assert!(far.read(cx).nav.pending_focus);
        assert_eq!(w.visual_lit_rows(cx), ["remote:same-machine:t0"]);
        w.subscribe_host(&far, window, cx);
        w.click_row(None, &row, None, window, cx);
        assert!(w.visual_peek_focused(window, cx));
    });
    // A tab picked inside the hosted workbench dismisses the window's layer.
    far.update_in(cx, |r, window, cx| {
        r.hosts.embedded = true;
        r.show_tab("tab", window, cx);
        assert!(r.layout.panes["t0"].focus_handle(cx).is_focused(window));
    });
    local.update(cx, |w, cx| {
        assert!(w.peek.is_none());
        assert_eq!(w.visual_lit_rows(cx), ["remote:same-machine:t0"]);
    });
}

#[gpui::test]
fn audit_parity_jump_to_local_waiting_session_owns_foreground(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let mut ws = audit_active();
    ws.tabs[0].layout = Some(Layout::Leaf("t0".into()));
    ws.tabs.push(Tab {
        id: "second".into(),
        title: "second".into(),
        space: "space".into(),
        default_task: None,
        layout: Some(Layout::Leaf("t2".into())),
    });
    ws.agent_sessions[0].outcome = Outcome::Completed;
    let mut asking = ws.agent_sessions[0].clone();
    asking.id = "ask".into();
    asking.cli_session_id = "ask-2".into();
    asking.terminal = Some("t2".into());
    asking.outcome = Outcome::Open;
    ws.content.insert(
        "ask".into(),
        Content {
            interactive: true,
            turn: Turn::Waiting,
            updated: now(),
            ..Default::default()
        }
        .into(),
    );
    ws.agent_sessions.push(asking);
    let local = bench(cx, "here", ws);
    local.update_in(cx, |w, window, cx| {
        cx.set_global(crate::ui::peek::PeekChoice(true));
        w.store.begin_busy(None);
        w.nav.space = "space".into();
        w.nav.tab = Some("second".into());
        w.sync_panes(cx);
        let s = w.workspace.agent_sessions[0].clone();
        w.click_row(None, &s, None, window, cx);
        assert!(w.peek.is_some());
        assert_eq!(w.in_front(cx).as_deref(), Some("history"));
        assert_eq!(w.needs_you().len(), 1);
        w.next_waiting(window, cx);
        assert_eq!(w.nav.focused.as_deref(), Some("t2"));
        let has_focus = w.layout.panes["t2"].focus_handle(cx).is_focused(window);
        assert!(
            has_focus && w.in_front(cx).as_deref() == Some("ask"),
            "target pane got keyboard focus = {has_focus}, front = {:?}",
            w.in_front(cx)
        );
        assert_eq!(w.visual_lit_rows(cx), ["ask"]);
        assert!(w.peek.is_none());
        w.go_back(window, cx);
        assert_eq!(w.visual_lit_rows(cx), ["history"]);
        assert!(w.visual_peek_focused(window, cx));
        w.go_back(window, cx);
        assert_eq!(w.visual_lit_rows(cx), ["ask"]);
        assert!(w.layout.panes["t2"].focus_handle(cx).is_focused(window));
    });
}

#[gpui::test]
fn audit_parity_board_card_keeps_original_return_host(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", Workspace::default());
    let prior = bench(cx, "previous-instance", Workspace::default());
    let mut ws = audit_active();
    ws.agent_sessions[0].current = false;
    ws.terminals[0].state = ProcessState::Interrupted;
    let dest = bench(cx, "same-instance", ws);
    dest.update(cx, |w, _| {
        w.hosts.embedded = true;
        w.overview.show_closed = true;
        w.hosts.go = Some("t2".into());
        w.store.begin_busy(None);
    });
    local.update_in(cx, |w, window, cx| {
        w.store.begin_busy(None);
        let previous = alias("previous");
        previous.view.lock().unwrap().snapshot = Some(("previous-instance".into(), 1));
        w.machines.push(previous);
        w.machines.push(alias("dest"));
        w.hosts.views = vec![("previous".into(), prior), ("dest".into(), dest.clone())];
        w.subscribe_host(&dest, window, cx);
        w.draw_host("previous".into(), cx);
        w.show_overview(cx);
        w.overview.changed_only = true;
        assert!(w.board_in_front());
        assert_eq!(w.hosts.behind_board.as_deref(), Some("previous"));
        assert!(w.open_remote_board_session(1, "history", window, cx));
        assert_eq!(dest.read(cx).overview.drawer.as_deref(), Some("history"));
        assert!(!dest.read(cx).overview.show_closed);
        assert!(dest.read(cx).hosts.go.is_none());
        assert_eq!(
            w.hosts.behind_board.as_deref(),
            Some("previous"),
            "board lost the opening route"
        );
    });
    dest.update(cx, |w, cx| assert!(w.dismiss_drawer(cx)));
    local.update(cx, |w, cx| {
        assert!(w.board_in_front() && w.overview.changed_only);
        assert!(!dest.read(cx).nav.overview());
        assert!(dest.read(cx).overview.drawer.is_none());
        w.leave_overview(cx);
        assert_eq!(w.hosts.showing.as_deref(), Some("previous"));
        assert!(w.shown_workbench(cx).nav.pending_focus);
    });
}

#[gpui::test]
fn a_board_drawer_returns_to_the_local_board_but_a_direct_jump_stays_on_its_host(
    cx: &mut TestAppContext,
) {
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", Workspace::default());
    let dest = bench(cx, "same-instance", crate::workbench::tests::fixture());
    dest.update(cx, |w, _| {
        w.hosts.embedded = true;
        w.store.begin_busy(None);
    });
    local.update_in(cx, |w, window, cx| {
        w.store.begin_busy(None);
        w.machines.push(alias("dest"));
        w.hosts.views.push(("dest".into(), dest.clone()));
        w.subscribe_host(&dest, window, cx);
        w.show_overview(cx);
        assert!(w.open_remote_board_session(0, "history", window, cx));
        w.close_key(cx);
    });
    local.update_in(cx, |w, window, cx| {
        assert!(w.board_in_front());
        w.leave_overview(cx);
        assert!(w.hosts.showing.is_none() && !w.nav.overview());
        assert!(w.open_remote_board_session(0, "history", window, cx));
    });
    dest.update(cx, |w, cx| {
        assert!(w.dismiss_drawer(cx));
        assert!(w.nav.overview());
    });
    local.update(cx, |w, _| assert_eq!(w.hosts.showing.as_deref(), Some("dest")));
}

#[gpui::test]
fn audit_parity_embedded_activity_restores_quiet_machine(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", Workspace::default());
    let far = bench(cx, "same-instance", audit_active());
    local.update_in(cx, |w, window, cx| {
        let target = format!("workbench-{}.invalid", crate::workbench::id());
        let route = alias(&target);
        route.view.lock().unwrap().spec.quiet = true;
        w.machines.push(route);
        let other = alias("other");
        other.view.lock().unwrap().spec.quiet = true;
        w.machines.push(other);
        w.hosts.views.push((target.clone(), far.clone()));
        w.subscribe_host(&far, window, cx);
        w.draw_host(target, cx);
        w.refresh_remote_waiting();
        assert!(w.machine_quiet(0));
    });
    let pane = far.update(cx, |w, cx| {
        w.hosts.embedded = true;
        let p = cx.new(|cx| Pane::new(w.store.socket(), "t0", false, cx));
        Workbench::adopt_pane(&p, cx);
        w.layout.panes.insert("t0".into(), p.clone());
        p.update(cx, |_, cx| cx.emit(crate::terminal::pane::PaneEvent::Focused));
        p
    });
    cx.run_until_parked();
    local.update(cx, |w, _| assert!(w.machine_quiet(0)));
    pane.update(cx, |_, cx| cx.emit(crate::terminal::pane::PaneEvent::Typed));
    cx.run_until_parked();
    local.update(cx, |w, _| {
        assert!(
            !w.machine_quiet(0),
            "typed event in embedded pane left its machine quiet"
        );
        assert!(w.machine_quiet(1), "other alias changed with the source");
    });
}
