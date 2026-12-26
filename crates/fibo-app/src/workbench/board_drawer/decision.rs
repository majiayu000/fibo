//! The window owns the toast. The card's original workbench owns every write,
//! including the actions on that toast.
use super::*;

pub(in crate::workbench) struct PendingDrop {
    /// An undo also gets a receipt and can be retried, but offers no redo.
    text: Option<String>,
    decision: Decision,
}

#[derive(Clone)]
pub(in crate::workbench) struct Decision {
    session: SessionTarget,
    outcome: Outcome,
}

impl Decision {
    fn request(&self, id: RequestId) -> Option<Request> {
        Some(Request::DecideOutcome {
            edit: self.session.edit(self.outcome.clone()),
            version: self.session.version.clone()?,
            request: Some(id),
        })
    }

    /// Keep the turn from the card and the version written by this request.
    /// Stamping from the latest workspace would adopt someone else's decision.
    fn reversed(mut self, version: String) -> Self {
        std::mem::swap(&mut self.session.seen.outcome, &mut self.outcome);
        self.session.version = Some(version);
        self
    }

    fn on_owner<R>(
        &self,
        window: &mut Workbench,
        cx: &mut Context<Workbench>,
        run: impl FnOnce(&mut Workbench, &mut Context<Workbench>) -> R,
    ) -> Option<R> {
        let Some(remote) = &self.session.remote else {
            return Some(run(window, cx));
        };
        let index = attached_index(&window.machines, &remote.machine).filter(|&i| {
            let view = crate::sync::lock(&window.machines[i].view);
            view.link == crate::machines::Link::Online && !view.spec.quiet
        })?;
        Some(window.machine_view(index)?.update(cx, run))
    }
}

impl PendingDrop {
    pub(in crate::workbench) fn belongs_to(&self, removed: &crate::machines::Remote) -> bool {
        self.decision
            .session
            .remote
            .as_ref()
            .is_some_and(|r| r.machine.ptr_eq(&Arc::downgrade(&removed.view)))
    }

    /// Only the original drag checks the starting column. A retry may have
    /// already moved the card and needs the host's receipt for that same id.
    fn send(
        self,
        id: RequestId,
        from: Option<Column>,
        sent_at: Option<std::time::SystemTime>,
        window: &mut Workbench,
        cx: &mut Context<Workbench>,
    ) -> bool {
        let Some(request) = self.decision.request(id.clone()) else {
            return false;
        };
        let sent = self.decision.on_owner(window, cx, |owner, cx| {
            if from.is_some_and(|column| {
                !self
                    .decision
                    .session
                    .current(&owner.workspace, owner.store.instance(), column)
            }) {
                return false;
            }
            owner.request_after(request, sent_at, cx);
            true
        });
        if sent != Some(true) {
            return false;
        }
        window.hosts.outcomes.insert(id, self);
        true
    }
}

impl Workbench {
    pub(in crate::workbench) fn submit_drop(
        &mut self,
        session: &SessionTarget,
        from: Column,
        outcome: Outcome,
        text: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let decision = Decision {
            session: session.clone(),
            outcome,
        };
        PendingDrop {
            text: Some(text),
            decision,
        }
        .send(RequestId::fresh(), Some(from), None, self, cx)
    }

    pub(in crate::workbench) fn settle_drop(
        &mut self,
        receipt: &requests::Receipt,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = &receipt.id else { return };
        let Some(pending) = self.hosts.outcomes.remove(id) else {
            return;
        };
        if let Some(error) = &receipt.error {
            if receipt.retry_in_time() {
                self.unsure = Some((
                    error.as_str().into(),
                    requests::Retry::Board(id.clone(), pending, receipt.sent_at),
                ));
            }
            self.show_toast(error.clone(), None, true, cx);
            return;
        }
        // No change, or a replay whose effect has since been superseded.
        let Some(version) = &receipt.applied else {
            self.card_changed(cx);
            return;
        };
        let PendingDrop {
            text: Some(text),
            decision,
        } = pending
        else {
            return;
        };
        let offer = if decision.outcome == Outcome::Completed {
            decision
                .on_owner(self, cx, |w, _| w.session_todo_offer(&decision.session.id))
                .flatten()
        } else {
            None
        };
        let (text, offer) = offer.map_or((text, None), |(text, offer)| (text, Some(offer)));
        let text = match &decision.session.remote {
            Some(remote) => t!("{text}（{machine}）", text, machine = remote.name),
            None => text,
        };
        let undo = Some(Rc::new(decision.reversed(version.to_owned())));
        if offer.is_some() {
            self.put_toast(text, undo, false, offer, todo_offer::OFFER_FOR, cx);
        } else {
            self.show_toast(text, undo, false, cx);
        }
    }

    pub(super) fn undo_drop(&mut self, undo: &Decision, cx: &mut Context<Self>) {
        let pending = PendingDrop {
            text: None,
            decision: undo.clone(),
        };
        self.retry_drop(RequestId::fresh(), pending, None, cx);
    }

    pub(in crate::workbench) fn retry_drop(
        &mut self,
        id: RequestId,
        pending: PendingDrop,
        sent_at: Option<std::time::SystemTime>,
        cx: &mut Context<Self>,
    ) {
        self.overview.toast.take_if(|t| t.refused);
        if !pending.send(id, None, sent_at, self, cx) {
            self.card_changed(cx);
        }
    }

    pub(super) fn card_changed(&mut self, cx: &mut Context<Self>) {
        self.show_toast(
            t!("卡片的会话或状态已变化，请查看后重新拖动").into(),
            None,
            true,
            cx,
        );
    }

    pub(super) fn complete_offered_todos(
        &mut self,
        undo: Option<&Decision>,
        offer: &todo_offer::Offer,
        cx: &mut Context<Self>,
    ) {
        let complete = |owner: &mut Self, cx: &mut Context<Self>| {
            if owner
                .session_todo_offer(&offer.session)
                .is_none_or(|(_, current)| current != *offer)
            {
                return false;
            }
            for (todo, _) in &offer.todos {
                owner.complete_linked_todo(todo, &offer.session, cx);
            }
            true
        };
        let completed = match undo {
            Some(change) => change.on_owner(self, cx, complete) == Some(true),
            None => complete(self, cx),
        };
        if !completed {
            self.show_toast(
                t!("这次看到的结局已变，请刷新后再操作").into(),
                None,
                true,
                cx,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "visual-test")]
    #[gpui::test]
    fn a_lost_or_superseded_todo_receipt_never_arms_a_late_close(cx: &mut gpui::TestAppContext) {
        use fibo_core::delivery::Settled;

        let cx = cx.add_empty_window();
        let mut ws = fibo_core::sample::every_state();
        ws.outcome_versions = OutcomeVersions::begin("here".into());
        Arc::make_mut(ws.content.get_mut("tasked").unwrap()).turn_key = "seen".into();
        let owner = crate::workbench::tests::bench(cx, "here", ws);
        owner.update(cx, |w, cx| {
            let applied = |current| {
                Settled::Confirmed(Reply::OutcomeApplied {
                    version: Some("saved".into()),
                    current,
                })
            };
            for (result, current) in [
                (
                    Settled::Unknown {
                        sent: true,
                        error: std::io::Error::other("lost"),
                    },
                    false,
                ),
                (applied(None), true),
                (applied(Some(Outcome::Completed)), false),
            ] {
                w.store.begin_busy(None);
                w.complete_todo("task", cx);
                w.end_busy();
                let save = w.store.next_queued().unwrap().0;
                let mut receipt =
                    requests::Receipt::new(&save, &result, current, SystemTime::now());
                assert!(w.settle_mark(&save, &mut receipt, cx));
                assert!(receipt.message().is_some());
                assert!(w.overview.toast.is_none());
                let mut late = requests::Receipt::new(
                    &save,
                    &applied(Some(Outcome::Completed)),
                    true,
                    SystemTime::now(),
                );
                assert!(!w.settle_mark(&save, &mut late, cx));
                assert!(w.store.next_queued().is_none());
            }
        });
    }

    #[cfg(feature = "visual-test")]
    #[gpui::test]
    fn offered_todos_wait_for_their_own_receipts_on_the_original_host(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::machines::{Link, Remote, Spec};
        use crate::workbench::tests::bench;
        use fibo_core::delivery::Settled;

        let cx = cx.add_empty_window();
        let mut ws = fibo_core::sample::every_state();
        ws.outcome_versions = OutcomeVersions::begin("far".into());
        ws.edit(Edit::AddTaskFrom {
            task: Task {
                id: "other".into(),
                ..ws.tasks[0].clone()
            },
            session: Some("tasked".into()),
        })
        .unwrap();
        for (id, task) in [("tasked", "task"), ("running", "task"), ("review", "other")] {
            ws.edit(Edit::AssignTask {
                id: id.into(),
                task: Some(task.into()),
            })
            .unwrap();
            Arc::make_mut(ws.content.get_mut(id).unwrap()).turn_key = "seen".into();
        }
        let local = bench(cx, "here", ws.clone());
        let owner = bench(cx, "far", ws);
        let todos = owner.update(cx, |w, _| {
            w.hosts.embedded = true;
            w.store.begin_busy(None);
            w.session_todo_offer("tasked").unwrap().1
        });
        assert_eq!(
            todos
                .todos
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
            ["task", "other"]
        );
        local.update(cx, |w, cx| {
            w.store.begin_busy(None);
            let route = Remote::new(Spec::new("far".into()));
            route.view.lock().unwrap().link = Link::Online;
            let (_, mut session) = drag_tests::card();
            session.id = "tasked".into();
            session.remote = Some(RemoteOwner::capture(&route, "far".into()));
            w.machines.push(route);
            w.hosts.views.push(("far".into(), owner.clone()));
            let undo = Decision {
                session,
                outcome: Outcome::Open,
            };
            w.complete_offered_todos(Some(&undo), &todos, cx);
            w.end_busy();
            assert!(w.store.next_queued().is_none());
        });
        owner.update(cx, |w, cx| {
            w.end_busy();
            let save = w.store.next_queued().unwrap().0;
            let refused = w.store.next_queued().unwrap().0;
            let Request::DecideOutcome {
                request: Some(_),
                version,
                edit:
                    Edit::CompleteLinkedTodo {
                        id,
                        session,
                        seen: Outcome::Open,
                    },
            } = &save
            else {
                panic!("expected a named to-do decision");
            };
            assert_eq!(id, "task");
            assert_eq!(session, "tasked");
            assert_eq!(Some(version), w.workspace.task_outcome_version(id).as_ref());
            assert!(w.store.next_queued().is_none());
            let mut failure = requests::Receipt::new(
                &refused,
                &Settled::Refused("conflict".into()),
                false,
                SystemTime::now(),
            );
            assert!(w.settle_mark(&refused, &mut failure, cx));
            assert!(failure.error.unwrap().contains("conflict"));
            assert!(w.store.next_queued().is_none());
            assert!(w.overview.toast.is_none());

            let original = w.workspace.agent_run("pty-tasked").unwrap();
            // A refresh while waiting must not lend the close its newer target.
            let stamp = w.workspace.agent_runs.get_mut("tasked").unwrap();
            stamp.token = "replacement".into();
            stamp.input = Some(10);
            Arc::make_mut(w.workspace.content.get_mut("tasked").unwrap()).turn_key = "later".into();
            Arc::make_mut(w.workspace.content.get_mut("running").unwrap()).turn =
                fibo_core::content::Turn::Completed;
            let confirmed = Settled::Confirmed(Reply::OutcomeApplied {
                version: Some("written".into()),
                current: Some(Outcome::Completed),
            });
            let mut receipt = requests::Receipt::new(&save, &confirmed, true, SystemTime::now());
            assert!(w.settle_mark(&save, &mut receipt, cx));
            assert!(receipt.notice.is_some(), "the busy pane stayed open");
            assert!(!w.settle_mark(&save, &mut receipt, cx));
            let Request::Edit {
                request: Some(id),
                edit,
            } = w.store.next_queued().unwrap().0
            else {
                panic!("expected a named close");
            };
            assert_ne!(Some(id), receipt.id);
            assert_eq!(
                edit,
                Edit::CloseTaskPane {
                    task: "task".into(),
                    task_version: "written".into(),
                    run: original,
                    turn: "seen".into(),
                    input: 0,
                    failed_at: None,
                    version: w.workspace.session_outcome_version("tasked").unwrap(),
                }
            );
            assert!(w.store.next_queued().is_none());
        });
    }

    #[test]
    fn undo_uses_the_written_version_and_the_original_turn_and_reminder() {
        let (_, mut session) = drag_tests::card();
        let reminder = Outcome::Deferred {
            reason: "after lunch".into(),
            until: 1200,
        };
        session.seen.outcome = reminder.clone();
        let shown = session.version.clone().unwrap();
        let decision = Decision {
            session,
            outcome: Outcome::Completed,
        };
        let id = RequestId::fresh();
        let Some(Request::DecideOutcome {
            edit: Edit::SetOutcome {
                seen: Some(seen), ..
            },
            version,
            request,
        }) = decision.request(id.clone())
        else {
            panic!("the drop must be a versioned decision");
        };
        assert_eq!(version, shown);
        assert_eq!(request, Some(id.clone()));
        assert_eq!(seen.outcome, reminder);
        let undo = decision.reversed("our-write".into());
        let Some(Request::DecideOutcome {
            edit:
                Edit::SetOutcome {
                    id: session,
                    outcome,
                    seen: Some(expected),
                },
            version,
            request,
        }) = undo.request(RequestId::fresh())
        else {
            panic!("undo needs its own named decision");
        };
        assert_eq!(session, "session");
        assert_eq!(version, "our-write");
        assert_ne!(request.unwrap(), id);
        assert_eq!(expected.turn, "first");
        assert_eq!(expected.outcome, Outcome::Completed);
        assert_eq!(outcome, reminder);
    }

    #[cfg(all(feature = "visual-test", unix))]
    #[gpui::test]
    fn a_late_plugin_reload_preserves_the_remote_drop_retry(cx: &mut gpui::TestAppContext) {
        use crate::machines::{Remote, Spec};
        use gpui::VisualContext;
        use std::os::unix::net::UnixListener;

        let socket = std::env::temp_dir().join(format!("fibo-reload-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let mut replies = [Reply::Ok, Reply::Error("reload failed".into())].into_iter();
            while replies.len() != 0 {
                let (mut stream, _) = listener.accept().unwrap();
                let _: Request = receive(&mut stream).unwrap();
                let hello = Reply::Hello {
                    major: MAJOR,
                    instance: "local".into(),
                    build: Default::default(),
                };
                send(&mut stream, CONTROL, &hello).unwrap();
                match receive(&mut stream).unwrap() {
                    Request::WatchRecognition => continue,
                    Request::ReloadPlugins => {
                        send(&mut stream, CONTROL, &replies.next().unwrap()).unwrap()
                    }
                    other => panic!("unexpected request {other:?}"),
                }
            }
        });
        let (_, cx) = cx.add_window_view(|_, _| gpui::EmptyView);
        let bench = cx.new_window_entity(|window, cx| {
            let (tx, _) = futures::channel::mpsc::unbounded();
            Workbench::initial(
                crate::attach::Host::of(&socket),
                Store::new(socket.clone(), tx),
                Workspace::default(),
                Nav::default(),
                Search::new(window, cx),
                cx,
            )
        });
        let id = RequestId::fresh();
        let sent = std::time::SystemTime::now();
        let retry = bench.update(cx, |w, cx| {
            let (_, mut session) = drag_tests::card();
            w.machines.push(Remote::new(Spec::new("remote".into())));
            session.remote = Some(RemoteOwner::capture(&w.machines[0], "remote".into()));
            let decision = Decision {
                session,
                outcome: Outcome::Completed,
            };
            w.hosts.outcomes.insert(
                id.clone(),
                PendingDrop {
                    text: Some("drop".into()),
                    decision,
                },
            );
            w.remote_receipt(
                &requests::Receipt {
                    id: Some(id.clone()),
                    error: Some("lost".into()),
                    notice: None,
                    unknown: true,
                    sent_at: Some(sent),
                    applied: None,
                },
                cx,
            );
            w.shown_retry().unwrap().clone()
        });

        // The installation can finish after the panel was closed, either
        // while the local store is idle or behind another action.
        for queued in [false, true] {
            bench.update(cx, |w, cx| {
                if queued {
                    w.store.begin_busy(None);
                }
                w.request(Request::ReloadPlugins, cx);
                if queued {
                    w.end_busy();
                    w.run_waiting(cx);
                }
                assert!(w.store.busy());
            });
            cx.run_until_parked();
            bench.update(cx, |w, _| {
                assert!(!w.store.busy());
                assert_eq!(w.shown_error(), Some("lost"));
                assert!(Rc::ptr_eq(w.shown_retry().unwrap(), &retry));
                assert!(
                    matches!(&w.unsure, Some((_, requests::Retry::Board(key, pending, Some(at))))
                    if key == &id && *at == sent && pending.belongs_to(&w.machines[0]))
                );
                if queued {
                    assert_eq!(w.overview.toast.as_ref().unwrap().text, "reload failed");
                }
            });
        }
        server.join().unwrap();
        std::fs::remove_file(socket).unwrap();
    }

    #[test]
    fn an_unversioned_card_cannot_overwrite_an_existing_decision() {
        let (_, mut session) = drag_tests::card();
        session.version = None;
        let decision = Decision {
            session,
            outcome: Outcome::Completed,
        };
        assert!(decision.request(RequestId::fresh()).is_none());
    }
}
