use super::*;

fn spot(space: &str, focused: &str) -> Spot {
    Spot {
        host: None,
        hosted: None,
        peek: None,
        page: (space.into(), Some(format!("{space}-tab")), false, None),
        focused: Some(focused.into()),
        here: None,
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
    origin.peek = Some(("peek-owner".into(), "remote:peek-owner:t1".into()));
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
    use super::spot;
    use crate::machines::{Link, Remote, Spec};
    use crate::workbench::*;
    use fibo_core::content::{Content, Turn};
    use gpui::{TestAppContext, VisualContext, VisualTestContext};

    // Exercise the route itself but never launch the app, subscribe to a real
    // host, or attach a terminal. The remote entities aren't rendered here.
    fn bench(cx: &mut VisualTestContext, name: &str, workspace: Workspace) -> Entity<Workbench> {
        cx.new_window_entity(|window, cx| {
            let (tx, _) = futures::channel::mpsc::unbounded();
            let socket = std::env::temp_dir().join(format!("fibo-nav-{}-{name}.sock", id()));
            let mut store = Store::new(socket, tx);
            store.observe_instance(name);
            assert!(store.accept_workspace(Some(name), 1, 0));
            Workbench::initial(
                crate::attach::Host::of(store.socket()),
                store,
                workspace,
                Nav::default(),
                Search::new(window, cx),
                cx,
            )
        })
    }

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
            w.go_back(window, cx);
            assert_eq!(w.hosts.showing.as_deref(), Some("far"));
            assert_eq!(
                w.here_key(cx).as_deref(),
                Some("remote:same-machine:shared")
            );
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
            start.peek = Some(("relay".into(), "remote:same-machine:shared".into()));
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
}
