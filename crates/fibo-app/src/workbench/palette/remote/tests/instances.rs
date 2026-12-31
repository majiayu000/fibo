use super::*;
use crate::workbench::tests::fixture;

#[gpui::test]
fn removing_a_machine_keeps_the_chosen_message_or_falls_back_if_gone(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let machine = |name: &str| Remote::fixed(Spec::new(name.into()), vec![], vec![]);
    let mut remote = fixture();
    remote.content.insert(
        "history".into(),
        fibo_core::content::Content {
            interactive: true,
            ..Default::default()
        }
        .into(),
    );
    for (name, keep) in [("a", "a"), ("a", "b"), (QUERY, QUERY), (QUERY, "b")] {
        let local = bench(cx, "here", Workspace::default());
        let a = bench(cx, "a", remote.clone());
        let b = bench(cx, "b", remote.clone());
        local.update_in(cx, |w, window, cx| {
            w.machines = vec![machine(name), machine("b")];
            w.hosts.views = vec![(name.into(), a), ("b".into(), b)];
            start(w, QUERY, window, cx);
            let mut a1 = message();
            a1.position.at += 1;
            let b1 = message();
            let mut b2 = message();
            b2.position.at -= 1;
            w.receive_remote_messages(name, QUERY.into(), found(vec![a1.clone()]), cx);
            w.receive_remote_messages("b", QUERY.into(), found(vec![b1.clone(), b2]), cx);
            let down = gpui::KeyDownEvent {
                keystroke: gpui::Keystroke::parse("down").unwrap(),
                is_held: false,
                prefer_character_input: false,
            };
            if name == QUERY {
                // Removing this machine also removes a command above the message rows.
                assert_eq!(w.selected_hit(cx), Some(Hit::Machine(0)));
                w.search_key(&down, cx);
            }
            w.search_key(&down, cx);
            let selected = |w: &Workbench, cx: &gpui::App| match w.selected_hit(cx) {
                Some(Hit::RemoteMessage { host, hit, .. }) => (host, hit),
                other => panic!("expected a remote hit, got {other:?}"),
            };
            assert_eq!(selected(w, cx), ("b".into(), b1.clone()));
            w.replace_machines(vec![machine(keep)], cx);
            let expected = if keep == name { a1 } else { b1 };
            assert_eq!(selected(w, cx), (keep.into(), expected.clone()));
            w.open_selected_hit(window, cx);
            assert_eq!(w.hosts.showing.as_deref(), Some(keep));
            w.hosted_view().unwrap().update(cx, |owner, cx| {
                assert!(owner.back_to_search_results(cx));
                assert_eq!(owner.selected_hit(cx), Some(Hit::Message(expected)));
            });
        });
    }
}

// The first row is only a default until the pointer actually chooses it.
#[gpui::test]
fn local_results_respect_a_pointer_pick_but_page_turns_and_new_queries_reset_it(
    cx: &mut TestAppContext,
) {
    let cx = cx.add_empty_window();
    let mut workspace = fixture();
    workspace.content.insert(
        "history".into(),
        fibo_core::content::Content {
            interactive: true,
            ..Default::default()
        }
        .into(),
    );
    let local = bench(cx, "here", workspace);
    let first = bench(cx, "first", Workspace::default());
    local.update_in(cx, |w, window, cx| {
        w.hosts.views = vec![("first".into(), first)];
        let page = |query: &str| MessagePage {
            query: query.into(),
            hits: vec![message()],
            trail: vec![],
            next: None,
        };
        for (query, manual) in [(QUERY, true), ("samplefindtext", false)] {
            start(w, query, window, cx);
            // start bypasses the query observer that normally picks the first row.
            w.search.index = 0;
            w.receive_remote_messages("first", query.into(), found(vec![message()]), cx);
            assert!(matches!(
                w.selected_hit(cx),
                Some(Hit::RemoteMessage { .. })
            ));
            if manual {
                w.point_at_row(0, cx);
            }
            w.receive_message_page(page(query), true, cx);
            assert_eq!(
                w.search.index,
                usize::from(manual),
                "pointer choice: {manual}"
            );
            w.receive_message_page(page(query), false, cx);
            assert_eq!(w.search.index, 0);
            assert!(matches!(w.selected_hit(cx), Some(Hit::Message(_))));
            w.point_at_row(1, cx);
        }
        w.retire_remote("first", cx);
        assert!(matches!(w.selected_hit(cx), Some(Hit::Message(_))));
    });
}

#[gpui::test]
fn an_explicit_remote_pick_stays_selected_across_a_late_reply(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", Workspace::default());
    let first = bench(cx, "first", Workspace::default());
    let late = bench(cx, "late", Workspace::default());
    local.update_in(cx, |w, window, cx| {
        w.hosts.views = vec![
            ("first".into(), first.clone()),
            ("alpha".into(), late.clone()),
        ];
        start(w, QUERY, window, cx);
        let hits: Vec<_> = (0..COLLAPSED)
            .map(|offset| {
                let mut hit = message();
                hit.position.offset = offset as i64;
                hit
            })
            .collect();
        let picked = hits.last().unwrap().clone();
        w.receive_remote_messages("first", QUERY.into(), found(hits), cx);
        let down = gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse("down").unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        for _ in 1..COLLAPSED {
            w.search_key(&down, cx);
        }
        let before = w.selected_hit(cx);
        assert!(matches!(&before, Some(Hit::RemoteMessage { host, hit, .. })
            if host == "first" && hit == &picked));
        let mut newer = message();
        newer.position.at += 1;
        // The second host also returns a byte-for-byte copy at the same position.
        w.receive_remote_messages("alpha", QUERY.into(), found(vec![newer, picked]), cx);
        assert_eq!(
            w.selected_hit(cx),
            before,
            "the sixth hit moved past the fold"
        );
        w.open_selected_hit(window, cx);
        assert!(first.read(cx).search.opened_message.is_some());
        assert!(late.read(cx).search.opened_message.is_none());
    });
}

#[gpui::test]
fn selected_alias_searches_the_newest_online_sessions_before_enter(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", Workspace::default());
    let ssh = bench(cx, "same", Workspace::default());
    let mut latest = fixture();
    latest.revision = 5;
    latest.content.insert(
        "history".into(),
        fibo_core::content::Content {
            interactive: true,
            ..Default::default()
        }
        .into(),
    );
    let relay = bench(cx, "same", latest);
    relay.read_with(cx, |w, _| assert_eq!(w.searchable()[0].id, "history"));
    local.update_in(cx, |w, window, cx| {
        for (host, revision, view) in [("ssh", 0, ssh.clone()), ("relay", 5, relay)] {
            let mut spec = Spec::new(host.into());
            spec.quiet = host == "relay";
            let route = Remote::fixed(spec, vec![], vec![]);
            crate::sync::lock(&route.view).snapshot = Some(("same".into(), revision));
            w.machines.push(route);
            w.hosts.views.push((host.into(), view));
        }
        w.refresh_remote_waiting();
        w.sidebar.machine_scope = Some("ssh".into());
        start(w, QUERY, window, cx);
        assert_eq!(w.search.remote_searches.len(), 1);
        let (selected, request) = w.remote_message_request("ssh", QUERY, cx).unwrap();
        assert_eq!(selected, ssh);
        let Request::SearchMessages { sessions, .. } = request else {
            panic!()
        };
        let hits = sessions
            .iter()
            .filter(|id| *id == "history")
            .map(|_| message())
            .collect();
        w.receive_remote_messages("ssh", QUERY.into(), found(hits), cx);
        w.store.begin_busy(None);
        w.open_selected_hit(window, cx);
        w.end_busy();
        assert!(
            w.store.next_launch().is_none(),
            "Enter started a session for {sessions:?}"
        );
        assert_eq!(sessions, ["history"]);
        assert_eq!(w.hosts.showing.as_deref(), Some("ssh"));
        assert!(ssh.read(cx).search.opened_message.is_some());
    });
}

#[gpui::test]
fn an_empty_embedded_page_cannot_launch_on_a_replacement_instance(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let far = bench(cx, "original", Workspace::default());
    far.update_in(cx, |w, window, cx| {
        w.hosts.embedded = true;
        start(w, QUERY, window, cx);
        assert!(w.search.no_message_matches(QUERY));
        w.apply_host_workspace(Some("original"), Workspace::default(), cx);
        assert!(w.can_launch_from_empty(QUERY));
        assert!(w.store.observe_instance("replacement"));
        w.store.begin_busy(None);
        w.open_selected_hit(window, cx);
        w.end_busy();
        assert!(
            w.store.next_launch().is_none(),
            "the replacement is still loading"
        );
        w.apply_host_workspace(Some("replacement"), Workspace::default(), cx);
        assert_eq!(w.store.workspace_instance(), Some("replacement"));
        w.store.begin_busy(None);
        w.open_selected_hit(window, cx);
        w.end_busy();
        assert!(
            w.store.next_launch().is_none(),
            "the old host authorized a launch on its replacement"
        );
        assert!(w.search.is_open() && !w.search.no_message_matches(QUERY));
        assert!(w.search.message_result.is_none());
        w.search_messages(QUERY, cx);
        assert!(w.search.message_search.is_some());
        assert!(w.store.observe_instance("third"));
        w.apply_host_workspace(Some("third"), Workspace::default(), cx);
        assert!(w.search.message_search.is_none() && w.search.message_failed);
    });
}
