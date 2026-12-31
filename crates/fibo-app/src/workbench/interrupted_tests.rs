//! A pane the host lost picks up the conversation it ran (moved out of `tests.rs`, which
//! is at the file size limit).
use super::tests::fixture;
use super::*;

#[test]
fn a_reopened_pane_resumes_its_latest_open_conversation() {
    let mut w = fixture();
    // Only a finished conversation ran there: reopen a plain shell.
    assert!(interrupted_session(&w, "t1").is_none());
    let mut open = AgentSession::clone(&w.agent_sessions[0]);
    open.outcome = Outcome::Open;
    let older = AgentSession {
        id: "older".into(),
        updated: 2,
        ..open.clone()
    };
    let latest = AgentSession {
        id: "latest".into(),
        updated: 3,
        ..open.clone()
    };
    let elsewhere = AgentSession {
        id: "elsewhere".into(),
        terminal: Some("t0".into()),
        updated: 9,
        ..open
    };
    w.agent_sessions
        .extend([older, latest, elsewhere].map(Into::into));
    // Lost before the host kept a record: the latest open conversation there.
    assert_eq!(interrupted_session(&w, "t1").unwrap().id, "latest");
    // The host's record wins, including that nothing but the shell was running.
    w.lost_agents.insert("t1".into(), Some("older".into()));
    assert_eq!(interrupted_session(&w, "t1").unwrap().id, "older");
    w.lost_agents.insert("t1".into(), None);
    assert!(interrupted_session(&w, "t1").is_none());
}

// `gpui::test` and `bench` come with the visual-test feature.
#[cfg(feature = "visual-test")]
mod landing {
    use super::super::tests::bench;
    use super::*;

    /// `live` in front, then two tabs the host lost: an open conversation and a bare shell.
    fn after_restart() -> Workspace {
        let mut w = fixture();
        let blank = w.tabs.remove(0);
        for (tab, terminal) in [("live", "t0"), ("talk", "t1"), ("shell", "t2")] {
            w.tabs.push(Tab {
                id: tab.into(),
                title: String::new(),
                layout: Some(Layout::Leaf(terminal.into())),
                ..blank.clone()
            });
        }
        w.terminals.truncate(3);
        w.terminals[2].state = ProcessState::Interrupted;
        w.agent_sessions[0].outcome = Outcome::Open;
        w.lost_agents.insert("t1".into(), Some("history".into()));
        w.lost_agents.insert("t2".into(), None);
        w
    }
    fn showing(w: &mut Workbench, tab: &str) {
        w.nav.space = "space".into();
        w.nav.tab = Some(tab.into());
    }

    #[gpui::test]
    fn closing_a_tab_starts_nothing_in_the_lost_one_it_lands_on(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let view = bench(cx, "here", after_restart());
        view.update_in(cx, |w, window, cx| {
            showing(w, "live");
            w.close_now(Closing::Tab("live".into()), cx);
            assert_eq!(w.nav.tab.as_deref(), Some("talk"));
            assert!(w.layout.reopened.is_empty(), "started by the close");
            // The close's own reply syncs the panes again.
            w.end_busy();
            let mut after = w.workspace.clone();
            after.tabs.retain(|t| t.id != "live");
            after.revision += 1;
            w.apply_host_workspace(Some("here"), after, cx);
            assert!(w.layout.reopened.is_empty(), "started by the reply");
            // ⌘W has no focused pane there and takes the tab: closing on stays possible.
            w.close_focused(cx);
            assert_eq!(w.nav.tab.as_deref(), Some("shell"));
            assert!(w.layout.reopened.is_empty());
            // Picking the tab asks for it.
            w.store.begin_busy(None);
            w.show_tab("shell", window, cx);
            assert_eq!(w.resuming.held, None);
        });
    }

    #[gpui::test]
    fn a_shown_tab_the_restarted_host_closed_gives_way_to_its_neighbour(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let mut before = after_restart();
        for t in &mut before.terminals {
            t.state = ProcessState::Running;
        }
        let view = bench(cx, "old", before);
        view.update(cx, |w, cx| {
            showing(w, "shell");
            let mut after = after_restart();
            after.terminals[0].state = ProcessState::Interrupted;
            after.close_dead_tabs(now());
            assert_eq!(after.tabs.len(), 1);
            w.store.observe_instance("new");
            w.apply_host_workspace(Some("new"), after, cx);
            assert_eq!(w.nav.tab.as_deref(), Some("talk"));
            assert!(w.layout.reopened.is_empty(), "nobody asked for that one");
        });
    }
}
