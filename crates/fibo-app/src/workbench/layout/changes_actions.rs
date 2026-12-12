//! Review marks belong to this desktop. All file decisions belong to the
//! selected host, including when another machine is drawn in this window.
use super::changes_panel::{ChangesPanel, Load, Source};
use super::*;
use fibo_core::delivery::Settled;
use fibo_core::protocol::revert::{Action, Report, Target, review_id};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::time::Instant;

mod controls;
mod reviewed;
use reviewed::Reviews;

#[derive(Default)]
pub(super) struct Actions {
    pub generation: u64,
    scope: String,
    key: Option<String>,
    reviews: Reviews,
    proofs: Option<Vec<Option<String>>>,
    saving: bool,
    note: Option<String>,
    undo: Option<String>,
    dialog: Option<Dialog>,
}

enum Dialog {
    Busy,
    Error(String),
    Preview(Report),
    Results(Report),
}

impl Actions {
    pub fn take_git_proofs(&mut self, reply: std::io::Result<Reply>) -> std::io::Result<Reply> {
        self.proofs = None;
        match reply {
            Ok(Reply::GitReview { diff, proofs }) => {
                self.proofs = (proofs.len() == diff.files.len()).then_some(proofs);
                Ok(Reply::GitChanges(Some(diff)))
            }
            other => other,
        }
    }

    fn proof(&self, index: usize) -> Option<&String> {
        self.proofs.as_ref()?.get(index)?.as_ref()
    }

    pub fn seen(&self, index: usize) -> bool {
        self.reviews.at(index) == Some(true)
    }

    pub fn modal(&self) -> bool {
        self.dialog.is_some()
    }
}

/// Keep the most recent undo available when closing and reopening the panel,
/// including an empty Git view. No paths, file contents or tickets go to disk.
static UNDO: Mutex<VecDeque<(String, Instant, String)>> = Mutex::new(VecDeque::new());

fn remember(
    entries: &mut VecDeque<(String, Instant, String)>,
    scope: &str,
    action: &Action,
    result: &Settled,
    now: Instant,
) {
    let Settled::Confirmed(Reply::Revert(report)) = result else {
        return;
    };
    match action {
        Action::Undo(spent) => {
            entries.retain(|(known, _, id)| known != scope || id != spent);
        }
        Action::Confirm(_) => {
            if let Some(ticket) = &report.ticket {
                entries.retain(|(known, _, _)| known != scope);
                entries.push_front((scope.to_owned(), now, ticket.clone()));
                entries.truncate(32);
            }
        }
        Action::Preview(_) => {}
    }
}

fn last_undo(scope: &str) -> Option<String> {
    let entries = UNDO.lock().unwrap_or_else(|e| e.into_inner());
    entries
        .iter()
        .find(|(known, at, _)| known == scope && at.elapsed() < Duration::from_secs(15 * 60))
        .map(|(_, _, ticket)| ticket.clone())
}

impl ChangesPanel {
    /// A new file list invalidates every old row number and outstanding detail read.
    pub(super) fn begin_changes_read(&mut self) -> u64 {
        self.actions = Actions {
            generation: self.actions.generation.wrapping_add(1),
            dialog: self.actions.dialog.take(),
            scope: std::mem::take(&mut self.actions.scope),
            ..Default::default()
        };
        if let Source::Git(snapshot) = &mut self.source {
            *snapshot = None;
        }
        self.details.clear();
        self.recent.clear();
        self.filtered_by.clear();
        self.filter = None;
        self.watching.clear();
        self.actions.generation
    }

    pub(super) fn prepare_actions(&mut self, cx: &mut Context<Self>) {
        self.actions.scope.clear();
        if matches!(&self.source, Source::Turn(s) if s.is_empty()) {
            return;
        }
        let Ok((machine, key)) = self.workbench.read_with(cx, |w, _| {
            let machine = if w.host.attached() {
                w.host.machine().map(|(id, _)| id)
            } else {
                Some(String::new())
            };
            let key = match &self.source {
                Source::Turn(session) => w
                    .workspace
                    .content
                    .get(session)
                    .filter(|card| !card.partial_history && card.turn_start_source.is_some())
                    .and_then(|card| card.ended_turn())
                    .map(|(_, key)| key.to_owned())
                    .filter(|key| !key.is_empty()),
                Source::Git(_) => None,
            };
            (machine, key)
        }) else {
            return;
        };
        let Some(machine) = machine else {
            self.actions.note = Some(t!("无法确认这台电脑的身份，请重新连接").to_owned());
            return;
        };
        match &self.source {
            Source::Turn(session) => {
                let Some(changes) = self.changes() else {
                    return;
                };
                if changes.files.is_empty() {
                    return;
                }
                if changes.record_digest.is_none()
                    || key.is_none()
                    || changes
                        .files
                        .iter()
                        .any(|file| file.edits == 0 || file.lines.is_empty())
                {
                    self.actions.note = Some(t!("只有行数或记录不完整，无法还原这一轮").to_owned());
                    return;
                }
                self.actions.scope = review_id(&("turn", machine, session, &key, changes.log));
                self.actions.key = key;
            }
            Source::Git(Some(diff)) => {
                let scope = reviewed::Scope::new(&machine, diff);
                self.actions.scope = scope.id().to_owned();
                let generation = self.actions.generation;
                let files = diff.files.clone();
                let read = cx.background_spawn(async move { Reviews::load(&scope, &files) });
                cx.spawn(async move |this, cx| {
                    let reviews = read.await;
                    this.update(cx, |this, cx| {
                        if this.actions.generation != generation {
                            return;
                        }
                        match reviews {
                            Ok(reviews) => this.actions.reviews = reviews,
                            Err(e) => this.actions.note = Some(t!("读不到看过标记（{e}）", e)),
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            Source::Git(None) => return,
        }
        self.actions.undo = last_undo(&self.actions.scope);
    }

    fn toggle_seen(&mut self, cx: &mut Context<Self>) {
        if self.actions.saving {
            return;
        }
        let Some(change) = self.actions.reviews.change(self.selected) else {
            return;
        };
        let generation = self.actions.generation;
        self.actions.saving = true;
        let changed = cx.background_spawn(async move { change() });
        cx.spawn(async move |this, cx| {
            let result = changed.await;
            this.update(cx, |this, cx| {
                if this.actions.generation != generation {
                    return;
                }
                this.actions.saving = false;
                match result {
                    Ok(marks) => {
                        this.actions.reviews.saved(marks);
                        this.actions.note = None;
                    }
                    Err(e) => this.actions.note = Some(t!("无法保存看过标记（{e}）", e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn git_exclusion(&self) -> Option<&'static str> {
        let file = self.git_file(self.selected)?;
        if file.truncated {
            Some(t!("差异未显示完整，只能查看"))
        } else if !fibo_platform::fs::worktree::valid_path(&file.path) {
            Some(t!("无法核对文件名，只能查看"))
        } else if matches!(file.status.as_str(), "A" | "R") {
            Some(t!("已暂存或重命名，请在终端中处理"))
        } else if file.status == "M" && file.patch.is_empty() {
            Some(t!("没有可还原的文本差异，请在终端中处理"))
        } else if self.actions.proofs.is_none() {
            Some(t!("更新后台后才能还原文件"))
        } else if self.actions.proof(self.selected).is_none() {
            Some(t!("文件未通过完整核对，请在终端中处理"))
        } else {
            None
        }
    }

    fn preview(&self) -> Option<Target> {
        if self.actions.scope.is_empty() {
            return None;
        }
        match &self.source {
            Source::Git(snapshot) => {
                let diff = snapshot.as_ref()?;
                let file = diff.files.get(self.selected)?;
                if self.git_exclusion().is_some() {
                    return None;
                }
                Some(Target::Git {
                    terminal: self.terminal.clone(),
                    root: diff.cwd.clone(),
                    path: file.path.clone(),
                    review: self.actions.proof(self.selected)?.clone(),
                })
            }
            Source::Turn(session) => {
                let changes = self.changes()?;
                let shown: BTreeMap<_, _> =
                    changes.files.iter().map(|f| (&f.path, &f.lines)).collect();
                Some(Target::Turn {
                    session: session.clone(),
                    key: self.actions.key.clone()?,
                    log: changes.log,
                    record_digest: changes.record_digest?,
                    shown: review_id(&shown),
                })
            }
        }
    }

    fn submit(&mut self, action: Action, cx: &mut Context<Self>) {
        if matches!(self.actions.dialog, Some(Dialog::Busy)) {
            return;
        }
        let preview = matches!(action, Action::Preview(_));
        let scope = self.actions.scope.clone();
        let Ok(asked) = self
            .workbench
            .read_with(cx, |w, _| w.store.revert(action.clone()))
        else {
            return;
        };
        self.actions.dialog = Some(Dialog::Busy);
        let read = cx.background_spawn(asked);
        cx.spawn(async move |this, cx| {
            let delivery = read.await;
            remember(
                &mut UNDO.lock().unwrap_or_else(|e| e.into_inner()),
                &scope,
                &action,
                &delivery,
                Instant::now(),
            );
            let refresh = !preview && !matches!(delivery, Settled::Unknown { sent: false, .. });
            let result = match delivery {
                Settled::Confirmed(reply) => Ok(reply),
                error => Err(error.words().unwrap_or_default()),
            };
            this.update(cx, |this, cx| {
                let dialog = match result {
                    Ok(Reply::Revert(report)) if preview => Dialog::Preview(report),
                    Ok(Reply::Revert(report)) => Dialog::Results(report),
                    Err(e) if !e.contains("unknown variant") => Dialog::Error(e),
                    _ => Dialog::Error(t!("请更新这台电脑的后台后再试，仍可查看改动").to_owned()),
                };
                this.actions.dialog = Some(dialog);
                if refresh {
                    this.read_again(cx);
                } else if !preview {
                    this.actions.undo = last_undo(&scope);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn cancel_action(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.actions.dialog, Some(Dialog::Busy)) {
            self.actions.dialog = None;
            cx.notify();
        }
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub(in crate::workbench) fn visual_revert_state(
        &self,
        terminal: &str,
        cx: &gpui::App,
    ) -> serde_json::Value {
        use serde_json::json;
        let Some(slot) = self.layout.changes.get(terminal).filter(|s| s.open) else {
            return json!("closed");
        };
        let panel = slot.view.read(cx);
        if !matches!(panel.load, Load::Ready(_)) {
            return json!("reading");
        }
        match &panel.actions.dialog {
            Some(Dialog::Busy) => json!("busy"),
            Some(Dialog::Error(error)) => json!({"error":error}),
            Some(Dialog::Preview(report)) => {
                json!({"preview":report.files,"can_confirm":report.ticket.is_some()})
            }
            Some(Dialog::Results(report)) => {
                json!({"results":report.files,"can_undo":report.ticket.is_some()})
            }
            None if slot.key.is_none() => json!({
                "selected":panel.git_file(panel.selected).map(|f| &f.path),
                "reviewed":panel.actions.reviews.at(panel.selected),
            }),
            None => json!({"turn":panel.actions.key, "note":panel.actions.note}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_git_and_turn_replies_are_viewable_but_carry_no_write_proof() {
        let old = serde_json::json!({"GitChanges":{"cwd":"test","branch":"main","files":[{
            "path":"a","added":1,"removed":0,"status":"M","patch":"+added","truncated":false
        }],"added":1,"removed":0,"truncated":false,"checks":[]}});
        let mut actions = Actions {
            proofs: Some(vec![Some("previous".into())]),
            ..Default::default()
        };
        let shown = actions
            .take_git_proofs(Ok(serde_json::from_value(old.clone()).unwrap()))
            .unwrap();
        assert_eq!(
            (serde_json::to_value(shown).unwrap(), actions.proofs),
            (old, None)
        );
        let old = serde_json::json!({"log":4,"files":[]});
        let changes: fibo_core::turn_diff::TurnChanges =
            serde_json::from_value(old.clone()).unwrap();
        assert_eq!(
            (
                serde_json::to_value(&changes).unwrap(),
                changes.record_digest
            ),
            (old, None)
        );
    }

    #[test]
    fn only_a_confirmed_matching_undo_consumes_its_ticket() {
        let now = Instant::now();
        let entry = |id: &str| ("repo".to_owned(), now, id.to_owned());
        let other = ("elsewhere".to_owned(), now, "A".to_owned());
        let old = VecDeque::from([entry("A"), other.clone()]);
        let newer = VecDeque::from([entry("B"), other.clone()]);
        let mut receipts = old.clone();
        let undo_a = Action::Undo("A".to_owned());
        for sent in [false, true] {
            let unknown = Settled::Unknown {
                sent,
                error: std::io::ErrorKind::TimedOut.into(),
            };
            remember(&mut receipts, "repo", &undo_a, &unknown, now);
            assert_eq!(receipts, old);
        }
        let applied = |id: Option<&str>| {
            Settled::Confirmed(Reply::Revert(Report {
                ticket: id.map(str::to_owned),
                files: Vec::new(),
            }))
        };
        remember(
            &mut receipts,
            "repo",
            &Action::Confirm("preview".into()),
            &applied(Some("B")),
            now,
        );
        assert_eq!(receipts, newer);
        remember(&mut receipts, "repo", &undo_a, &applied(None), now);
        assert_eq!(receipts, newer);
        remember(
            &mut receipts,
            "repo",
            &Action::Undo("B".into()),
            &applied(None),
            now,
        );
        assert_eq!(receipts, VecDeque::from([other]));
    }
}
