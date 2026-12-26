//! Click through the actual quiet fold with its remote workspace attached.
use super::*;
use crate::machines::{Remote, Spec};
use crate::workbench::tests::bench;
use fibo_core::{
    protocol::{RecognitionStatus, TrustPrompt},
    sample::every_state,
};
use gpui::{Modifiers, Render, TestAppContext};

struct Fold(Option<Entity<Workbench>>);

impl Render for Fold {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().w_full().flex().flex_col();
        if let Some(w) = &self.0 {
            root = root.children(w.update(cx, |w, cx| w.quiet_lines(cx)));
        }
        root
    }
}

fn click_fold(cx: &mut TestAppContext, prompt: bool) {
    let (fold, cx) = cx.add_window_view(|_, _| Fold(None));
    let mut workspace = every_state();
    let mut seen = RecognitionStatus::default();
    workspace
        .agent_sessions
        .retain(|s| !prompt && s.id == "exited");
    if prompt {
        seen.terminal_trust.insert(
            "pty-review".into(),
            TrustPrompt {
                instance: "seen".into(),
                agent: fibo_core::agent::Agent::Claude,
                question: "trust?".into(),
                folder: "/project".into(),
            },
        );
    } else {
        workspace.agent_sessions[0].current = false;
    }
    let remote = Remote::new(Spec::new("far".into()));
    {
        let mut v = crate::sync::lock(&remote.view);
        v.link = Link::Offline("down".into());
        v.snapshot = Some(("far".into(), 1));
        v.spec.quiet = true;
        v.terminals = fibo_core::remote_cards::cards(&workspace, &seen, fibo_core::content::now());
    }
    let route = remote.view.clone();
    let far = bench(cx, "far", workspace);
    far.update(cx, |w, cx| {
        w.store.set_recognition(seen, w.workspace.revision);
        w.store.begin_busy(None);
        cx.notify();
    });
    let here = bench(cx, "here", Workspace::default());
    here.update(cx, |w, cx| {
        w.machines.push(remote);
        w.hosts.views.push(("far".into(), far.clone()));
        w.refresh_remote_waiting();
        w.visual_quiet_unfold(0, true, cx);
        assert_eq!(w.quiet_waiting(0), usize::from(prompt));
        for preset in ["recent", "directory"] {
            w.sidebar.preset = preset.into();
            assert_eq!(w.session_rows_of(0, cx).len(), usize::from(!prompt));
            assert_eq!(w.quiet_questions(0, cx).len(), usize::from(prompt));
        }
    });
    fold.update(cx, |f, cx| {
        f.0 = Some(here.clone());
        cx.notify();
    });
    cx.refresh().unwrap();
    let bounds = cx
        .debug_bounds("quiet-item")
        .expect("visible row in directory");
    assert!(bounds.size.height > px(0.));
    cx.simulate_click(bounds.center(), Modifiers::none());
    here.read_with(cx, |w, _| assert!(w.hosts.showing.is_none()));
    crate::sync::lock(&route).link = Link::Online;
    cx.refresh().unwrap();
    let bounds = cx.debug_bounds("quiet-item").unwrap();
    // A host can restart between painting the row and clicking it.
    cx.simulate_mouse_down(bounds.center(), gpui::MouseButton::Left, Modifiers::none());
    crate::sync::lock(&route).snapshot = Some(("other".into(), 1));
    cx.simulate_mouse_up(bounds.center(), gpui::MouseButton::Left, Modifiers::none());
    here.read_with(cx, |w, _| assert!(w.hosts.showing.is_none()));
    crate::sync::lock(&route).snapshot = Some(("far".into(), 2));
    cx.refresh().unwrap();
    cx.simulate_click(bounds.center(), Modifiers::none());
    here.read_with(cx, |w, cx| {
        assert!(w.machine_quiet(0));
        assert_eq!(w.wants().0, 0);
        assert_eq!(w.hosts.showing.as_deref(), Some("far"));
        if prompt {
            assert_eq!(far.read(cx).hosts.go.as_deref(), Some("pty-review"));
        } else {
            assert_eq!(w.front_remote_history(cx), Some((0, "exited".into())));
        }
    });
}

#[gpui::test]
fn quiet_question_is_reachable(cx: &mut TestAppContext) {
    click_fold(cx, true);
}

#[gpui::test]
fn quiet_history_reachable(cx: &mut TestAppContext) {
    click_fold(cx, false);
}
