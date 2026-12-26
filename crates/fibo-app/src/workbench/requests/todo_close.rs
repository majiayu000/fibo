//! Completing a todo and stopping its panes are separate decisions. Save the
//! original executions with the pending request. Only that write's confirmed
//! receipt can produce closes, each conditional again at the owning host.
use super::*;

pub(in crate::workbench) struct TodoClose {
    task: String,
    panes: Vec<ShownSession>,
    kept: usize,
}

impl Workbench {
    pub(in crate::workbench) fn complete_todo(&mut self, task: &str, cx: &mut Context<Self>) {
        self.finish_todo(task, None, cx);
    }

    pub(in crate::workbench) fn complete_linked_todo(
        &mut self,
        task: &str,
        session: &str,
        cx: &mut Context<Self>,
    ) {
        self.finish_todo(task, Some(session), cx);
    }

    fn finish_todo(&mut self, task: &str, origin: Option<&str>, cx: &mut Context<Self>) {
        let w = &self.workspace;
        let version = w.task_outcome_version(task);
        if self.tasks.picking.as_ref().is_some_and(|(t, _)| t == task) {
            self.tasks.picking = None;
        }
        let mut panes = Vec::new();
        let mut seen_terminals = HashSet::new();
        let mut kept = 0;
        for s in w
            .agent_sessions
            .iter()
            .filter(|s| s.task.as_deref() == Some(task))
        {
            if live_terminal(w, s).is_none_or(|terminal| !seen_terminals.insert(&terminal.id)) {
                continue;
            }
            let shown = ShownSession::capture(w, s);
            if fibo_core::status::close_refusal(w, s).is_none()
                && shown.close_target().is_some()
                && shown.version.is_some()
            {
                panes.push(shown);
            } else {
                kept += 1;
            }
        }
        let seen = w.task_outcomes.get(task).cloned().unwrap_or_default();
        let edit = match origin {
            Some(session) => Edit::CompleteLinkedTodo {
                id: task.into(),
                session: session.into(),
                seen,
            },
            None => Edit::SetTaskOutcome {
                id: task.into(),
                outcome: Outcome::Completed,
                seen: Some(seen),
            },
        };
        let id = RequestId::fresh();
        self.layout.pending_marks.insert(
            id.clone(),
            PendingMark::Todo(TodoClose {
                task: task.into(),
                panes,
                kept,
            }),
        );
        let request = Some(id);
        let save = match version {
            Some(version) => Request::DecideOutcome {
                request,
                edit,
                version,
            },
            // Without a version a direct save can never authorize closing a pane.
            None => Request::Edit { request, edit },
        };
        self.request(save, cx);
    }

    pub(in crate::workbench) fn settle_todo_close(
        &mut self,
        TodoClose { task, panes, kept }: TodoClose,
        receipt: &mut Receipt,
        cx: &mut Context<Self>,
    ) {
        if let Some(reason) = &receipt.error {
            receipt.error = Some(t!("未能确认待办完成，已保留关联画面（{reason}）", reason));
            return;
        }
        let Some(task_version) = &receipt.applied else {
            receipt
                .notice
                .get_or_insert_with(|| t!("无法核对这次待办完成记录，已保留关联画面").into());
            return;
        };
        if kept > 0 {
            let note = t!("待办完成了，有 {kept} 个画面仍在忙或无法确认，已保留", kept);
            if self.hosts.embedded {
                receipt.notice = Some(note);
            } else {
                self.show_toast(note, None, false, cx);
            }
        }
        for pane in panes {
            let (Some((run, turn, input, failed_at)), Some(version)) =
                (pane.close_target(), pane.version)
            else {
                continue;
            };
            self.store.hold(
                Request::Edit {
                    request: Some(RequestId::fresh()),
                    edit: Edit::CloseTaskPane {
                        task: task.clone(),
                        task_version: task_version.clone(),
                        run,
                        input,
                        turn,
                        failed_at,
                        version,
                    },
                },
                None,
            );
        }
    }
}

#[cfg(feature = "visual-test")]
#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::tests::bench;
    use fibo_core::sample::every_state;
    use std::sync::Arc;

    fn workspace() -> Workspace {
        let mut w = every_state();
        w.outcome_versions = OutcomeVersions::begin("host".into());
        for id in ["tasked", "background", "waiting", "running"] {
            w.agent_sessions
                .iter_mut()
                .find(|s| s.id == id)
                .unwrap()
                .task = Some("task".into());
            Arc::make_mut(w.content.get_mut(id).unwrap()).turn_key = "turn".into();
        }
        w
    }

    fn queued(w: &mut Workbench, cx: &mut Context<Workbench>) -> Request {
        w.store.begin_busy(None);
        w.complete_todo("task", cx);
        w.store.end_busy();
        let request = w.store.next_queued().unwrap().0;
        assert!(matches!(
            request,
            Request::DecideOutcome {
                edit: Edit::SetTaskOutcome { .. },
                ..
            }
        ));
        assert!(
            w.store.next_queued().is_none(),
            "nothing closes before the outcome receipt"
        );
        request
    }

    #[gpui::test]
    fn complete_todo_keeps_background(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let here = bench(cx, "host", workspace());
        here.update(cx, |w, cx| {
            let request = queued(w, cx);
            let Request::DecideOutcome { edit, .. } = &request else {
                unreachable!()
            };
            let mut host = w.workspace.clone();
            host.edit(edit.clone()).unwrap();
            let confirmed = Settled::Confirmed(Reply::OutcomeApplied {
                version: host.task_outcome_version("task"),
                current: Some(Outcome::Completed),
            });
            let mut receipt = Receipt::new(&request, &confirmed, true, SystemTime::now());
            assert!(w.settle_mark(&request, &mut receipt, cx));
            assert!(
                !w.settle_mark(&request, &mut receipt, cx),
                "a repeated receipt cannot start a second close"
            );
            let Request::Edit { edit, .. } = w.store.next_queued().unwrap().0 else {
                panic!("no conditional close")
            };
            assert!(matches!(&edit,Edit::CloseTaskPane{run,..} if run.terminal=="pty-tasked"));
            assert!(
                w.store.next_queued().is_none(),
                "background, waiting and working all stay open"
            );
            let reject = |change: fn(&mut Workspace)| {
                let mut changed = host.clone();
                change(&mut changed);
                let facts = changed.clone();
                assert!(
                    changed
                        .edit_with_snapshot(edit.clone(), Some(&facts))
                        .is_err()
                );
                assert!(changed.terminal_tab("pty-tasked").is_some());
            };
            reject(|w| {
                w.edit(Edit::AssignTask {
                    id: "tasked".into(),
                    task: None,
                })
                .unwrap()
            });
            reject(|w| Arc::make_mut(w.content.get_mut("tasked").unwrap()).turn_key = "new".into());
            reject(|w| {
                Arc::make_mut(w.content.get_mut("tasked").unwrap())
                    .background
                    .get_or_insert_default()
                    .crons = 1
            });
            reject(|w| w.agent_runs.get_mut("tasked").unwrap().input = Some(1));
            let facts = host.clone();
            host.edit_with_snapshot(edit, Some(&facts)).unwrap();
            assert!(host.terminal_tab("pty-tasked").is_none());
            assert!(host.terminal_tab("pty-background").is_some());
        });
    }

    #[gpui::test]
    fn unconfirmed_todo_never_closes_even_after_a_late_reply(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let here = bench(cx, "host", workspace());
        for (current, settled) in [
            (true, Settled::Refused("changed".into())),
            (
                true,
                Settled::Unknown {
                    sent: true,
                    error: std::io::Error::other("lost"),
                },
            ),
            (
                true,
                Settled::Confirmed(Reply::OutcomeApplied {
                    version: Some("legacy".into()),
                    current: None,
                }),
            ),
            (
                false,
                Settled::Confirmed(Reply::OutcomeApplied {
                    version: Some("old".into()),
                    current: Some(Outcome::Completed),
                }),
            ),
        ] {
            here.update(cx, |w, cx| {
                let request = queued(w, cx);
                let mut receipt = Receipt::new(&request, &settled, current, SystemTime::now());
                assert!(w.settle_mark(&request, &mut receipt, cx));
                let late = Settled::Confirmed(Reply::OutcomeApplied {
                    version: Some("new".into()),
                    current: Some(Outcome::Completed),
                });
                assert!(!w.settle_mark(
                    &request,
                    &mut Receipt::new(&request, &late, true, SystemTime::now()),
                    cx
                ));
                assert!(w.store.next_queued().is_none());
            });
        }
    }

    #[gpui::test]
    fn disconnected_todo_cannot_be_completed_from_a_stale_offer(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let here = bench(cx, "host", workspace());
        here.update(cx, |w, cx| {
            w.store.begin_busy(None);
            w.complete_linked_todo("task", "tasked", cx);
            w.store.end_busy();
            let Request::DecideOutcome { edit, .. } = w.store.next_queued().unwrap().0 else {
                unreachable!()
            };
            let mut host = w.workspace.clone();
            host.edit(Edit::AssignTask {
                id: "tasked".into(),
                task: None,
            })
            .unwrap();
            assert!(host.edit(edit).is_err());
            assert!(!host.task_outcomes.contains_key("task"));
        });
    }
}
