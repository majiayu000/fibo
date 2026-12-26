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
fn audit_parity_history_cutoff_after_space_selection(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    for count in [49, 50] {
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
        local.update(cx, |w, cx| {
            let route = alias("far");
            route
                .view
                .lock()
                .unwrap()
                .spaces
                .push(fibo_remote::protocol::Space {
                    id: "space".into(),
                    name: "Space".into(),
                    cwd: "/tmp".into(),
                    waiting: None,
                });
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
        });
    }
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
        let chosen = w.workspace.agent_sessions[0].clone();
        w.click_row(None, &chosen, None, window, cx);
        assert_eq!(w.in_front(cx).as_deref(), Some("history"));
        far.update(cx, |r, _| r.workspace = question());
        w.open_pending_route(window, cx);
        assert_eq!(
            w.in_front(cx).as_deref(),
            Some("history"),
            "after delayed reply, shown host = {:?}",
            w.hosts.showing
        );
    });
}

#[gpui::test]
fn audit_parity_quiet_remote_row_opens_when_peek_enabled(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", Workspace::default());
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
        let route = alias("far");
        route.view.lock().unwrap().terminals = cards;
        w.machines.push(route);
        w.hosts.views.push(("far".into(), remote));
        assert!(w.sidebar_owner(0).is_some());
        w.click_row(Some("far"), &chosen, None, window, cx);
        assert!(
            w.peek.is_some() || w.hosts.showing.is_some() || w.error.is_some(),
            "online quiet row produced no peek, no navigation and no error"
        );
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
