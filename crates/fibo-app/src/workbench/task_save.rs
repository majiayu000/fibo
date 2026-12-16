//! A save belongs to the editor that issued it. The request, task and action
//! after success stay together across lost replies and a sidebar expansion.
use super::*;
use fibo_core::delivery::{PATIENCE, Settled};
use std::time::Instant;

pub(super) struct Save {
    pub(super) id: RequestId,
    edit: Edit,
    pub(super) start: bool,
    page: nav::SavedPage,
    created: Instant,
    waiting: bool,
    sent: bool,
    /// A defer form submits a deadline but edits a reason and a number of hours.
    pub(super) defer_fields: Option<[String; 2]>,
}

impl Save {
    pub(super) fn task_edit(mut draft: Task, original: Option<&Task>) -> Edit {
        if let Some(task) = original {
            draft.id.clone_from(&task.id);
            Edit::EditTask {
                before: Box::new(task.clone()),
                after: draft,
            }
        } else {
            draft.id = id();
            draft.acceptance = merge_criteria(draft.acceptance);
            Edit::AddTask(draft)
        }
    }

    fn new(edit: Edit, start: bool, page: nav::SavedPage) -> Self {
        Self {
            id: RequestId::fresh(),
            edit,
            start,
            page,
            created: Instant::now(),
            waiting: true,
            sent: false,
            defer_fields: None,
        }
    }

    pub(super) fn task(&self) -> Option<&Task> {
        match &self.edit {
            Edit::AddTask(task) | Edit::EditTask { after: task, .. } => Some(task),
            _ => None,
        }
    }

    pub(super) fn same_draft(&self, mut draft: Task) -> bool {
        if let Edit::AddTask(task) = &self.edit {
            draft.id.clone_from(&task.id);
            draft.acceptance = merge_criteria(draft.acceptance);
        }
        self.task() == Some(&draft)
    }

    fn request(&self) -> Request {
        Request::Edit {
            request: Some(self.id.clone()),
            edit: self.edit.clone(),
        }
    }

    /// Only a definitely unsent draft can be replaced without checking its old intent.
    pub(super) fn reuse(&self, unchanged: bool) -> bool {
        self.waiting || self.sent || unchanged
    }

    fn retry(&mut self) -> Option<Request> {
        if self.waiting {
            return None;
        }
        self.waiting = true;
        Some(self.request())
    }

    /// An unsent retry cannot turn an earlier lost reply into evidence of no write.
    fn failed_delivery(&mut self, sent: &mut bool) {
        self.waiting = false;
        self.sent |= *sent;
        *sent = self.sent;
    }

    fn take(slot: &mut Option<Self>, id: &RequestId) -> Option<Self> {
        slot.take_if(|save| &save.id == id)
    }

    fn launch(&self, confirmed: bool, page: &nav::SavedPage) -> Option<String> {
        if confirmed && self.start && self.page == *page {
            Some(self.task()?.id.clone())
        } else {
            None
        }
    }
}

/// A board capture restores a rejected draft on the next open, and a lost
/// reply reuses its original submission. Neither replaces a newer card.
pub(super) struct BoardSave {
    pub(super) save: Save,
    pub(super) filter: Option<SpaceFilter>,
    pub(super) changed_only: bool,
    pub(super) refused: bool,
}

impl TaskUi {
    pub(super) fn abandon_board_draft(&mut self) {
        self.board_original = None;
        if let Some(id) = self.board_reopened.take() {
            self.board_saves.retain(|board| board.save.id != id);
        }
    }

    pub(super) fn recover_board_draft(&mut self) {
        if !self.board_draft.is_empty()
            || self.board_reopened.is_some()
            || self.board_original.is_some()
        {
            return;
        }
        let Some(at) = self
            .board_saves
            .iter()
            .position(|b| b.refused || !b.save.waiting)
        else {
            return;
        };
        let board = &self.board_saves[at];
        let Some(task) = board.save.task() else {
            return;
        };
        self.board_draft.clone_from(&task.title);
        self.board_draft_space = Some(task.space.clone());
        if let Edit::EditTask { before, .. } = &board.save.edit {
            self.board_original = Some((**before).clone());
        }
        if board.refused {
            self.board_saves.remove(at);
        } else {
            self.board_reopened = Some(board.save.id.clone());
        }
    }

    pub(super) fn retry_board_draft(&mut self, title: &str, space: &str) -> Option<RequestId> {
        let id = self.board_reopened.as_ref()?;
        let at = self.board_saves.iter().position(|b| &b.save.id == id)?;
        let save = &self.board_saves[at].save;
        if save.reuse(
            save.task()
                .is_some_and(|t| t.title == title && t.space == space),
        ) {
            return Some(id.clone());
        }
        // No attempt arrived, and the user submitted a different intent.
        self.board_reopened = None;
        self.board_saves.remove(at);
        None
    }

    fn pending(&mut self, id: &RequestId) -> Option<&mut Save> {
        self.quick_save
            .iter_mut()
            .chain(self.form.as_mut().and_then(|f| f.sending.as_mut()))
            .chain(
                self.board_saves
                    .iter_mut()
                    .filter(|b| !b.refused)
                    .map(|b| &mut b.save),
            )
            .find(|s| &s.id == id)
    }

    /// Check at dispatch. A retry can spend its remaining receipt lifetime queued.
    pub(super) fn expired_save(&mut self, request: &Request) -> bool {
        let Request::Edit {
            request: Some(id), ..
        } = request
        else {
            return false;
        };
        let Some(save) = self.pending(id) else {
            return false;
        };
        if save.sent && save.created.elapsed() + PATIENCE >= Duration::from_secs(REQUEST_KEPT_SECS)
        {
            save.waiting = false;
            return true;
        }
        false
    }

    /// Both the retry strip and the save button refer to this editor's request.
    pub(super) fn uncertain_save(
        &mut self,
        request: &Request,
        settled: &mut Settled,
    ) -> Option<RequestId> {
        let Request::Edit {
            request: Some(id), ..
        } = request
        else {
            return None;
        };
        let Settled::Unknown { sent, .. } = settled else {
            return None;
        };
        self.pending(id)?.failed_delivery(sent);
        Some(id.clone())
    }
}

impl Workbench {
    pub(super) fn submit_save(
        &mut self,
        mut edit: Edit,
        start: bool,
        cx: &mut Context<Self>,
    ) -> Save {
        self.workspace.stamp(&mut edit);
        let save = Save::new(edit, start, self.nav.page());
        self.request(save.request(), cx);
        save
    }

    pub(super) fn retry_save(&mut self, id: &RequestId, cx: &mut Context<Self>) {
        let Some(save) = self.tasks.pending(id) else {
            self.error = Some(t!("原草稿已关闭，请先核对保存结果").into());
            self.unsure = None;
            cx.notify();
            return;
        };
        if let Some(request) = save.retry() {
            self.request(request, cx);
        }
    }

    /// Only the original editor can close itself or follow the saved task.
    pub(super) fn settle_save(
        &mut self,
        receipt: &requests::Receipt,
        current: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = receipt.id.as_ref() else {
            return;
        };
        if receipt.unknown_sent.is_some() {
            return;
        }
        let confirmed = receipt.error.is_none();
        let visible = self.hosts.showing.is_none()
            && !self.undrawn()
            && self.settings.is_none()
            && self.diagnostics.is_none()
            && !self.search.is_open();
        let page = self.nav.page();
        if let Some(at) = self.tasks.board_saves.iter().position(|b| &b.save.id == id) {
            self.settle_board_save(
                at,
                confirmed,
                visible && current && self.tasks.board_saves[at].save.page == page,
                cx,
            );
            return;
        }
        let save = if let Some(save) = Save::take(&mut self.tasks.quick_save, id) {
            if !confirmed {
                return;
            }
            let Some(task) = save.task() else { return };
            let Some((field, _)) = &self.tasks.quick_task else {
                return;
            };
            if field.read(cx).text.trim() != task.title {
                self.tasks.quick_original = Some(task.clone());
                if visible {
                    self.draft_updated(cx);
                }
                return;
            }
            self.tasks.quick_task = None;
            self.tasks.quick_original = None;
            if self.tasks.form.is_some() {
                return;
            }
            save
        } else if let Some(form) = &mut self.tasks.form
            && let Some(save) = Save::take(&mut form.sending, id)
        {
            if !confirmed {
                return;
            }
            if !Self::same_form(form, &save, cx) || !visible || save.page != page {
                if let Some(task) = save.task() {
                    form.original = Some(task.clone());
                    if visible {
                        self.draft_updated(cx);
                    }
                }
                return;
            }
            self.close_form(cx);
            save
        } else {
            return;
        };
        if visible && let Some(task) = save.launch(current, &page) {
            if self.workspace.tasks.iter().any(|t| t.id == task) {
                self.launch(false, Some(task), cx);
            } else {
                self.error = Some(t!("待办已保存，当前工作区找不到它，未启动").into());
                self.unsure = None;
            }
        }
    }

    pub(super) fn draft_updated(&mut self, cx: &mut Context<Self>) {
        self.show_toast(
            t!("原待办已保存，当前修改还在草稿中，请再次保存").into(),
            None,
            false,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(title: &str) -> Task {
        Task {
            id: String::new(),
            space: "original".into(),
            title: title.into(),
            description: String::new(),
            acceptance: vec![],
            agent: Agent::Claude,
        }
    }

    fn save(title: &str) -> Save {
        Save::new(
            Save::task_edit(draft(title), None),
            true,
            Nav::default().page(),
        )
    }

    fn lost(sent: bool) -> Settled {
        Settled::Unknown {
            sent,
            error: std::io::Error::other("wire"),
        }
    }

    fn expanded(save: Save) -> Form {
        Form {
            kind: FormKind::Task,
            cleanup_session: None,
            original: None,
            fields: vec![],
            agent: Agent::Claude,
            space: "original".into(),
            criteria: vec![],
            tried: false,
            sending: Some(save),
            _watch: vec![],
        }
    }

    #[test]
    fn an_abandoned_save_cannot_launch_over_the_replacement_editor() {
        let first = save("same");
        let id = first.id.clone();
        let mut ui = TaskUi {
            quick_save: Some(first),
            ..TaskUi::default()
        };
        ui.discard_quick_save();
        ui.quick_save = Some(save("same"));
        assert!(Save::take(&mut ui.quick_save, &id).is_none());
        assert!(ui.quick_save.is_some());
    }

    #[test]
    fn only_the_matching_confirmed_save_can_launch_its_task() {
        let mut first = Some(save("first"));
        let mut second = Some(save("second"));
        let one = first.as_ref().unwrap().id.clone();
        let two = second.as_ref().unwrap().id.clone();
        let page = Nav::default().page();
        assert!(Save::take(&mut first, &RequestId::fresh()).is_none());
        assert!(Save::take(&mut first, &two).is_none());
        let accepted = Save::take(&mut second, &two).unwrap();
        assert_eq!(
            accepted.launch(true, &page),
            Some(accepted.task().unwrap().id.clone())
        );
        let elsewhere = Nav::new("other".into(), None, false).page();
        assert!(accepted.launch(true, &elsewhere).is_none());
        assert!(
            Save::take(&mut first, &one)
                .unwrap()
                .launch(false, &page)
                .is_none()
        );
        assert!(Save::take(&mut first, &one).is_none());
        assert!(Save::take(&mut second, &two).is_none());
    }

    #[test]
    fn lost_save_after_expansion_and_later_typing_checks_the_original_request_once() {
        let original = save("a");
        let id = original.id.clone();
        let request = original.request();
        let mut ui = TaskUi {
            quick_save: Some(original),
            ..TaskUi::default()
        };
        assert!(ui.pending(&id).unwrap().retry().is_none());
        assert_eq!(
            ui.uncertain_save(&request, &mut lost(true)),
            Some(id.clone())
        );
        ui.form = Some(expanded(ui.quick_save.take().unwrap()));
        let pending = ui.pending(&id).unwrap();
        assert!(pending.same_draft(draft("a")));
        assert!(pending.reuse(pending.same_draft(draft("b"))));
        let retry = pending.retry().unwrap();
        assert!(
            matches!(&retry, Request::Edit { request: Some(other), edit } if other == &id && edit == &pending.edit)
        );
        assert!(pending.retry().is_none());

        let mut offline = lost(false);
        assert_eq!(ui.uncertain_save(&retry, &mut offline), Some(id.clone()));
        assert!(matches!(offline, Settled::Unknown { sent: true, .. }));
        let form = ui.form.as_mut().unwrap();
        let saved = Save::take(&mut form.sending, &id).unwrap();
        assert!(saved.start);
        assert!(!saved.same_draft(draft("b")));
        let original = saved.task().unwrap();
        let corrected = Save::task_edit(draft("b"), Some(original));
        assert!(matches!(corrected, Edit::EditTask { before, after }
                if *before == *original && after.id == original.id && after.title == "b"));
    }

    #[test]
    fn only_definitely_unsent_writes_can_be_replaced_or_retried_past_retention() {
        for sent in [false, true] {
            let mut pending = save("a");
            let mut arrived = sent;
            pending.failed_delivery(&mut arrived);
            assert!(pending.reuse(true));
            assert_eq!(pending.reuse(false), sent);
            let retry = pending.retry().unwrap();
            pending.created -= Duration::from_secs(REQUEST_KEPT_SECS);
            let mut ui = TaskUi {
                quick_save: Some(pending),
                ..TaskUi::default()
            };
            assert_eq!(ui.expired_save(&retry), sent);
            assert_eq!(ui.quick_save.unwrap().waiting, !sent);
        }
    }

    fn capture(title: &str) -> BoardSave {
        BoardSave {
            save: save(title),
            filter: None,
            changed_only: false,
            refused: false,
        }
    }

    #[test]
    fn a_board_failure_cannot_overwrite_a_newer_draft_or_capture_the_wrong_retry() {
        let mut refused = capture("a");
        let rejected_id = refused.save.id.clone();
        refused.refused = true;
        let unknown = capture("b");
        let retry_id = unknown.save.id.clone();
        let request = unknown.save.request();
        let mut ui = TaskUi {
            board_draft: "new".into(),
            board_saves: vec![refused, unknown],
            ..TaskUi::default()
        };
        assert_eq!(
            ui.uncertain_save(&request, &mut lost(true)),
            Some(retry_id.clone())
        );
        ui.recover_board_draft();
        assert_eq!(ui.board_draft, "new");
        assert!(ui.pending(&rejected_id).is_none());
        ui.board_draft.clear();
        ui.recover_board_draft();
        assert_eq!(ui.board_draft, "a");
        assert!(ui.board_reopened.is_none());
        assert_eq!(ui.board_saves.len(), 1);

        ui.board_draft.clear();
        ui.recover_board_draft();
        assert_eq!(ui.board_draft, "b");
        assert_eq!(ui.board_draft_space.as_deref(), Some("original"));
        assert_eq!(
            ui.retry_board_draft("changed", "elsewhere"),
            Some(retry_id.clone())
        );
        let retry = ui.pending(&retry_id).unwrap().retry().unwrap();
        assert!(
            matches!(retry, Request::Edit { edit: Edit::AddTask(task), request: Some(id) }
                if id == retry_id && task.title == "b" && task.space == "original")
        );
        ui.abandon_board_draft();
        assert!(ui.pending(&retry_id).is_none());
    }

    #[test]
    fn a_board_draft_only_replaces_an_unsent_save_after_an_actual_change() {
        let capture = capture("a");
        let request = capture.save.request();
        let id = capture.save.id.clone();
        let mut ui = TaskUi {
            board_saves: vec![capture],
            ..TaskUi::default()
        };
        ui.recover_board_draft();
        assert!(
            ui.board_draft.is_empty(),
            "pending capture must let another one open"
        );
        ui.uncertain_save(&request, &mut lost(false));
        ui.recover_board_draft();
        assert_eq!(ui.retry_board_draft("a", "original"), Some(id.clone()));
        assert_eq!(ui.retry_board_draft("b", "original"), None);
        assert!(ui.pending(&id).is_none());
    }

    #[test]
    fn a_busy_store_keeps_two_same_title_submissions_and_coalesces_only_their_own_replays() {
        let a = save("same");
        let b = save("same");
        assert_ne!(a.task().unwrap().id, b.task().unwrap().id);
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        let mut store = Store::new("/nonexistent/fibo.sock".into(), tx);
        store.begin_busy(Some(&Request::Workspace));
        for s in [&a, &a, &b, &b] {
            store.hold(s.request());
        }
        store.end_busy();
        for s in [&a, &b] {
            assert!(
                matches!(store.next_queued(), Some(Request::Edit { request: Some(id), edit })
                    if id == s.id && edit == s.edit)
            );
        }
        assert!(store.next_queued().is_none());
    }
}
