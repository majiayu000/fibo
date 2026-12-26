//! The editor form: todo and defer.
use super::*;
use crate::ui::field::FieldEvent;

mod card;
mod criteria;
mod preview;

#[derive(Clone, Copy)]
pub(super) enum FormKind {
    Task,
    Defer,
    TaskDefer,
    Cleanup,
}

/// The user decided on the item visible when opening the form. Saving the
/// draft after a refresh must not adopt a new turn, outcome or host instance.
pub(super) enum DeferTarget {
    Session {
        id: String,
        seen: SeenSession,
        version: String,
    },
    Task {
        id: String,
        seen: Outcome,
        version: String,
    },
    Cleanup {
        id: String,
        seen: SeenSession,
    },
}

impl DeferTarget {
    fn capture(w: &Workbench, kind: FormKind) -> Option<Self> {
        let ws = &w.workspace;
        match kind {
            FormKind::Task => None,
            FormKind::TaskDefer => {
                let id = w.nav.task_detail.as_ref()?;
                Some(Self::Task {
                    id: id.clone(),
                    seen: ws.task_outcomes.get(id).cloned().unwrap_or_default(),
                    version: ws.task_outcome_version(id)?,
                })
            }
            FormKind::Defer | FormKind::Cleanup => {
                let id = w.overview.here.as_ref()?;
                let session = ws.agent_sessions.iter().find(|s| &s.id == id)?;
                let seen = ws.seen_session(session);
                Some(if matches!(kind, FormKind::Cleanup) {
                    Self::Cleanup {
                        id: id.clone(),
                        seen,
                    }
                } else {
                    Self::Session {
                        id: id.clone(),
                        seen,
                        version: ws.session_outcome_version(id)?,
                    }
                })
            }
        }
    }

    fn decision(&self, outcome: Outcome) -> (Edit, Option<String>) {
        match self {
            Self::Session { id, seen, version } => (
                Edit::SetOutcome {
                    id: id.clone(),
                    seen: Some(seen.clone()),
                    outcome,
                },
                Some(version.clone()),
            ),
            Self::Task { id, seen, version } => (
                Edit::SetTaskOutcome {
                    id: id.clone(),
                    seen: Some(seen.clone()),
                    outcome,
                },
                Some(version.clone()),
            ),
            Self::Cleanup { id, seen } => (
                Edit::CleanupSession {
                    id: id.clone(),
                    seen: seen.clone(),
                    outcome,
                },
                None,
            ),
        }
    }
}

/// One acceptance criterion line in the todo form. `id` stays with the line while its
/// text is edited or moved, so evidence already attached to it is kept.
pub(super) struct CriterionRow {
    pub(super) id: String,
    pub(super) field: Entity<Field>,
    _events: [gpui::Subscription; 2],
}
/// A criterion line being dragged to a new place, drawn under the pointer by its text.
#[derive(Clone)]
pub(super) struct DraggedCriterion {
    index: usize,
    text: String,
}
impl gpui::Render for DraggedCriterion {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(px(T::CRITERION_ROW))
            .max_w(px(T::TODO_PREVIEW_WIDTH))
            .px(px(T::S12))
            .flex()
            .items_center()
            .rounded(px(T::CONTROL_RADIUS))
            .bg(T::color(T::raised()))
            .border(px(T::BORDER_WIDTH))
            .border_color(T::color(T::card_border()))
            .text_color(T::color(T::primary()))
            .opacity(0.9)
            .child(div().truncate().child(self.text.clone()))
    }
}
/// What stops the todo form: a missing title blocks both saves, a space whose directory
/// is gone blocks 「保存并开始」, and an Agent the login shell cannot find is said up front.
pub(super) struct FormChecks {
    pub(super) title_missing: bool,
    pub(super) dir_missing: bool,
    pub(super) agent_missing: bool,
}
/// A small segmented-control button: raised when chosen.
fn segment(id: impl Into<gpui::ElementId>, chosen: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(gpui::accesskit::Role::Button)
        .h(px(T::SEGMENT_HEIGHT))
        .px(px(T::S12))
        .flex()
        .items_center()
        .gap(px(T::S6))
        .rounded(px(T::SEGMENT_RADIUS))
        .text_size(px(T::SMALL))
        .cursor_pointer()
        .text_color(T::color(T::secondary()))
        .hover(|s| s.text_color(T::color(T::primary())))
        .when(chosen, |d| {
            d.bg(T::color(T::popover()))
                .text_color(T::color(T::primary()))
                .font_weight(gpui::FontWeight::MEDIUM)
                .shadow_sm()
        })
}
fn segments() -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .p(px(T::S2))
        .rounded(px(T::SEGMENT_TRACK_RADIUS))
        .bg(T::color(T::raised()))
}
/// A form label with an optional grey note after it and one at the right end.
fn form_label(text: &str, note: Option<&str>, right: Option<String>) -> gpui::Div {
    div()
        .flex()
        .items_baseline()
        .gap(px(T::S8))
        .text_size(px(T::SMALL))
        .text_color(T::color(T::secondary()))
        .child(text.to_owned())
        .when_some(note, |d, n| {
            d.child(
                div()
                    .text_size(px(T::META))
                    .text_color(T::color(T::muted()))
                    .child(n.to_owned()),
            )
        })
        .when_some(right, |d, r| {
            d.child(
                div()
                    .ml_auto()
                    .text_size(px(T::META))
                    .text_color(T::color(T::muted()))
                    .child(r),
            )
        })
}
fn hint(text: impl Into<gpui::SharedString>) -> gpui::Div {
    div()
        .text_size(px(T::META))
        .text_color(T::color(T::muted()))
        .child(text.into())
}
/// A primary or plain button that cannot be pressed now.
fn disabled(b: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    b.opacity(T::DISABLED_OPACITY).cursor_default()
}
pub(super) fn solid(b: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    b.bg(T::color(T::accent()))
        .text_color(T::color(T::on_accent()))
        .font_weight(gpui::FontWeight::SEMIBOLD)
}
pub(super) fn plain(b: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    b.bg(T::color(T::button()))
        .text_color(T::color(T::primary()))
}

/// Where Tab lands among `count` fields from `at` (none focused: the first, or the last
/// going back), wrapping around.
pub(super) fn tab_step(at: Option<usize>, count: usize, forward: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(match (at, forward) {
        (None, true) => 0,
        (None, false) => count - 1,
        (Some(i), true) => (i + 1) % count,
        (Some(i), false) => (i + count - 1) % count,
    })
}

impl Workbench {
    /// Moves the keyboard to the form's next (or previous) field: its own fields, then
    /// its acceptance criteria, in the order they are drawn.
    fn form_focus_step(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(form) = &self.tasks.form else {
            return false;
        };
        let handles: Vec<gpui::FocusHandle> = form
            .fields
            .iter()
            .chain(form.criteria.iter().map(|c| &c.field))
            .map(|f| f.read(cx).focus_handle(cx))
            .collect();
        let at = handles.iter().position(|h| h.is_focused(window));
        let Some(next) = tab_step(at, handles.len(), forward) else {
            return false;
        };
        window.focus(&handles[next], cx);
        cx.notify();
        true
    }
    pub(super) fn show_form(
        &mut self,
        kind: FormKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let defer = DeferTarget::capture(self, kind);
        if !matches!(kind, FormKind::Task) && defer.is_none() {
            self.error = Some(t!("这次看到的结局已变，请刷新后再操作").into());
            cx.notify();
            return;
        }
        self.cancel_pending_notice(cx);
        // Draw the form in the workbench that opened it, including from the window's sidebar.
        self.leave_host(cx);
        // A form owns the keyboard while the queue remains underneath it.
        self.go(Navigate::OpenForm, cx);
        let fields = match kind {
            FormKind::Defer | FormKind::TaskDefer | FormKind::Cleanup => vec![
                cx.new(|cx| Field::new(t!("为什么稍后再看（必填）"), "", cx)),
                cx.new(|cx| Field::new(t!("多少小时后再看（必填）"), "24", cx)),
            ],
            FormKind::Task => vec![
                cx.new(|cx| {
                    Field::new(t!("要做什么"), "", cx)
                        .compact()
                        .placeholder(t!("要做什么"))
                }),
                cx.new(|cx| Field::new(t!("说明（可选 · 原样交给 Agent）"), "", cx)),
            ],
        };
        // Typing draws the form, not the sidebar and tab strip (R1 in docs/performance).
        let watch = fields
            .iter()
            .map(|f| cx.observe(f, |this, _, cx| this.pane_changed(cx)))
            .collect();
        window.focus(&fields[0].focus_handle(cx), cx);
        self.tasks.form = Some(Form {
            defer,
            original: None,
            fields,
            agent: self.workspace.settings.default_agent,
            space: self.attended_or_first(self.nav.space.clone()),
            criteria: vec![],
            tried: false,
            sending: None,
            _watch: watch,
        });
        if matches!(kind, FormKind::Task) {
            self.probe_agents(cx);
        }
        cx.notify();
    }
    /// Asks the login shell once which Agent commands it has, in the background.
    pub(super) fn probe_agents(&mut self, cx: &mut Context<Self>) {
        if self.tasks.found.is_some() || self.tasks.probing {
            return;
        }
        let host = self.host.clone();
        let instance = self.store.instance().map(str::to_owned);
        if host.attached() && instance.is_none() {
            return;
        }
        self.tasks.probing = true;
        let asked = self.host.agent_revision();
        let expected = instance.clone();
        let socket = self.store.socket().to_owned();
        cx.spawn(async move |this, cx| {
            let answer = cx
                .background_spawn(async move {
                    if host.attached() {
                        host.ask_agent(
                            instance.as_deref().unwrap_or_default(),
                            &Request::AgentChoices,
                        )
                    } else {
                        rpc(&socket, &Request::AgentCommands)
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.host.attached() && expected.as_deref() != this.store.instance() {
                    this.tasks.probing = false;
                    this.probe_agents(cx);
                    return;
                }
                let (agents, found, error) = match answer {
                    Ok(Reply::AgentChoices { agents, found }) => (Some(agents), found, None),
                    Ok(Reply::AgentCommands(found)) if !this.host.attached() => (None, found, None),
                    Err(e) if this.host.attached() => (None, None, Some(e.to_string())),
                    _ => (None, None, None),
                };
                if this.tasks.probe_answered(
                    asked,
                    this.host.agent_revision(),
                    found.map(|names| names.into_iter().collect()),
                ) {
                    this.probe_agents(cx);
                } else if let Some(e) = error {
                    this.error = Some(e);
                } else if let Some(agents) = agents {
                    this.host.set_agents(agents);
                    if this.hosts.embedded {
                        cx.emit(hosts::HostEvent::AgentsChanged);
                    }
                    if let Some(view) = &this.settings {
                        view.update(cx, |_, cx| cx.notify());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// Puts a criterion line at `at` (clamped), focused when `focus`.
    pub(super) fn add_criterion(
        &mut self,
        at: usize,
        criterion: Option<&AcceptanceCriterion>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = criterion.map_or("", |c| c.description.as_str());
        let field = cx.new(|cx| {
            Field::new(t!("验收标准"), text, cx)
                .inline()
                .placeholder(t!("写一条完成时怎么核对…"))
        });
        // Enter on a written line opens the next one below it.
        let events = cx.subscribe_in(&field, window, |this, field, event, window, cx| {
            if let FieldEvent::Submit = event
                && let Some(form) = &this.tasks.form
                && let Some(i) = form.criteria.iter().position(|r| &r.field == field)
                && !field.read(cx).text.trim().is_empty()
            {
                this.add_criterion(i + 1, None, true, window, cx);
            }
        });
        let watch = cx.observe(&field, |this, _, cx| this.pane_changed(cx));
        if focus {
            window.focus(&field.focus_handle(cx), cx);
        }
        if let Some(form) = &mut self.tasks.form {
            let at = at.min(form.criteria.len());
            form.criteria.insert(
                at,
                CriterionRow {
                    id: criterion.map_or_else(id, |c| c.id.clone()),
                    field,
                    _events: [events, watch],
                },
            );
        }
        cx.notify();
    }
    /// Drops the dragged line right before line `before`, or last.
    fn move_criterion(&mut self, from: usize, before: usize, cx: &mut Context<Self>) {
        let Some(form) = &mut self.tasks.form else {
            return;
        };
        if from >= form.criteria.len() || before == from || before == from + 1 {
            return;
        }
        let row = form.criteria.remove(from);
        let to = if before > from { before - 1 } else { before };
        form.criteria.insert(to.min(form.criteria.len()), row);
        cx.notify();
    }
    /// The todo preview merges duplicate criteria along with the evidence shown now.
    pub(super) fn form_task(&self, form: &Form, cx: &gpui::App) -> Task {
        let mut task = Self::task_draft(form, cx);
        if let Some(current) = self.workspace.tasks.iter().find(|t| t.id == task.id) {
            for row in &mut task.acceptance {
                if let Some(source) = current.acceptance.iter().find(|c| c.id == row.id) {
                    row.evidence.clone_from(&source.evidence);
                }
            }
        }
        task.acceptance = merge_criteria(task.acceptance);
        task
    }

    fn task_draft(form: &Form, cx: &gpui::App) -> Task {
        let acceptance = form
            .criteria
            .iter()
            .map(|row| AcceptanceCriterion {
                id: row.id.clone(),
                description: row.field.read(cx).text.trim().to_owned(),
                evidence: vec![],
            })
            .collect();
        Task {
            id: form
                .original
                .as_ref()
                .map_or_else(String::new, |task| task.id.clone()),
            space: form.space.clone(),
            title: form.fields[0].read(cx).text.trim().to_owned(),
            description: form.fields[1].read(cx).text.clone(),
            acceptance,
            agent: form.agent,
        }
    }
    pub(super) fn form_checks(&self, form: &Form, cx: &gpui::App) -> FormChecks {
        FormChecks {
            title_missing: form.fields[0].read(cx).text.trim().is_empty(),
            dir_missing: self
                .workspace
                .spaces
                .iter()
                .find(|s| s.id == form.space)
                .is_some_and(|s| space_dir_missing(&self.host, s)),
            agent_missing: self.agent_missing(form.agent),
        }
    }
    pub(super) fn same_form(form: &Form, save: &task_save::Save, cx: &gpui::App) -> bool {
        if save.task().is_some() {
            save.same_draft(Self::task_draft(form, cx))
        } else {
            save.defer_fields.as_ref().is_some_and(|fields| {
                form.fields
                    .iter()
                    .zip(fields)
                    .all(|(f, old)| &f.read(cx).text == old)
            })
        }
    }

    /// Saves the open form; it closes on the host's receipt, and a second press while
    /// that is pending does nothing.
    pub(super) fn save_form(&mut self, start: bool, cx: &mut Context<Self>) {
        if let Some(form) = &self.tasks.form
            && let Some(save) = &form.sending
            && save.reuse(Self::same_form(form, save, cx))
        {
            let id = save.id.clone();
            self.retry_save(&id, cx);
            return;
        }
        let Some(mut form) = self.tasks.form.take() else {
            return;
        };
        let mut defer_fields = None;
        let (edit, version) = match &form.defer {
            Some(target) => {
                let values: Vec<String> = form
                    .fields
                    .iter()
                    .map(|f| f.read(cx).text.clone())
                    .collect();
                let hours = values[1]
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .filter(|h| *h > 0 && *h <= 24 * 365);
                if values[0].trim().is_empty() || hours.is_none() {
                    self.error = Some(t!("请写明为什么稍后再看，并填 1–8760 小时后再看").into());
                    self.tasks.form = Some(form);
                    return;
                }
                defer_fields = Some([values[0].clone(), values[1].clone()]);
                let outcome = Outcome::Deferred {
                    reason: values[0].clone(),
                    until: now() + hours.unwrap() * 3600,
                };
                target.decision(outcome)
            }
            None => {
                let checks = self.form_checks(&form, cx);
                if checks.title_missing || (start && checks.dir_missing) {
                    form.tried = true;
                    self.tasks.form = Some(form);
                    cx.notify();
                    return;
                }
                (
                    task_save::Save::task_edit(Self::task_draft(&form, cx), form.original.as_ref()),
                    None,
                )
            }
        };
        let mut save = self.submit_form_save(edit, version, start, cx);
        save.defer_fields = defer_fields;
        form.sending = Some(save);
        self.tasks.form = Some(form);
    }
    pub(super) fn form_panel(
        &self,
        form: &Form,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        if form.defer.is_some() {
            return self.defer_panel(form, cx);
        }
        let checks = self.form_checks(form, cx);
        let draft = self.form_task(form, cx);
        div()
            .id("editor-form")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(T::OVERVIEW_X))
            .py(px(T::S20))
            // ⌘⏎ from any field saves and starts, as the button says; Tab and ⇧Tab go
            // from field to field, as in any form, instead of only by the mouse.
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let k = &event.keystroke;
                if k.key == "enter" && k.modifiers.secondary() {
                    this.save_form(true, cx);
                    cx.stop_propagation();
                } else if k.key == "tab"
                    && !k.modifiers.secondary()
                    && !k.modifiers.alt
                    && this.form_focus_step(!k.modifiers.shift, window, cx)
                {
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .w(px(T::TODO_FORM_WIDTH))
                    .max_w_full()
                    .mx_auto()
                    .flex()
                    .items_start()
                    .gap(px(T::S16))
                    .child(self.form_card(form, &checks, window, cx))
                    .child(self.form_preview(form, &draft, cx)),
            )
    }
    fn defer_panel(&self, form: &Form, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        let mut panel = div()
            .id("editor-form")
            .m(px(T::S20))
            .p(px(T::S20))
            .w(px(T::FORM_WIDTH))
            .max_w_full()
            .overflow_y_scroll()
            .border(px(T::BORDER_WIDTH))
            .border_color(T::color(T::control()))
            .rounded(px(T::POPOVER_RADIUS))
            .bg(T::color(T::header()))
            .flex()
            .flex_col()
            .gap(px(T::S16))
            .child(div().text_size(px(T::FORM_TITLE)).child(t!("稍后再看")));
        for field in &form.fields {
            panel = panel.child(field.clone());
        }
        panel
            .child(
                div()
                    .flex()
                    .gap(px(T::S8))
                    .child(
                        button("save", t!("保存"))
                            .on_click(cx.listener(|this, _, _, cx| this.save_form(false, cx))),
                    )
                    .child(
                        button("cancel", t!("取消")).on_click(cx.listener(|this, _, _, cx| {
                            this.close_form(cx);
                            cx.notify();
                        })),
                    ),
            )
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" && !e.keystroke.modifiers.modified() {
                    this.close_form(cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
    }
    pub(super) fn edit_task_form(
        &mut self,
        task: &Task,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_form(FormKind::Task, window, cx);
        self.fill_task_form(task, window, cx);
        if let Some(form) = &mut self.tasks.form {
            form.original = Some(task.clone());
        }
    }
    /// Puts a todo's title, description, space, Agent and criteria into the open form.
    pub(super) fn fill_task_form(
        &mut self,
        task: &Task,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(f) = &mut self.tasks.form else {
            return;
        };
        f.space = task.space.clone();
        f.agent = task.agent;
        f.criteria.clear();
        for (field, value) in f
            .fields
            .clone()
            .iter()
            .zip([task.title.clone(), task.description.clone()])
        {
            field.update(cx, |f, cx| {
                f.set_text(&value);
                cx.notify();
            });
        }
        for (i, criterion) in task.acceptance.iter().enumerate() {
            self.add_criterion(i, Some(criterion), false, window, cx);
        }
    }
}

#[cfg(test)]
mod tab_tests {
    use super::tab_step;

    #[test]
    fn tab_goes_round_the_fields_both_ways() {
        assert_eq!(tab_step(None, 3, true), Some(0));
        assert_eq!(tab_step(None, 3, false), Some(2));
        assert_eq!(tab_step(Some(0), 3, true), Some(1));
        assert_eq!(tab_step(Some(2), 3, true), Some(0));
        assert_eq!(tab_step(Some(0), 3, false), Some(2));
        assert_eq!(tab_step(Some(1), 1, true), Some(0));
        assert_eq!(tab_step(None, 0, true), None);
    }
}
