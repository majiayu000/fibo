//! A user's request from sending to its receipt: one at a time, the rest queued; a
//! dropped link is waited out with the same request; refused or unknown, it says so
//! (docs/request-envelope/spec.md, step C).
use super::*;
use fibo_core::delivery::{PATIENCE, Settled};
use std::time::SystemTime;
#[cfg(test)]
#[path = "launch_wait_tests.rs"]
mod launch_wait_tests;
#[cfg(test)]
mod retry_tests;

/// The decision a button or an open menu actually showed. A later frame can
/// replace its handler but cannot lend this one a newer turn or execution.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct ShownSession {
    pub(super) id: String,
    pub(super) seen: SeenSession,
    version: Option<String>,
    pub(super) terminal: Option<String>,
    pub(super) run: Option<AgentRun>,
    input: Option<u64>,
    failed_at: Option<u64>,
}

impl ShownSession {
    pub(super) fn capture(w: &Workspace, s: &AgentSession) -> Self {
        Self {
            id: s.id.clone(),
            seen: w.seen_session(s),
            version: w.session_outcome_version(&s.id),
            terminal: live_terminal(w, s).map(|t| t.id.clone()),
            run: w.session_run(s),
            input: w.review_input(&s.id),
            failed_at: w.content.get(&s.id).and_then(|c| c.failed_at()),
        }
    }

    /// An action on a pane also owns a particular execution. An ordinary
    /// outcome action (including a historical row) never closes a pane.
    fn decision(
        &self,
        w: &Workspace,
        outcome: Outcome,
        pane: Option<&str>,
        id: RequestId,
    ) -> Result<Request, String> {
        let version = self
            .version
            .clone()
            .filter(|v| w.session_outcome_version(&self.id).as_ref() == Some(v))
            .ok_or(t!("这次看到的结局已变，请刷新后再操作"))?;
        let current = match pane {
            Some(terminal) => w.current_agent(terminal).filter(|s| {
                self.terminal.as_deref() == Some(terminal)
                    && live_terminal(w, s).is_some()
                    && w.session_run(s) == self.run
            }),
            None => w
                .agent_sessions
                .iter()
                .find(|s| s.id == self.id)
                .map(|s| &**s),
        };
        if current.is_none_or(|s| s.id != self.id || w.seen_session(s) != self.seen) {
            return Err(t!("卡片已变化，请看过当前内容再操作").into());
        }
        let edit = Edit::SetOutcome {
            id: self.id.clone(),
            seen: Some(self.seen.clone()),
            outcome,
        };
        let request = Some(id);
        Ok(match (&self.run, pane) {
            (Some(run), Some(_)) => Request::DecideRunOutcome {
                edit,
                version,
                request,
                run: run.clone(),
            },
            _ => Request::DecideOutcome {
                edit,
                version,
                request,
            },
        })
    }

    pub(super) fn close_target(&self) -> Option<(AgentRun, String, u64, Option<u64>)> {
        let run = self.run.clone()?;
        let SeenSession { turn, .. } = &self.seen;
        (!turn.is_empty()).then_some((run, turn.clone(), self.input?, self.failed_at))
    }
}

/// Retrying a board action also needs its owning workbench and the original
/// undo context. A later request must not inherit either.
pub(super) enum Retry {
    Save(RequestId),
    Request(Request, Option<SystemTime>),
    Board(RequestId, board_drawer::PendingDrop, Option<SystemTime>),
}

/// A save retried from its editor can be waiting behind a different write.
/// Its own stale notice must not be restored over the eventual success.
fn queued_save_retry(
    next: &Request,
    error: Option<&str>,
    pending: Option<&(std::rc::Rc<str>, Retry)>,
) -> bool {
    let Some((words, Retry::Save(saved))) = pending else {
        return false;
    };
    error == Some(words) && matches!(next, Request::Edit {request:Some(id), ..} if id==saved)
}

/// A window can keep showing a previous error while this request succeeds.
/// Only the result returned for this request may be sent to the board or its parent.
pub(super) struct Receipt {
    pub(super) id: Option<RequestId>,
    pub(super) error: Option<String>,
    /// A confirmed write whose current workspace could not be read.
    pub(super) notice: Option<String>,
    pub(super) unknown: bool,
    /// First attempt that may have arrived. None when definitely unsent.
    pub(super) sent_at: Option<SystemTime>,
    pub(super) applied: Option<String>,
}

pub(super) fn expired(sent_at: Option<SystemTime>) -> bool {
    // The Host expires receipts by wall time, including time the laptop spent asleep.
    // A clock that went backwards cannot establish that the receipt is still available.
    sent_at.is_some_and(|sent| {
        !sent
            .elapsed()
            .is_ok_and(|age| age.saturating_add(PATIENCE) < Duration::from_secs(REQUEST_KEPT_SECS))
    })
}

impl Receipt {
    pub(super) fn new(
        request: &Request,
        settled: &Settled,
        current: bool,
        started: SystemTime,
    ) -> Self {
        let id = match request {
            Request::Edit { request, .. }
            | Request::DecideOutcome { request, .. }
            | Request::DecideRunOutcome { request, .. } => request.clone(),
            _ => None,
        };
        let applied = match settled {
            Settled::Confirmed(Reply::OutcomeApplied {
                version,
                current: Some(_),
            }) if current => version.clone(),
            _ => None,
        };
        Self {
            id,
            error: settled.words(),
            notice: None,
            unknown: matches!(settled, Settled::Unknown { .. }),
            sent_at: matches!(settled, Settled::Unknown { sent: true, .. }).then_some(started),
            applied,
        }
    }
    fn refreshed(mut self, failure: Option<&str>) -> Self {
        self.notice = failure.map(|e| t!("变更已保存，工作区刷新失败，请核对结果（{e}）", e));
        self
    }
    pub(super) fn message(&self) -> Option<&str> {
        self.error.as_deref().or(self.notice.as_deref())
    }
    fn belongs_to(&self, hosts: &hosts::Hosts) -> bool {
        self.id.as_ref().is_some_and(|id| {
            hosts.outcomes.contains_key(id)
                || hosts
                    .closing
                    .as_ref()
                    .is_some_and(|(pending, _)| pending == id)
        })
    }
    pub(super) fn retry_in_time(&self) -> bool {
        self.unknown && !expired(self.sent_at)
    }
    fn can_retry(&self, request: &Request) -> bool {
        self.retry_in_time() && (self.sent_at.is_none() || fibo_core::delivery::resendable(request))
    }
}

impl Workbench {
    /// Marks a user action in flight; the label appears only if it outlasts 300ms.
    pub(super) fn begin_busy(&mut self, request: Option<&Request>, cx: &mut Context<Self>) {
        let seq = self.store.begin_busy(request);
        if let Some(Request::Edit {
            request: Some(id),
            edit: Edit::SetSetting(change),
        }) = request
            && let Some(view) = &self.settings
            && view.read(cx).owns_setting(Some(id))
        {
            view.update(cx, |v, cx| {
                v.start_setting(id.clone(), *change);
                cx.notify();
            });
        }
        self.error = None;
        self.unsure = None;
        self.remote_note = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.store.mark_slow(seq) {
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn end_busy(&mut self) {
        self.store.end_busy();
    }
    pub(super) fn request(&mut self, request: Request, cx: &mut Context<Self>) {
        if matches!(request, Request::ReloadPlugins) {
            // An install can outlive its panel. Even when idle, drain its
            // automatic reload like a queued follow-up to keep the user's retry.
            self.store.hold(request, None);
            self.run_waiting(cx);
        } else {
            self.request_after(request, None, cx);
        }
    }

    /// A retry keeps the earliest possible delivery time, even across
    /// queueing or a later attempt that never connected.
    pub(super) fn request_after(
        &mut self,
        request: Request,
        previous: Option<SystemTime>,
        cx: &mut Context<Self>,
    ) {
        if self.store.busy() {
            self.store.hold(request, previous);
            return;
        }
        self.begin_busy(Some(&request), cx);
        let sent = self.store.instance().map(str::to_owned);
        let started = previous.unwrap_or_else(SystemTime::now);
        let blocked = expired(previous);
        let task = (!blocked).then(|| cx.background_spawn(self.store.deliver(request.clone())));
        cx.spawn(async move |this, cx| {
            // Finish via the same asynchronous receipt path, including a
            // board whose owner registered its pending drop after dispatch.
            let (instance, mut settled, sync_error) = match task {
                Some(task) => task.await,
                None => (
                    None,
                    Settled::Refused(
                        t!("无法确认上次操作的回执仍在保留期内，未重试。请先核对工作区").into(),
                    ),
                    None,
                ),
            };
            if previous.is_some()
                && let Settled::Unknown { sent, .. } = &mut settled
            {
                *sent = true;
            }
            let _ = this.update(cx, |this, cx| {
                this.end_busy();
                let confirmed = matches!(settled, Settled::Confirmed(_));
                let refused_edit = matches!(request, Request::Edit { .. })
                    && matches!(settled, Settled::Refused(_));
                let received_workspace =
                    matches!(&settled, Settled::Confirmed(Reply::Workspace(_)));
                let decision = matches!(
                    &request,
                    Request::DecideOutcome { .. } | Request::DecideRunOutcome { .. }
                );
                let current = (received_workspace || decision && confirmed)
                    && this
                        .store
                        .observe_receipt(sent.as_deref(), instance.as_deref());
                let mut receipt = Receipt::new(&request, &settled, current, started)
                    .refreshed(sync_error.as_deref());
                if blocked {
                    receipt.unknown = true;
                    receipt.sent_at = previous;
                }
                let save = this.tasks.uncertain_save(&receipt);
                let id = receipt.id.clone();
                let mark = id
                    .as_ref()
                    .and_then(|id| this.layout.pending_marks.remove(id));
                if let Some(animation) = &mark
                    && let Some(version) = &receipt.applied
                {
                    if let Some((terminal, seq)) = animation
                        && let Some(animation) = this
                            .layout
                            .completing
                            .get_mut(terminal)
                            .filter(|r| r.seq == *seq)
                    {
                        animation.applied = Some(version.clone());
                    }
                    if let Request::DecideOutcome { edit, .. }
                    | Request::DecideRunOutcome { edit, .. } = &request
                    {
                        this.offer_completed_session(edit, cx);
                    }
                }
                let confirmed_revision = match &settled {
                    Settled::Confirmed(Reply::Workspace(w)) if current => Some(w.revision),
                    _ => None,
                };
                let resized = this.settle_resize(id.as_ref(), confirmed_revision);
                if matches!(request, Request::ReloadPlugins)
                    && this.shown_retry().is_some()
                    && let Some(words) = &receipt.error
                {
                    this.show_toast(words.clone(), None, true, cx);
                } else if let Some(words) = &receipt.error {
                    this.error = Some(words.clone());
                    let retry = if !receipt.can_retry(&request) {
                        None
                    } else if let Some(id) = save {
                        Some(Retry::Save(id))
                    } else if (!decision || mark.is_some())
                        && !matches!(
                            request,
                            Request::Edit {
                                edit: Edit::AddTask(_) | Edit::EditTask { .. },
                                ..
                            }
                        )
                    {
                        Some(Retry::Request(request, receipt.sent_at))
                    } else {
                        None
                    };
                    this.unsure = retry.map(|retry| (words.as_str().into(), retry));
                } else if let Settled::Confirmed(Reply::Workspace(w)) = settled {
                    if current
                        && w.revision >= this.workspace.revision
                        && matches!(
                            &request,
                            Request::Edit {
                                edit: Edit::CloseCompleted { .. },
                                ..
                            }
                        )
                    {
                        this.follow_closed_tab(&w);
                    }
                    this.apply_host_workspace(instance.as_deref(), w, cx);
                    if current && let Request::Edit { edit, .. } = &request {
                        this.offer_completed_session(edit, cx);
                    }
                }
                this.settle_save(&receipt, current, cx);
                if let Some(notice) = &receipt.notice {
                    this.error = Some(notice.clone());
                    this.unsure = None;
                }
                // OutcomeApplied carries the write's version, not a workspace snapshot.
                if decision
                    || refused_edit
                    || sync_error.is_some()
                    || resized && !confirmed
                    || received_workspace && this.store.behind(this.workspace.revision)
                {
                    this.sync(cx);
                }
                this.settle_drop(&receipt, cx);
                if let Some(view) = &this.settings
                    && receipt.id.is_some()
                {
                    view.update(cx, |v, cx| {
                        if v.finish_setting(&receipt) {
                            cx.notify();
                        }
                    });
                }
                if this.hosts.embedded {
                    cx.emit(super::hosts::HostEvent::Receipt(receipt));
                }
                this.run_waiting(cx);
            });
        })
        .detach();
    }
    pub(super) fn remote_receipt(&mut self, receipt: &Receipt, cx: &mut Context<Self>) {
        if !receipt.belongs_to(&self.hosts) {
            if let Some(message) = receipt.message() {
                self.remote_note = Some(message.to_owned());
                cx.notify();
            }
            return;
        }
        let id = receipt.id.as_ref();
        let error = receipt.error.as_deref();
        if let Some(message) = receipt.message() {
            self.error = Some(message.to_owned());
            self.unsure = None;
        }
        self.settle_drop(receipt, cx);
        if self
            .hosts
            .closing
            .as_ref()
            .is_some_and(|(pending, _)| Some(pending) == id)
        {
            let (_, terminal) = self.hosts.closing.take().unwrap();
            if self.peek.as_ref().is_some_and(|p| p.terminal == terminal) {
                if let Some(error) = error {
                    let peek = self.peek.as_mut().unwrap();
                    peek.answering = false;
                    peek.confirm_end = false;
                    peek.note = Some(error.to_owned());
                } else {
                    self.close_peek(cx);
                }
            }
        }
        cx.notify();
    }
    /// Starts what waited for the action that just ended: the next request, else the
    /// held launch. The ended action's error stays shown.
    pub(super) fn run_waiting(&mut self, cx: &mut Context<Self>) {
        let (error, unsure) = (self.error.take(), self.unsure.take());
        if let Some((next, previous)) = self.store.next_queued() {
            let retrying = queued_save_retry(&next, error.as_deref(), unsure.as_ref());
            self.request_after(next, previous, cx);
            if retrying {
                return;
            }
        } else if let Some(launch) = self.store.next_launch() {
            self.launch_in_slot(launch, cx);
        }
        if self.error.is_none() {
            self.error = error;
            self.unsure = unsure;
        }
        cx.notify();
    }
    pub(super) fn shown_pane(&self, terminal: &str) -> Option<ShownSession> {
        self.current_agent(terminal)
            .map(|s| ShownSession::capture(&self.workspace, s))
    }

    pub(super) fn shown_session(&self, id: &str) -> Option<ShownSession> {
        self.workspace
            .agent_sessions
            .iter()
            .find(|s| s.id == id)
            .map(|s| ShownSession::capture(&self.workspace, s))
    }

    pub(super) fn record_decision(
        &mut self,
        shown: &ShownSession,
        outcome: Outcome,
        animation: Option<(&str, u64)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let id = RequestId::fresh();
        let request = match shown.decision(
            &self.workspace,
            outcome,
            animation.map(|(t, _)| t),
            id.clone(),
        ) {
            Ok(request) => request,
            Err(reason) => {
                self.error = Some(reason);
                self.unsure = None;
                cx.notify();
                return false;
            }
        };
        self.layout.pending_marks.insert(
            id,
            animation.map(|(terminal, seq)| (terminal.to_owned(), seq)),
        );
        self.request(request, cx);
        true
    }

    /// Sends an edit made on what this window shows, named so a resend applies it once:
    /// an outcome change carries the outcome and turn seen here, refused if either moved.
    pub(super) fn edit(&mut self, edit: Edit, cx: &mut Context<Self>) {
        self.edit_named(edit, cx);
    }
    /// `edit`, returning the id its receipt will carry.
    pub(super) fn edit_named(&mut self, mut edit: Edit, cx: &mut Context<Self>) -> RequestId {
        self.workspace.stamp(&mut edit);
        let id = RequestId::fresh();
        let request = Some(id.clone());
        self.request(Request::Edit { request, edit }, cx);
        id
    }
    pub(super) fn close_form(&mut self, cx: &mut Context<Self>) {
        if self.tasks.form.is_some() {
            self.go(Navigate::CloseForm, cx);
        }
    }
    pub(super) fn shown_error(&self) -> Option<&str> {
        self.store
            .shown_error(self.error.as_deref().or(self.remote_note.as_deref()))
    }
    pub(super) fn shown_retry(&self) -> Option<&std::rc::Rc<str>> {
        let (words, _) = self.unsure.as_ref()?;
        (self.error.as_deref() == Some(&**words)).then_some(words)
    }
    /// The last request's error; when its outcome is unknown, a button sends it again
    /// under the same id, which the host applies at most once.
    pub(super) fn error_strip(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let error = self.shown_error()?.to_owned();
        let mut strip = div()
            .flex()
            .items_center()
            .gap(px(T::S10))
            .px(px(T::S14))
            .py(px(T::S6))
            .child(label(error).text_color(Tone::Danger.ink()));
        if let Some(words) = self.shown_retry() {
            let shown = words.clone();
            strip = strip.child(button("retry-request", t!("重试")).on_click(cx.listener(
                move |this, _, _, cx| {
                    if this.error.as_deref() == Some(&*shown)
                        && let Some((_, retry)) = this
                            .unsure
                            .take_if(|(now, _)| std::rc::Rc::ptr_eq(now, &shown))
                    {
                        this.error = None;
                        match retry {
                            Retry::Save(id) => this.retry_save(&id, cx),
                            Retry::Request(request, previous) => {
                                // Keep the same outcome receipt and retry affordance.
                                // A late reply must never restart the animation.
                                if let Request::DecideOutcome {
                                    request: Some(id), ..
                                }
                                | Request::DecideRunOutcome {
                                    request: Some(id), ..
                                } = &request
                                {
                                    this.layout.pending_marks.insert(id.clone(), None);
                                }
                                this.request_after(request, previous, cx);
                            }
                            Retry::Board(id, pending, previous) => {
                                this.retry_drop(id, pending, previous, cx)
                            }
                        }
                        cx.notify();
                    }
                },
            )));
        }
        // Every error can be put away: a message the user has read should not stay over
        // the work until something else replaces it.
        strip = strip.child(div().flex_1()).child(
            button("error-dismiss", "×")
                .aria_label(t!("关掉这条提示"))
                .w(px(T::ICON_WIDTH))
                .h(px(T::ICON_WIDTH))
                .px_0()
                .text_color(T::color(T::muted()))
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.error.take().is_some() {
                        this.unsure = None;
                    } else if this.remote_note.take().is_none() {
                        this.store.settle_sync(None);
                    }
                    cx.notify();
                })),
        );
        Some(strip)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_embedded_failure_only_settles_its_own_pending_operation() {
        let id = RequestId::fresh();
        let refused = Settled::Refused("changed".into());
        let receipt = Receipt::new(&decision(&id), &refused, false, SystemTime::now());
        let mut hosts = hosts::Hosts::default();
        assert!(!receipt.belongs_to(&hosts));
        hosts.closing = Some((id, "original".into()));
        assert!(receipt.belongs_to(&hosts));
        let other = Receipt::new(
            &decision(&RequestId::fresh()),
            &refused,
            false,
            SystemTime::now(),
        );
        assert!(!other.belongs_to(&hosts));
        assert!(
            !Receipt::new(&Request::Workspace, &refused, false, SystemTime::now())
                .belongs_to(&hosts)
        );
    }

    #[test]
    fn a_lost_reply_cannot_offer_an_unnamed_write_again() {
        let mut unnamed = decision(&RequestId::fresh());
        if let Request::DecideOutcome { request, .. } = &mut unnamed {
            *request = None;
        }
        for sent in [false, true] {
            let lost = Settled::Unknown {
                sent,
                error: std::io::Error::other("lost"),
            };
            let receipt = Receipt::new(&unnamed, &lost, false, SystemTime::now());
            assert_eq!(receipt.can_retry(&unnamed), !sent);
            assert!(receipt.can_retry(&decision(&RequestId::fresh())));
        }
    }

    fn displayed_pane() -> (Workspace, ShownSession) {
        let mut w = fibo_core::sample::every_state();
        w.outcome_versions = OutcomeVersions::begin("host".into());
        w.agent_runs.insert(
            "review".into(),
            RunStamp {
                token: "first".into(),
                input: Some(0),
            },
        );
        std::sync::Arc::make_mut(w.content.get_mut("review").unwrap()).turn_key = "shown".into();
        let shown = ShownSession::capture(&w, w.current_agent("pty-review").unwrap());
        (w, shown)
    }

    #[test]
    fn a_displayed_completion_does_not_take_a_later_execution_in_the_same_terminal() {
        let (mut w, shown) = displayed_pane();
        let id = RequestId::fresh();
        let mark =
            |w: &Workspace| shown.decision(w, Outcome::Completed, Some("pty-review"), id.clone());
        let old = w.agent_run("pty-review").unwrap();
        w.revision += 1;
        let request = mark(&w).unwrap();
        assert!(matches!(&request, Request::DecideRunOutcome {
            run, edit: Edit::SetOutcome { seen: Some(seen), .. }, version, ..
        } if *run == old && seen == &shown.seen && Some(version) == shown.version.as_ref()));
        assert_eq!(
            Receipt::new(
                &request,
                &Settled::Refused("changed".into()),
                false,
                SystemTime::now()
            )
            .id,
            Some(id.clone())
        );
        w.agent_runs.insert(
            "review".into(),
            RunStamp {
                token: "second".into(),
                input: Some(0),
            },
        );
        assert!(mark(&w).is_err());
        assert_eq!(shown.close_target(), Some((old, "shown".into(), 0, None)));
    }

    #[test]
    fn a_displayed_completion_rejects_another_turn_or_a_restarted_host() {
        let (mut w, shown) = displayed_pane();
        let mark =
            |w: &Workspace, pane| shown.decision(w, Outcome::Completed, pane, RequestId::fresh());
        std::sync::Arc::make_mut(w.content.get_mut("review").unwrap()).turn_key = "later".into();
        assert!(mark(&w, Some("pty-review")).is_err());
        assert!(mark(&w, None).is_err());
        std::sync::Arc::make_mut(w.content.get_mut("review").unwrap()).turn_key = "shown".into();
        w.outcome_versions = OutcomeVersions::begin("restarted".into());
        assert!(mark(&w, Some("pty-review")).is_err());
        assert!(mark(&w, None).is_err());
    }

    #[test]
    fn a_displayed_completion_without_a_run_can_only_record_the_shown_decision() {
        let (mut w, _) = displayed_pane();
        w.agent_runs.clear();
        let shown = ShownSession::capture(&w, w.current_agent("pty-review").unwrap());
        let mark = |w: &Workspace| {
            shown.decision(
                w,
                Outcome::Completed,
                Some("pty-review"),
                RequestId::fresh(),
            )
        };
        assert!(matches!(mark(&w), Ok(Request::DecideOutcome { .. })));
        assert_eq!(shown.close_target(), None);
        w.agent_runs.insert(
            "review".into(),
            RunStamp {
                token: "new".into(),
                input: Some(0),
            },
        );
        assert!(mark(&w).is_err());
        assert_eq!(shown.close_target(), None);
    }

    fn decision(id: &RequestId) -> Request {
        Request::DecideOutcome {
            edit: Edit::SetOutcome {
                id: "session".into(),
                seen: Some(SeenSession {
                    turn: "one".into(),
                    outcome: Outcome::Open,
                }),
                outcome: Outcome::Completed,
            },
            version: "shown".into(),
            request: Some(id.clone()),
        }
    }

    #[test]
    fn a_queued_success_has_its_own_receipt_after_a_refusal() {
        let first = RequestId::fresh();
        let second = RequestId::fresh();
        let refused = Receipt::new(
            &decision(&first),
            &Settled::Refused("missing".into()),
            false,
            SystemTime::now(),
        );
        assert_eq!(refused.id, Some(first));
        assert_eq!(refused.error.as_deref(), Some("missing"));
        assert!(!refused.unknown);
        assert_eq!(refused.applied, None);
        let success = Settled::Confirmed(Reply::OutcomeApplied {
            version: Some("written".into()),
            current: Some(Outcome::Completed),
        });
        let confirmed = Receipt::new(&decision(&second), &success, true, SystemTime::now());
        assert_eq!(confirmed.id, Some(second));
        assert_eq!(confirmed.error, None);
        assert!(!confirmed.unknown);
        assert_eq!(confirmed.applied.as_deref(), Some("written"));
    }

    #[test]
    fn only_a_live_effect_gets_an_undo_version() {
        let request = decision(&RequestId::fresh());
        for (version, current, live) in [
            (None, None, true),                             // no change
            (Some("old"), None, true),                      // a replay after another decision
            (Some("old"), Some(Outcome::Completed), false), // superseded host
        ] {
            let result = Settled::Confirmed(Reply::OutcomeApplied {
                version: version.map(str::to_owned),
                current,
            });
            assert!(
                Receipt::new(&request, &result, live, SystemTime::now())
                    .applied
                    .is_none()
            );
        }
        let lost = Settled::Unknown {
            sent: true,
            error: std::io::Error::other("lost"),
        };
        let receipt = Receipt::new(&request, &lost, false, SystemTime::now());
        assert!(receipt.error.is_some());
        assert!(receipt.unknown && receipt.sent_at.is_some());
        assert!(receipt.applied.is_none());
    }
}
