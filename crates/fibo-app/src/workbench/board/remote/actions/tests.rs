use super::*;
use crate::machines::{Remote, Spec};
use crate::workbench::tests::bench;
use fibo_core::model::Edit;
use gpui::{TestAppContext, VisualTestContext};

const OWNER: &str = "owner";

/// The sample's failed session, stopped by its limit in a live terminal.
fn stopped() -> (Workspace, String) {
    let mut w = fibo_core::sample::every_state();
    w.scheduled = Some(Default::default());
    let live = |w: &Workspace, s: &AgentSession| live_terminal(w, s).is_some();
    let i = (w.agent_sessions.iter())
        .position(|s| s.current && live(&w, s))
        .expect("a live session in the sample");
    let mut s = (*w.agent_sessions[i]).clone();
    s.runtime = Agent::Claude;
    s.transcript = "/log.jsonl".into();
    let id = s.id.clone();
    w.agent_sessions[i] = s.into();
    let mut c = w
        .content
        .get(&id)
        .map(|c| (**c).clone())
        .unwrap_or_default();
    c.turn = fibo_core::content::Turn::Error;
    c.turn_key = "k".into();
    c.error = "You've hit your 5-hour limit · resets 3pm (UTC)".into();
    c.signal_at = 1_797_000_000;
    w.content.insert(id.clone(), c.into());
    (w, id)
}

/// A window whose only session runs on `far`, stopped by its usage limit there.
fn two(cx: &mut VisualTestContext, old: bool) -> (Entity<Workbench>, Entity<Workbench>, String) {
    let (mut w, id) = stopped();
    if old {
        w.scheduled = None;
    }
    let s = w.agent_sessions.iter().find(|s| s.id == id).unwrap();
    let card = serde_json::from_value(serde_json::json!({
        "id": s.terminal, "space": "s", "tab": "", "cwd": "/", "phase": "idle",
        "agent": "claude", "session": id, "status": "error", "column": "needs",
    }))
    .unwrap();
    let remote = Remote::new(Spec::new("far".into()));
    {
        let mut v = remote.view.lock().unwrap();
        v.link = Link::Online;
        v.snapshot = Some((OWNER.into(), 1));
        v.terminals.push(card);
    }
    let (here, far) = (bench(cx, "here", Workspace::default()), bench(cx, OWNER, w));
    far.update(cx, |w, _| w.store.begin_busy(None));
    here.update(cx, |w, _| {
        w.store.begin_busy(None);
        w.machines.push(remote);
        w.hosts.views.push(("far".into(), far.clone()));
    });
    (here, far, id)
}

fn rows(w: &Workbench, cx: &Context<Workbench>) -> usize {
    let card = w.machine_cards(0, None).pop().unwrap();
    w.remote_limit_rows(&card, Some(OWNER), cx).len()
}

#[gpui::test]
fn a_session_stopped_on_another_machine_goes_on_there(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let (here, far, id) = two(cx, false);
    here.update_in(cx, |w, window, cx| {
        assert_eq!(rows(w, cx), 2, "the box and the other Agent");
        w.continue_after_quota(Some("far"), &id, "k", true, cx);
        w.open_pass_on(Some("far"), &id, "k", Agent::Codex, window, cx);
        // Read before it starts, in the drawer of the machine that has the conversation.
        assert_eq!(w.hosts.showing.as_deref(), Some("far"));
        assert_eq!(w.overview.drawer, None);
        w.end_busy();
        assert!(w.store.next_queued().is_none(), "asked this machine's host");
    });
    far.update(cx, |w, _| {
        assert_eq!(w.overview.drawer.as_ref(), Some(&id));
        assert!(w.tasks.pass_on.is_some());
        w.end_busy();
        let Some((Request::Edit { edit, .. }, _)) = w.store.next_queued() else {
            panic!("its own host was not asked");
        };
        assert!(
            matches!(edit, Edit::ContinueAfterQuota { session, turn, on: true } if session == id && turn == "k")
        );
    });
}

#[gpui::test]
fn a_machine_that_is_away_or_older_offers_neither(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let (here, _, _) = two(cx, true);
    here.update(cx, |w, cx| assert_eq!(rows(w, cx), 0, "an older host"));
    let (here, far, id) = two(cx, false);
    here.update_in(cx, |w, window, cx| {
        assert_eq!(rows(w, cx), 2);
        w.machines[0].view.lock().unwrap().link = Link::Offline("gone".into());
        assert_eq!(rows(w, cx), 0, "disconnected");
        // A click on a row drawn just before it dropped says so and goes nowhere else.
        w.continue_after_quota(Some("far"), &id, "k", true, cx);
        assert!(w.error.take().is_some());
        w.open_pass_on(Some("far"), &id, "k", Agent::Codex, window, cx);
        assert!(w.error.is_some() && w.hosts.showing.is_none() && w.overview.drawer.is_none());
    });
    far.update(cx, |w, _| {
        w.end_busy();
        assert!(w.store.next_queued().is_none() && w.tasks.pass_on.is_none());
    });
}
