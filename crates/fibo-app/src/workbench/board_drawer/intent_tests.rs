use super::*;
use crate::workbench::tests::bench;
use fibo_core::{delivery::Settled, sample::every_state};
use std::time::SystemTime;

fn sample() -> Workspace {
    let mut w = every_state();
    w.outcome_versions = OutcomeVersions::begin("here".into());
    w
}

#[gpui::test]
fn defer_keeps_original_seen(cx: &mut gpui::TestAppContext) {
    for task in [false, true] {
        let version = |ws: &Workspace| {
            if task {
                ws.task_outcome_version("task")
            } else {
                ws.session_outcome_version("review")
            }
        };
        for (changed, refresh) in [(true, true), (true, false), (false, true)] {
            let first = cx.add_empty_window();
            let ws = sample();
            let original = version(&ws).unwrap();
            let here = bench(first, "here", ws.clone());
            here.update_in(first, |w, window, cx| {
                let kind = if task {
                    w.nav.task_detail = Some("task".into());
                    FormKind::TaskDefer
                } else {
                    w.overview.here = Some("review".into());
                    FormKind::Defer
                };
                w.show_form(kind, window, cx);
                w.tasks.form.as_ref().unwrap().fields[0].update(cx, |f, _| f.set_text("later"));
            });

            let second = cx.add_empty_window();
            let other = bench(second, "here", ws);
            let mut latest = other.update(second, |w, cx| {
                if changed {
                    let completion = if task {
                        Edit::SetTaskOutcome {
                            id: "task".into(),
                            outcome: Outcome::Completed,
                            seen: None,
                        }
                    } else {
                        Edit::SetOutcome {
                            id: "review".into(),
                            outcome: Outcome::Completed,
                            seen: None,
                        }
                    };
                    w.store.begin_busy(None);
                    w.edit(completion, cx);
                    w.store.end_busy();
                    let (Request::Edit { edit, .. }, _) = w.store.next_queued().unwrap() else {
                        panic!("expected the other window's decision")
                    };
                    w.workspace.edit(edit).unwrap();
                }
                w.workspace.revision += 1;
                w.workspace.clone()
            });
            here.update(cx, |w, cx| {
                if refresh {
                    w.apply_workspace(latest.clone(), cx);
                }
                // Navigation is mutable state, not the identity of the draft.
                w.overview.here = Some("error".into());
                w.nav.task_detail = None;
                w.store.begin_busy(None);
                w.save_form(false, cx);
                w.store.end_busy();
                let (req, _) = w.store.next_queued().unwrap();
                let Request::DecideOutcome {
                    edit,
                    version: sent,
                    ..
                } = req.clone()
                else {
                    panic!("expected a versioned decision")
                };
                assert_eq!(sent, original);
                assert_eq!(version(&latest).unwrap() != sent, changed);
                match &edit {
                    Edit::SetTaskOutcome { id, .. } if task => assert_eq!(id, "task"),
                    Edit::SetOutcome { id, .. } if !task => assert_eq!(id, "review"),
                    _ => panic!("wrong operation"),
                }
                let result = latest.edit(edit);
                assert_eq!(result.is_err(), changed, "task={task}, refresh={refresh}");
                if let Err(message) = result {
                    let refusal = requests::Receipt::new(
                        &req,
                        &Settled::Refused(message),
                        false,
                        SystemTime::now(),
                    );
                    w.settle_save(&refusal, false, cx);
                    let form = w.tasks.form.as_ref().unwrap();
                    assert!(form.sending.is_none());
                    assert_eq!(form.fields[0].read(cx).text, "later");
                }
            });
        }
    }
}

#[gpui::test]
fn offer_rechecks_link(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    for change in ["abandon", "unlink", "reopen", "restart", "unchanged"] {
        let here = bench(cx, "here", sample());
        here.update(cx, |w, cx| {
            w.workspace
                .edit(Edit::SetOutcome {
                    id: "tasked".into(),
                    outcome: Outcome::Completed,
                    seen: None,
                })
                .unwrap();
            w.offer_session_todos("tasked", cx);
            let original = w.overview.toast.take().unwrap().offer.unwrap();
            let mut incoming = w.workspace.clone();
            match change {
                "abandon" => incoming
                    .edit(Edit::SetTaskOutcome {
                        id: "task".into(),
                        outcome: Outcome::Abandoned,
                        seen: None,
                    })
                    .unwrap(),
                "reopen" => {
                    for outcome in [Outcome::Completed, Outcome::Open] {
                        incoming
                            .edit(Edit::SetTaskOutcome {
                                id: "task".into(),
                                outcome,
                                seen: None,
                            })
                            .unwrap();
                    }
                }
                "restart" => incoming.outcome_versions = OutcomeVersions::begin("new-host".into()),
                "unlink" => {
                    incoming
                        .agent_sessions
                        .iter_mut()
                        .find(|s| s.id == "tasked")
                        .unwrap()
                        .task = None
                }
                _ => (),
            }
            incoming.revision += 1;
            w.apply_workspace(incoming, cx);
            w.store.begin_busy(None);
            w.complete_offered_todos(None, &original, cx);
            w.store.end_busy();
            if change == "unchanged" {
                let (Request::DecideOutcome { edit, version, .. }, _) =
                    w.store.next_queued().unwrap()
                else {
                    panic!("expected a versioned decision")
                };
                assert_eq!(version, original.todos[0].1);
                assert!(matches!(edit, Edit::CompleteLinkedTodo { id, session, .. }
                    if id == "task" && session == "tasked"));
            } else {
                assert!(w.store.next_queued().is_none(), "{change}");
                assert!(w.overview.toast.as_ref().unwrap().refused);
            }
        });
    }
}

#[gpui::test]
fn cleanup_defer_still_uses_the_guarded_cleanup_edit(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let here = bench(cx, "here", sample());
    here.update_in(cx, |w, window, cx| {
        w.overview.here = Some("review".into());
        w.show_form(FormKind::Cleanup, window, cx);
        w.tasks.form.as_ref().unwrap().fields[0].update(cx, |f, _| f.set_text("later"));
        w.store.begin_busy(None);
        w.save_form(false, cx);
        w.store.end_busy();
        let (Request::Edit { edit, .. }, _) = w.store.next_queued().unwrap() else {
            panic!("expected cleanup")
        };
        assert!(matches!(edit, Edit::CleanupSession { id, .. } if id == "review"));
    });
}

#[gpui::test]
fn defer_and_offer_require_a_versioned_snapshot(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let mut ws = sample();
    ws.outcome_versions = OutcomeVersions::default();
    let here = bench(cx, "here", ws);
    here.update_in(cx, |w, window, cx| {
        w.overview.here = Some("review".into());
        w.nav.task_detail = Some("task".into());
        for kind in [FormKind::Defer, FormKind::TaskDefer] {
            w.show_form(kind, window, cx);
            assert!(w.tasks.form.is_none());
            assert!(w.error.take().is_some());
        }
        assert!(w.session_todo_offer("tasked").is_none());
    });
}
