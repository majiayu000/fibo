use super::*;
use crate::workbench::tests::fixture;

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
