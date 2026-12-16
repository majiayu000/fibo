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
    pub(super) fn submit_drop(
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
        let (text, todos) = offer.unwrap_or((text, Vec::new()));
        let text = match &decision.session.remote {
            Some(remote) => t!("{text}（{machine}）", text, machine = remote.name),
            None => text,
        };
        let undo = Some(Rc::new(decision.reversed(version.to_owned())));
        if !todos.is_empty() {
            self.put_toast(text, undo, false, todos, todo_offer::OFFER_FOR, cx);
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
        todos: &[String],
        cx: &mut Context<Self>,
    ) {
        let complete = |owner: &mut Self, cx: &mut Context<Self>| {
            for todo in todos {
                owner.complete_todo(todo, cx);
            }
        };
        match undo {
            Some(change) => {
                if change.on_owner(self, cx, complete).is_none() {
                    self.card_changed(cx);
                }
            }
            None => complete(self, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        use std::{os::unix::net::UnixListener, time::Instant};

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
        let sent = Instant::now();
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
