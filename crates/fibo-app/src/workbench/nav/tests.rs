use super::*;

fn spot(space: &str, focused: &str) -> Spot {
    Spot {
        host: None,
        behind_board: None,
        hosted: None,
        peek: None,
        page: (space.into(), Some(format!("{space}-tab")), false, None),
        focused: Some(focused.into()),
        here: None,
        manager: false,
    }
}

#[test]
fn back_returns_to_where_the_jump_left_and_again_to_the_answer() {
    let mut trail = Trail::default();
    assert_eq!(trail.back(spot("a", "t1")), None);
    let start = spot("a", "t1");
    trail.jump(start.clone(), Some("s1"), "s2");
    let answered = spot("b", "t2");
    assert_eq!(trail.back(answered.clone()), Some(start.clone()));
    // Pressed again: back to the session just answered, and so on.
    assert_eq!(trail.back(start.clone()), Some(answered));
    assert_eq!(trail.back(spot("b", "t2")), Some(start));
}

#[test]
fn jumps_in_a_row_keep_where_the_trip_began() {
    let mut trail = Trail::default();
    let start = spot("a", "t1");
    trail.jump(start.clone(), None, "s2");
    trail.jump(spot("b", "t2"), Some("s2"), "s3");
    trail.jump(spot("c", "t3"), Some("s3"), "s4");
    assert_eq!(trail.back(spot("d", "t4")), Some(start));
}

#[test]
fn moving_away_after_a_jump_starts_a_new_trip() {
    let mut trail = Trail::default();
    trail.jump(spot("a", "t1"), None, "s2");
    // The user went to s9 themselves, then pressed ⌘J there.
    let own = spot("c", "t9");
    trail.jump(own.clone(), Some("s9"), "s3");
    assert_eq!(trail.back(spot("b", "t3")), Some(own));
}

#[test]
fn going_back_ends_the_trip() {
    let mut trail = Trail::default();
    let start = spot("a", "t1");
    trail.jump(start.clone(), None, "s2");
    let answered = spot("b", "t2");
    assert_eq!(trail.back(answered.clone()), Some(start.clone()));
    // ⌘J from the spot gone back to is a new trip, even if it is on s2 again.
    trail.jump(start.clone(), Some("s2"), "s3");
    assert_eq!(trail.back(spot("c", "t3")), Some(start));
}

#[test]
fn a_jump_to_what_is_in_view_keeps_the_way_back() {
    let mut trail = Trail::default();
    let start = spot("a", "t1");
    trail.jump(start.clone(), None, "s2");
    // A notification for s2 clicked while already on it.
    trail.jump(spot("b", "t2"), Some("s2"), "s2");
    assert_eq!(trail.back(spot("b", "t2")), Some(start));
    let mut fresh = Trail::default();
    fresh.jump(spot("a", "t1"), Some("s1"), "s1");
    assert_eq!(fresh.back(spot("a", "t1")), None);
}

#[test]
fn a_session_still_loading_is_noted_once_where_it_lands() {
    // Mid-trip: ⌘J went from a to s2 and the user is still on s2.
    let start = spot("a", "t1");
    let on_s2 = spot("b", "t2");
    let mut trail = Trail::default();
    trail.jump(start.clone(), Some("s1"), "s2");
    // A notification for s3, which has not loaded: nothing is noted while it waits, and
    // the jump is noted when it lands, still from s2, so it goes on with the same trip.
    trail.jump(on_s2.clone(), Some("s2"), "s3");
    assert_eq!(trail.back(spot("c", "t3")), Some(start.clone()));
    // Noted on the click as well, the second note sees s2 while the trail has landed on
    // s3, and the way back to where the trip began is lost.
    let mut twice = Trail::default();
    twice.jump(start, Some("s1"), "s2");
    twice.jump(on_s2.clone(), Some("s2"), "s3");
    twice.jump(on_s2.clone(), Some("s2"), "s3");
    assert_eq!(twice.back(spot("c", "t3")), Some(on_s2));
}

/// From s2, where ⌘J landed, the user opened its to-do's detail over the same pane: the
/// next ⌘J starts a new trip, and the way back is that detail, not where s2's trip began.
#[test]
fn a_page_opened_after_landing_starts_a_new_trip() {
    let start = spot("a", "t1");
    let landed = spot("b", "t2");
    let mut detail = landed.clone();
    detail.page.3 = Some("todo".into());
    let mut trail = Trail::default();
    trail.jump(start.clone(), Some("s1"), "s2");
    trail.landed_on(landed.page.clone());
    trail.jump(detail.clone(), Some("s2"), "s3");
    assert_eq!(trail.back(spot("c", "t3")), Some(detail));
    // Still on the page it landed on, the same trip goes on.
    let mut same = Trail::default();
    same.jump(start.clone(), Some("s1"), "s2");
    same.landed_on(landed.page.clone());
    same.jump(landed, Some("s2"), "s3");
    assert_eq!(same.back(spot("c", "t3")), Some(start));
}

#[test]
fn retiring_a_route_only_discards_the_place_it_owned() {
    let mut origin = spot("a", "t1");
    origin.host = Some("alpha".into());
    origin.hosted = Some(HostedSpot::History("original-history".into()));
    let at_bravo = spot("b", "t2");
    let mut trail = Trail::default();

    trail.jump(origin.clone(), None, "remote:bravo:next");
    trail.retire_host("unrelated");
    assert_eq!(trail.back(at_bravo.clone()), Some(origin.clone()));
    assert_eq!(trail.back(origin.clone()), Some(at_bravo.clone()));

    trail.jump(origin, None, "remote:bravo:next");
    trail.retire_host("alpha");
    assert_eq!(trail.back(at_bravo), None);
}

#[test]
fn retiring_the_workbench_under_a_peek_preserves_the_peeks_route() {
    let mut origin = spot("a", "t1");
    origin.host = Some("underneath".into());
    origin.hosted = Some(HostedSpot::History("original-underlying-history".into()));
    origin.peek = Some(PeekSpot {
        host: Some("peek-owner".into()),
        terminal: "remote:peek-owner:t1".into(),
        session: "original".into(),
    });
    let after = spot("b", "t2");
    let mut trail = Trail::default();

    trail.jump(origin.clone(), None, "remote:bravo:next");
    trail.retire_host("underneath");
    let mut retained_peek = origin.clone();
    retained_peek.host = None;
    retained_peek.hosted = None;
    assert_eq!(trail.back(after.clone()), Some(retained_peek));

    trail.jump(origin, None, "remote:bravo:next");
    trail.retire_host("peek-owner");
    assert_eq!(trail.back(after), None);
}

#[cfg(feature = "visual-test")]
mod routes {
    use super::{PeekSpot, spot};
    use crate::machines::{Link, Remote, Spec};
    use crate::workbench::tests::bench;
    use crate::workbench::*;
    use fibo_core::content::{Content, Turn};
    use gpui::TestAppContext;

    fn question() -> Workspace {
        let mut w = crate::workbench::tests::fixture();
        w.terminals.clear();
        w.tabs.clear();
        let s = &mut w.agent_sessions[0];
        s.terminal = None;
        s.id = "fork".into();
        s.outcome = Outcome::Open;
        w.background_jobs.push(BackgroundJob {
            runtime: s.runtime,
            cli_session_id: s.cli_session_id.clone(),
            id: "job".into(),
        });
        w.content.insert(
            s.id.clone(),
            Content {
                interactive: true,
                turn: Turn::Waiting,
                updated: now(),
                ..Default::default()
            }
            .into(),
        );
        w
    }

    fn alias(host: &str) -> Remote {
        let remote = Remote::new(Spec::new(host.into()));
        {
            let mut v = remote.view.lock().unwrap();
            v.link = Link::Online;
            v.snapshot = Some(("same-instance".into(), 1));
            v.machine = Some(fibo_remote::protocol::Machine {
                id: "same-machine".into(),
                name: "same-name".into(),
                agent_names: Default::default(),
            });
            v.terminals.push(
                serde_json::from_value(serde_json::json!({
                    "id":"shared", "space":"same", "tab":"tab", "cwd":"/",
                    "phase":"idle", "agent":"codex", "session":"fork"
                }))
                .unwrap(),
            );
        }
        remote
    }

    #[gpui::test]
    fn jump_reveals_a_local_background_question_over_a_remote_workbench(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", question());
        let remote = bench(cx, "same-instance", Workspace::default());
        remote.update(cx, |r, _| r.nav.focused = Some("shared".into()));
        local.update_in(cx, |w, window, cx| {
            w.machines.push(alias("far"));
            w.hosts.views.push(("far".into(), remote));
            w.refresh_remote_waiting();
            w.sidebar.preset = "machine-rail".into();
            w.set_machine_scope(Some("far".into()));
            w.draw_host("far".into(), cx);
            assert_eq!(w.needs_you().len(), 1);
            assert_eq!(status_of(&w.workspace, w.needs_you()[0]), Status::Waiting);
            assert_eq!(
                w.here_key(cx).as_deref(),
                Some("remote:same-machine:shared")
            );
            w.next_waiting(window, cx);
            assert_eq!(w.overview.here.as_deref(), Some("fork"));
            assert!(
                w.board_in_front(),
                "the remote workbench still covers the question"
            );
            assert_eq!(w.here_key(cx).as_deref(), Some("fork"));
            assert!(w.nav.pending_focus);
            assert_eq!(w.machine_scope(), None);
            w.go_back(window, cx);
            assert_eq!(w.machine_scope(), Some(0));
            assert_eq!(w.hosts.showing.as_deref(), Some("far"));
            assert_eq!(
                w.here_key(cx).as_deref(),
                Some("remote:same-machine:shared")
            );
        });
    }

    #[gpui::test]
    fn back_restores_preview_on_a_remote_machine_over_the_original_local_tab(
        cx: &mut TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", fibo_core::sample::every_state());
        let relay = bench(cx, "same-instance", Workspace::default());
        local.update_in(cx, |w, window, cx| {
            cx.set_global(crate::ui::peek::PeekChoice(true));
            w.store.begin_busy(None);
            w.nav.space = "space".into();
            w.nav.tab = Some("tab-running".into());
            w.nav.focused = Some("pty-running".into());
            w.machines.push(alias("relay"));
            w.hosts.views.push(("relay".into(), relay));
            w.refresh_remote_waiting();
            w.sidebar.preset = "machine-rail".into();
            let key = "remote:same-machine:shared";
            let (index, row) = w.remote_row_with_key("relay", key).unwrap();
            w.open_remote_peek(index, row.card, &row.host_name, window, cx);
            assert_eq!(w.here_key(cx).as_deref(), Some(key));
            w.open_notice("error", window, cx);
            assert_eq!(w.here_key(cx).as_deref(), Some("error"));
            w.go_back(window, cx);
            assert_eq!(w.machine_scope(), Some(index));
            assert_eq!(w.here_key(cx).as_deref(), Some(key));
            assert_eq!(w.nav.tab.as_deref(), Some("tab-running"));
            w.dismiss_peek(cx);
            assert_eq!(w.here_key(cx).as_deref(), Some("running"));
        });
    }

    #[gpui::test]
    fn returning_to_a_peek_uses_its_exact_alias_even_if_peek_is_now_off(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", Workspace::default());
        let ssh = bench(cx, "same-instance", Workspace::default());
        let relay = bench(cx, "same-instance", Workspace::default());
        local.update_in(cx, |w, window, cx| {
            w.machines = vec![alias("ssh"), alias("relay")];
            w.hosts.views = vec![("ssh".into(), ssh.clone()), ("relay".into(), relay.clone())];
            w.refresh_remote_waiting();
            assert_eq!(w.hosts.remote_waiting.owner_for(1), 0);
            let mut start = spot("local", "t");
            start.peek = Some(PeekSpot {
                host: Some("relay".into()),
                terminal: "remote:same-machine:shared".into(),
                session: "fork".into(),
            });
            w.nav.trail.jump(start, None, "fork");
            w.go_back(window, cx);
            assert_eq!(w.hosts.showing.as_deref(), Some("relay"));
            assert!(ssh.read(cx).hosts.go.is_none());
            assert_eq!(relay.read(cx).hosts.go.as_deref(), Some("shared"));
        });
    }

    #[gpui::test]
    fn a_background_jump_reveals_the_question_and_keeps_the_board_return_alias(
        cx: &mut TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", question());
        let relay = bench(cx, "same-instance", Workspace::default());
        local.update_in(cx, |w, window, cx| {
            w.machines = vec![alias("ssh"), alias("relay")];
            w.hosts.views.push(("relay".into(), relay));
            w.hosts.behind_board = Some("relay".into());
            w.go(Navigate::Queue, cx);
            w.overview.cleanup.push("earlier".into());
            w.overview.agent = Some(Agent::Claude);
            w.overview.drawer = Some("earlier".into());
            w.next_waiting(window, cx);
            assert!(w.board_in_front());
            assert_eq!(w.overview.here.as_deref(), Some("fork"));
            assert_eq!(
                w.board_sessions(now()).len(),
                1,
                "a filter hid the question"
            );
            assert!(w.overview.drawer.is_none());
            w.leave_overview(cx);
            assert_eq!(w.hosts.showing.as_deref(), Some("relay"));
        });
    }

    #[gpui::test]
    fn local_notice_keeps_the_visible_host_as_its_return_point(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", question());
        let far = bench(cx, "same-instance", Workspace::default());
        far.update(cx, |w, _| w.nav.focused = Some("shared".into()));
        local.update_in(cx, |w, window, cx| {
            w.machines.push(alias("relay"));
            w.hosts.views.push(("relay".into(), far));
            w.refresh_remote_waiting();
            w.sidebar.preset = "machine-rail".into();
            w.set_machine_scope(Some("relay".into()));
            w.draw_host("relay".into(), cx);
            w.open_notice("fork", window, cx);
            assert_eq!(w.machine_scope(), None);
            assert!(!w.local_hidden());
            assert!(w.board_in_front());
            assert_eq!(w.here_key(cx).as_deref(), Some("fork"));
            w.go_back(window, cx);
            assert_eq!(w.machine_scope(), Some(0));
            assert_eq!(w.hosts.showing.as_deref(), Some("relay"));
            assert_eq!(
                w.here_key(cx).as_deref(),
                Some("remote:same-machine:shared")
            );
        });
    }

    #[gpui::test]
    fn remote_notice_for_the_same_session_id_uses_the_window_trail(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", question());
        let far = bench(cx, "same-instance", question());
        local.update_in(cx, |w, window, cx| {
            w.store.begin_busy(None);
            w.machines.push(alias("relay"));
            w.hosts.views.push(("relay".into(), far));
            w.refresh_remote_waiting();
            w.sidebar.preset = "machine-rail".into();
            w.nav.focused = Some("covered".into());
            w.enter_card(&w.workspace.agent_sessions[0].clone(), window, cx);
            assert_eq!(w.visual_lit_rows(cx), ["fork"]);
            w.open_notice("fibo-host:same-instance:fork", window, cx);
            assert_eq!(w.hosts.showing.as_deref(), Some("relay"));
            assert_eq!(
                w.here_key(cx),
                Some(board::remote::remote_session_id(0, "fork"))
            );
            assert_eq!(w.visual_lit_rows(cx), ["remote:same-machine:fork"]);
            assert_eq!(w.machine_scope(), Some(0));
            w.go_back(window, cx);
            assert_eq!(w.machine_scope(), None);
            assert!(w.board_in_front());
            assert_eq!(w.here_key(cx).as_deref(), Some("fork"));
        });
    }

    #[gpui::test]
    fn loading_local_notice_keeps_the_host_and_yields_to_a_pane_change(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", Workspace::default());
        let far = bench(cx, "same-instance", Workspace::default());
        far.update(cx, |w, _| w.nav.focused = Some("shared".into()));
        local.update_in(cx, |w, window, cx| {
            w.store.begin_busy(None);
            w.machines.push(alias("relay"));
            w.hosts.views.push(("relay".into(), far.clone()));
            w.draw_host("relay".into(), cx);
            w.open_notice("fork", window, cx);
            assert_eq!(w.hosts.showing.as_deref(), Some("relay"));
            assert!(w.pending_route.is_some());
            far.update(cx, |r, _| r.nav.focused = Some("another".into()));
            w.workspace = question();
            w.open_pending_route(window, cx);
            assert!(w.pending_route.is_none());
            assert_eq!(
                w.here_key(cx).as_deref(),
                Some("remote:same-machine:another")
            );
        });
    }

    #[gpui::test]
    fn loading_remote_notice_yields_to_a_newer_notice_on_the_same_page(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", question());
        let far = bench(cx, "same-instance", Workspace::default());
        far.update(cx, |w, _| {
            w.store.begin_busy(None);
        });
        local.update_in(cx, |w, window, cx| {
            w.machines.push(alias("relay"));
            w.hosts.views.push(("relay".into(), far.clone()));
            w.refresh_remote_waiting();
            w.open_notice("fork", window, cx);
            w.open_notice("fibo-host:same-instance:fork", window, cx);
            assert!(w.board_in_front());
            assert!(w.pending_route.is_some());
            w.open_notice("fork", window, cx);
            far.update(cx, |r, _| r.workspace = question());
            w.open_pending_route(window, cx);
            assert!(w.pending_route.is_none());
            assert!(w.board_in_front());
            assert_eq!(w.here_key(cx).as_deref(), Some("fork"));
        });
    }

    #[gpui::test]
    fn a_pending_notice_refreshes_only_its_owner_and_lands_once(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", Workspace::default());
        let far = bench(cx, "same-instance", Workspace::default());
        far.update(cx, |w, _| {
            w.store.begin_busy(None);
        });
        local.update_in(cx, |w, window, cx| {
            w.store.begin_busy(None);
            w.machines.push(alias("relay"));
            w.hosts.views.push(("relay".into(), far.clone()));
            w.refresh_remote_waiting();
            w.open_notice("fibo-host:same-instance:fork", window, cx);
            assert!(w.hosts.showing.is_none());
            far.update(cx, |r, _| {
                r.end_busy();
                assert!(matches!(
                    r.store.next_queued(),
                    Some((Request::Workspace, None))
                ));
                r.store.begin_busy(None);
            });
            w.open_pending_route(window, cx);
            far.update(cx, |r, _| {
                r.end_busy();
                assert!(r.store.next_queued().is_none());
                r.workspace = question();
            });
            w.open_pending_route(window, cx);
            assert!(w.pending_route.is_none());
            assert!(w.error.is_none());
            assert_eq!(w.hosts.showing.as_deref(), Some("relay"));
            assert_eq!(far.read(cx).overview.here.as_deref(), Some("fork"));
            w.end_busy();
            assert!(w.store.next_queued().is_none());
            w.show_home(window, cx);
            w.open_pending_route(window, cx);
            assert!(w.hosts.showing.is_none());
        });
    }

    #[gpui::test]
    fn a_pending_notice_never_opens_the_replacement_hosts_same_named_session(
        cx: &mut TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", question());
        let far = bench(cx, "same-instance", Workspace::default());
        far.update(cx, |w, _| {
            w.store.begin_busy(None);
        });
        local.update_in(cx, |w, window, cx| {
            w.machines.push(alias("relay"));
            w.hosts.views.push(("relay".into(), far.clone()));
            w.refresh_remote_waiting();
            w.open_notice("fibo-host:same-instance:fork", window, cx);
            far.update(cx, |r, _| {
                r.store.observe_instance("replacement");
                assert!(r.store.accept_workspace(Some("replacement"), 1, 0));
                r.workspace = question();
            });
            w.open_pending_route(window, cx);
            assert!(w.pending_route.is_none());
            assert!(w.error.is_some());
            assert!(w.hosts.showing.is_none());
            assert!(w.overview.here.is_none());
        });
    }

    #[gpui::test]
    fn switching_between_manager_and_board_keeps_the_original_alias_or_local_tab(
        cx: &mut TestAppContext,
    ) {
        use crate::keymap::Action;
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", Workspace::default());
        let ssh = bench(cx, "same-instance", Workspace::default());
        let relay = bench(cx, "same-instance", Workspace::default());
        relay.update(cx, |r, _| r.hosts.embedded = true);
        local.update_in(cx, |w, window, cx| {
            w.store.begin_busy(None);
            w.machines = vec![alias("ssh"), alias("relay")];
            w.hosts.views = vec![("ssh".into(), ssh), ("relay".into(), relay.clone())];
            w.subscribe_host(&relay, window, cx);
        });
        for original in [None, Some("relay")] {
            for (first, second) in [
                (Action::Manager, Action::Overview),
                (Action::Overview, Action::Manager),
            ] {
                local.update_in(cx, |w, window, cx| {
                    if let Some(host) = original {
                        w.draw_host(host.into(), cx);
                    }
                    assert!(w.shortcut(first, window, cx));
                });
                local.update_in(cx, |w, window, cx| {
                    assert!(w.nav.overview());
                    assert_eq!(w.hosts.behind_board.as_deref(), original);
                    assert!(w.shortcut(second, window, cx));
                    assert_eq!(w.manager_open(), matches!(second, Action::Manager));
                    assert!(w.nav.overview());
                    w.leave_overview(cx);
                    assert_eq!(w.hosts.showing.as_deref(), original);
                    assert!(w.hosts.behind_board.is_none());
                });
            }
        }
    }

    #[gpui::test]
    fn leaving_a_hosted_queue_then_the_board_returns_to_the_original_alias(
        cx: &mut TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", Workspace::default());
        let original = bench(cx, "same-instance", Workspace::default());
        let review = bench(cx, "same-instance", question());
        local.update_in(cx, |w, window, cx| {
            w.store.begin_busy(None);
            w.machines = vec![alias("ssh"), alias("relay")];
            w.hosts.views = vec![("ssh".into(), review.clone()), ("relay".into(), original)];
            w.subscribe_host(&review, window, cx);
            w.draw_host("relay".into(), cx);
            w.show_overview(cx);
            assert!(w.board_in_front());
            w.draw_over_board("ssh".into(), cx);
        });
        review.update(cx, |r, cx| {
            r.hosts.embedded = true;
            r.start_cleanup(vec!["fork".into()], cx);
            assert!(!r.overview.cleanup.is_empty());
            r.go(Navigate::BackToBoard, cx);
        });
        local.update(cx, |w, cx| {
            assert!(w.board_in_front());
            assert!(!review.read(cx).nav.overview());
            assert_eq!(w.hosts.behind_board.as_deref(), Some("relay"));
            w.leave_overview(cx);
            assert_eq!(w.hosts.showing.as_deref(), Some("relay"));
        });
    }

    #[gpui::test]
    fn a_queued_choice_on_the_same_host_beats_an_older_notice_before_focus_moves(
        cx: &mut TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", Workspace::default());
        let far = bench(cx, "same-instance", Workspace::default());
        local.update_in(cx, |w, window, cx| {
            w.store.begin_busy(None);
            w.machines.push(alias("relay"));
            w.hosts.views.push(("relay".into(), far.clone()));
            w.draw_host("relay".into(), cx);
            w.open_notice("fork", window, cx);
            // A row was just clicked. The embedded workbench takes its focus next frame.
            w.show_host("relay".into(), Some("shared".into()), window, cx);
            w.workspace = question();
            w.open_pending_route(window, cx);
            assert!(w.pending_route.is_none());
            assert_eq!(w.hosts.showing.as_deref(), Some("relay"));
            assert_eq!(far.read(cx).hosts.go.as_deref(), Some("shared"));
        });
    }

    #[gpui::test]
    fn a_disappeared_terminal_cannot_take_focus_even_for_one_frame(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", Workspace::default());
        local.update_in(cx, |w, window, cx| {
            w.nav.focused = Some("selected".into());
            w.nav.pending_focus = false;
            assert!(!w.focus_terminal("retired", window, cx));
            assert_eq!(w.in_front(cx).as_deref(), Some("selected"));
            assert!(!w.nav.pending_focus);
        });
    }

    #[gpui::test]
    fn a_live_terminal_without_a_tab_keeps_focus_for_its_new_tab(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let mut workspace = crate::workbench::tests::fixture();
        workspace.tabs.clear();
        let s = &mut workspace.agent_sessions[0];
        s.terminal = Some("t0".into());
        s.current = true;
        s.outcome = Outcome::Open;
        let local = bench(cx, "here", workspace);
        let far = bench(cx, "same-instance", Workspace::default());
        local.update_in(cx, |w, window, cx| {
            w.store.begin_busy(None);
            w.machines.push(alias("relay"));
            w.hosts.views.push(("relay".into(), far));
            w.draw_host("relay".into(), cx);
            w.open_notice("history", window, cx);
            assert!(w.hosts.showing.is_none());
            assert_eq!(w.nav.focused.as_deref(), Some("t0"));
            assert!(w.nav.pending_focus);
            w.end_busy();
            assert!(matches!(
                w.store.next_queued(),
                Some((
                    Request::Edit {
                        edit: Edit::CreateTab { .. },
                        ..
                    },
                    None
                ))
            ));
        });
    }

    #[gpui::test]
    fn a_late_notice_yields_to_a_new_draft_but_a_fresh_click_still_opens(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let mut workspace = crate::workbench::tests::fixture();
        workspace.tabs[0].layout = None;
        workspace.terminals.clear();
        workspace.agent_sessions.clear();
        let local = bench(cx, "here", workspace);
        local.update_in(cx, |w, window, cx| {
            w.nav = Nav::new("space".into(), Some("tab".into()), false);
            w.store.begin_busy(None);
            w.open_notice("fork", window, cx);
            assert!(w.pending_route.is_some());

            // Exercise the sidebar's 展开 path without starting an agent probe.
            w.tasks.found = Some(Default::default());
            w.show_quick_task(window, cx);
            assert!(w.pending_route.is_none());
            let title = &w.tasks.quick_task.as_ref().unwrap().0;
            title.update(cx, |field, _| field.set_text("B"));
            w.expand_quick_task(window, cx);
            w.workspace.agent_sessions = question().agent_sessions;
            w.open_pending_route(window, cx);
            assert!(w.pending_route.is_none());
            assert!(w.tasks.form.is_some(), "the late notice discarded draft B");
            assert_eq!(w.tasks.form.as_ref().unwrap().fields[0].read(cx).text, "B");
            assert!(!w.nav.overview());

            w.open_notice("fork", window, cx);
            assert!(w.tasks.form.is_none());
            assert_eq!(w.overview.here.as_deref(), Some("fork"));
        });
    }

    #[gpui::test]
    fn closing_a_remote_draft_before_the_next_frame_does_not_revive_an_older_notice(
        cx: &mut TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", Workspace::default());
        let remote = bench(cx, "same-instance", Workspace::default());
        local.update_in(cx, |w, window, cx| {
            w.store.begin_busy(None);
            w.machines.push(alias("relay"));
            w.hosts.views.push(("relay".into(), remote.clone()));
            w.subscribe_host(&remote, window, cx);
            w.draw_host("relay".into(), cx);
            w.open_notice("fork", window, cx);
            assert!(w.pending_route.is_some());
        });
        remote.update_in(cx, |r, window, cx| {
            r.hosts.embedded = true;
            r.tasks.found = Some(Default::default());
            r.show_form(FormKind::Task, window, cx);
            r.close_form(cx);
        });
        local.update_in(cx, |w, window, cx| {
            w.workspace = question();
            w.open_pending_route(window, cx);
            assert!(w.pending_route.is_none());
            assert_eq!(w.hosts.showing.as_deref(), Some("relay"));
            assert!(w.overview.here.is_none());
        });
    }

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

    mod navigation_tests;
    mod sidebar_tests;
}
