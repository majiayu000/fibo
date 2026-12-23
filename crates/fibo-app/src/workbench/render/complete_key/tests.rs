//! 看完、标完成、下一个: ⌘J to a finished turn not looked at yet, ⇧⌘↩ on it.
use crate::workbench::tests::{bench, fixture};
use crate::workbench::*;
use fibo_core::content::{Content, Turn};
use gpui::TestAppContext;

/// `t0`, `t2` and `t3`, each with a conversation whose turn is over.
fn finished() -> Workspace {
    let mut w = fixture();
    w.outcome_versions = fibo_core::model::OutcomeVersions::begin("test".into());
    let base = (*w.agent_sessions[0]).clone();
    w.agent_sessions.clear();
    for t in ["t0", "t2", "t3"] {
        let id = format!("s-{t}");
        w.agent_sessions.push(From::from(AgentSession {
            id: id.clone(),
            cli_session_id: id.clone(),
            terminal: Some(t.into()),
            current: true,
            outcome: Outcome::Open,
            updated: now(),
            ..base.clone()
        }));
        set_turn(&mut w, &id, Turn::Completed);
    }
    w
}
fn set_turn(w: &mut Workspace, id: &str, turn: Turn) {
    let content = Content {
        interactive: true,
        turn,
        turn_key: "turn".into(),
        turn_started: 1,
        last_reply: "done".into(),
        updated: now(),
        ..Default::default()
    };
    w.content.insert(id.to_owned(), content.into());
}

#[gpui::test]
fn the_next_one_goes_through_what_was_not_looked_at_first(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let view = bench(cx, "here", finished());
    view.update_in(cx, |w, window, cx| {
        assert_eq!(w.needs_you().len(), 3);
        w.focus_terminal("t0", window, cx);
        // Only t3's turn ended out of view and was not looked at.
        w.attention.unseen.insert("s-t3".into());
        w.next_waiting(window, cx);
        assert_eq!(w.nav.focused.as_deref(), Some("t3"));
        w.next_waiting(window, cx);
        assert_ne!(w.nav.focused.as_deref(), Some("t3"));
    });
}

#[gpui::test]
fn the_key_marks_the_pane_in_front_once_it_stopped(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let view = bench(cx, "here", finished());
    view.update_in(cx, |w, window, cx| {
        let complete = crate::keymap::Action::Complete;
        w.focus_terminal("t2", window, cx);
        assert!(w.layout.panes.contains_key("t2"));
        // The board covers the pane: the key must not close what is not on screen.
        w.toggle_overview(false, cx);
        w.shortcut(complete, window, cx);
        assert!(w.overview.toast.take().is_some_and(|t| t.refused));
        assert!(w.layout.completing.is_empty());
        w.focus_terminal("t2", window, cx);
        w.shortcut(complete, window, cx);
        assert_eq!(w.layout.completing.keys().collect::<Vec<_>>(), ["t2"]);
        // Again while it plays: the same run, not a second decision.
        let seq = w.layout.completing_seq;
        w.shortcut(complete, window, cx);
        assert_eq!(w.layout.completing_seq, seq);
    });
}

#[gpui::test]
fn the_key_says_why_when_the_turn_is_not_over(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    for (name, turn) in [("running", Turn::Running), ("asking", Turn::Waiting)] {
        let mut workspace = finished();
        set_turn(&mut workspace, "s-t2", turn);
        let view = bench(cx, name, workspace);
        view.update_in(cx, |w, window, cx| {
            w.focus_terminal("t2", window, cx);
            w.shortcut(crate::keymap::Action::Complete, window, cx);
            assert!(w.overview.toast.take().is_some_and(|t| t.refused), "{name}");
            assert!(w.layout.completing.is_empty(), "{name}");
        });
    }
}
