//! 逐个验收: the finished turns in 要你处理, one at a time on 逐个清理's page.
//!
//! Only 等你验收 goes in. Enter closes the terminal, so a question (等你回答), a failure
//! (出错了), a wakeup (等后台) or a turn that left a server running stays out: one key must
//! not skip an answer or end a server. A session that leaves 等你验收 while queued stays in the queue, can only be
//! opened or skipped, and is never marked.
use super::board::Column;
use super::*;
/// What 逐个验收 may mark and queue.
pub(super) fn reviewable(status: Status, left_behind: bool) -> bool {
    status == Status::Review && !left_behind
}

/// The terminal to close once the mark is in: the session's live one, unless closing it
/// would break into a turn or leave a question unanswered.
pub(super) fn terminal_to_close(session: Option<&str>, interrupted: bool) -> Option<String> {
    session.filter(|_| !interrupted).map(str::to_owned)
}

impl Workbench {
    /// What 逐个验收 may mark and queue, of this workspace's sessions.
    pub(super) fn session_reviewable(&self, s: &AgentSession) -> bool {
        reviewable(
            status_of(&self.workspace, s),
            fibo_core::status::left_behind(&self.workspace, s).is_some(),
        )
    }
    pub(super) fn start_review(&mut self, at: u64, cx: &mut Context<Self>) {
        let queue: Vec<String> = (self.column_sessions(Column::Needs, at).into_iter())
            .filter(|s| self.session_reviewable(s))
            .map(|s| s.id.clone())
            .collect();
        // 接着验收: what was left when 继续 opened one comes first, in its order, as far
        // as it is still to check; the rest of 要你处理 after it.
        let rest = std::mem::take(&mut self.overview.review_rest);
        self.start_cleanup(resumed(rest, queue), cx);
        self.overview.cleanup_review = true;
    }
    /// Opening a session leaves the queue, by its 继续 or from outside it (a sidebar row,
    /// ⌘J, 回到刚才), whose page would cover the session again each frame (#614). See
    /// `leave_queue`.
    pub(super) fn leave_for_one(&mut self) {
        let o = &mut self.overview;
        leave_queue(
            &mut o.cleanup,
            o.cleanup_index,
            o.cleanup_review,
            &mut o.review_rest,
        );
    }
    /// A form opened from the queue took the keyboard and left 鸟瞰: however it closed
    /// (saved, 取消, Esc), the queue's page and its keys come back.
    pub(super) fn return_to_queue(&mut self, cx: &mut Context<Self>) {
        if !self.overview.cleanup.is_empty() && self.tasks.form.is_none() && !self.nav.overview {
            self.nav.overview = true;
            self.nav.pending_focus = true;
            self.sync_panes(cx);
        }
    }
    /// The state that keeps this queued session from being marked here, if any.
    pub(super) fn review_blocked(&self, s: &AgentSession) -> Option<Status> {
        (self.overview.cleanup_review && !self.session_reviewable(s))
            .then(|| status_of(&self.workspace, s))
    }
    /// Recorded facts for the one turn on display. The review decision stays with the user.
    pub(super) fn review_evidence(&self, s: &AgentSession, cx: &Context<Self>) -> gpui::Div {
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(T::S8))
            .border_t(px(T::BORDER_WIDTH))
            .border_color(T::color(T::chip()))
            .pt(px(T::S12));
        let content = self.workspace.content.get(&s.id);
        let task = s
            .task
            .as_ref()
            .and_then(|id| self.workspace.tasks.iter().find(|t| &t.id == id));
        if let Some(task) = task.filter(|t| !t.acceptance.is_empty()) {
            section = section.child(label(t!(
                "验收条件有凭据 {proven}/{total}",
                proven = task.proven(),
                total = task.acceptance.len()
            )));
        }
        let mut tests = content.into_iter().flat_map(|c| c.turn_tests()).peekable();
        if tests.peek().is_none() {
            section = section.child(label(t!("本轮未记录测试")));
        } else {
            for e in tests {
                let result = match e.exit_code {
                    Some(0) => t!("退出码 0").to_owned(),
                    Some(code) => t!("失败（退出码 {code}）", code),
                    None => t!("未记录退出码").to_owned(),
                };
                section = section.child(
                    label(format!(
                        "{} · {}",
                        result,
                        fibo_core::content::short(&e.summary, 160),
                    ))
                    .when(e.exit_code.is_some_and(|code| code != 0), |d| {
                        d.text_color(Tone::Danger.ink())
                    }),
                );
            }
        }
        if let Some(c) = content.filter(|c| !c.subagents.is_empty()) {
            let live = live_terminal(&self.workspace, s).is_some();
            let session = s.clone();
            let open = std::rc::Rc::new(
                move |this: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>| {
                    this.open_session(&session, window, cx);
                },
            );
            section = section.child(self.subagent_tree(&s.id, open, &c.subagents, live, cx));
        }
        let terminal = live_terminal(&self.workspace, s)
            .filter(|t| self.workspace.terminal_tab(&t.id).is_some());
        let mut links = div().flex().flex_wrap().gap(px(T::S8));
        if let Some((terminal, files)) = terminal
            .zip(content.map(|c| c.turn_file_count()))
            .filter(|(_, n)| *n > 0)
        {
            let (terminal, session) = (terminal.id.clone(), s.id.clone());
            links = links.child(super::overview::quiet(
                button("review-changes", t!("看本轮改动 · {files} 个文件", files)).on_click(
                    cx.listener(move |this, _, window, cx| {
                        let Some(current) = this
                            .pane_session(&terminal)
                            .filter(|s| s.id == session)
                            .cloned()
                        else {
                            return;
                        };
                        if this.session_reviewable(&current)
                            && this.focus_terminal(&terminal, window, cx)
                            && !this.changes_shown(&terminal)
                        {
                            this.toggle_changes(&terminal, &current, window, cx);
                        }
                    }),
                ),
            ));
        }
        let log = std::path::PathBuf::from(&s.transcript);
        if log.is_absolute() {
            links = links.child(super::overview::quiet(
                button("review-log", t!("看原文 ↗")).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Err(e) = fibo_platform::desktop::open_as_text(&log) {
                            this.error = Some(t!("无法打开会话原文：{e}", e));
                            cx.notify();
                        }
                    },
                )),
            ));
        }
        section.child(links)
    }

    /// 完成 on the queue's page. In 逐个验收 the terminal closes after the host accepts the
    /// mark, as it refuses one made on a turn the window had not seen start yet.
    pub(super) fn complete_queued(&mut self, id: String, cx: &mut Context<Self>) {
        if self.overview.cleanup_review {
            self.overview.review_closing = Some(id.clone());
        }
        self.edit(
            Edit::SetOutcome {
                seen: None,
                id,
                outcome: Outcome::Completed,
            },
            cx,
        );
    }
    /// Runs on each new snapshot: closes the terminal of the session whose mark just landed.
    pub(super) fn close_reviewed(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.overview.review_closing.clone() else {
            return;
        };
        let Some(s) = (self.workspace.agent_sessions.iter()).find(|s| s.id == id) else {
            self.overview.review_closing = None;
            return;
        };
        if s.outcome != Outcome::Completed {
            return;
        }
        let live = live_terminal(&self.workspace, s).map(|t| t.id.clone());
        self.overview.review_closing = None;
        let interrupted = live
            .as_ref()
            .is_some_and(|t| interrupts(&self.running_agents(&Closing::Pane(t.clone()))));
        if let Some(terminal) = terminal_to_close(live.as_deref(), interrupted) {
            self.close_now(Closing::Pane(terminal), cx);
        }
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    /// For review_queue_evidence: what the table of states checks after each key.
    /// `open:<title>` and `enter:<title>` reach a session from outside the queue, as a
    /// sidebar row and ⌘J do.
    pub fn visual_review(
        &mut self,
        step: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let (step, title) = step.split_once(':').unwrap_or((step, ""));
        match step {
            "board" => self.show_overview(cx),
            "start" => self.start_review(now(), cx),
            "skip" => self.overview.cleanup_index += 1,
            "defersave" => {
                if let Some(form) = &self.tasks.form {
                    form.fields[0].update(cx, |f, _| f.set_text(not_ui!("等周一再看")));
                }
                self.save_form(false, cx);
            }
            "open" | "enter" => {
                let s = (self.workspace.agent_sessions.iter())
                    .find(|s| self.workspace.session_title(s) == title)
                    .cloned()
                    .expect("a session of that title");
                if step == "open" {
                    self.open_session(&s, window, cx);
                } else {
                    self.enter_card(&s, window, cx);
                }
            }
            "" => (),
            _ => panic!("unknown step {step}"),
        }
        cx.notify();
        let at = now();
        let session = |id: &String| (self.workspace.agent_sessions.iter()).find(|s| &s.id == id);
        let current = (self.overview.cleanup.get(self.overview.cleanup_index)).and_then(session);
        let here = self.overview.here.as_ref().and_then(session);
        let needs = self.column_sessions(Column::Needs, at);
        // `tab`: its terminal's tab is the window's tab.
        let row = |s: &AgentSession| {
            let live = live_terminal(&self.workspace, s);
            let tab = live.and_then(|t| self.workspace.terminal_tab(&t.id));
            format!(
                "{}|{:?}|{}|live={}|tab={}",
                self.workspace.session_title(s),
                s.outcome,
                status_of(&self.workspace, s).key(),
                live.is_some(),
                tab.is_some_and(|t| self.nav.tab.as_ref() == Some(&t.id))
            )
        };
        let sessions: Vec<String> = (self.workspace.agent_sessions.iter()).map(row).collect();
        format!(
            "overview={} queue={} index={} review={} rest={} current={:?} here={:?} blocked={:?} defer_form={} button={} changes={} sessions={sessions:?}",
            self.nav.overview,
            self.overview.cleanup.len(),
            self.overview.cleanup_index,
            self.overview.cleanup_review,
            self.overview.review_rest.len(),
            current.map(|s| self.workspace.session_title(s)),
            here.map(|s| self.workspace.session_title(s)),
            current
                .and_then(|s| self.review_blocked(s))
                .map(Status::key),
            self.tasks.form.is_some(),
            needs.iter().any(|s| self.session_reviewable(s)),
            self.nav
                .focused
                .as_ref()
                .is_some_and(|id| self.changes_shown(id)),
        )
    }
    /// The transcript of the queue's current session, to start a turn in it from outside.
    pub fn visual_review_log(&self) -> Option<String> {
        let id = self.overview.cleanup.get(self.overview.cleanup_index)?;
        (self.workspace.agent_sessions.iter())
            .find(|s| &s.id == id)
            .map(|s| s.transcript.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_finished_turn_can_be_marked_with_one_key() {
        for status in Status::ALL {
            assert_eq!(
                reviewable(status, false),
                status == Status::Review,
                "{status:?}"
            );
            assert!(
                !reviewable(status, true),
                "enter would end a server: {status:?}"
            );
        }
    }
    #[test]
    fn a_terminal_with_a_live_agent_stays_open() {
        assert_eq!(terminal_to_close(Some("t"), false).as_deref(), Some("t"));
        assert_eq!(terminal_to_close(Some("t"), true), None);
        assert_eq!(terminal_to_close(None, false), None);
    }
}

/// Opening one session out of the queue empties it. In 逐个验收 the one in hand and what
/// came after it are kept as `rest`, so coming back does not start over (#514). With no
/// queue there is nothing to leave: 继续 leaves first and then opens the session, whose own
/// leaving must not wipe that `rest` (#614).
fn leave_queue(queue: &mut Vec<String>, at: usize, review: bool, rest: &mut Vec<String>) {
    if queue.is_empty() {
        return;
    }
    if review {
        *rest = left_from(queue, at);
    }
    queue.clear();
}

/// The session in hand and what comes after it: what 接着验收 comes back to.
fn left_from(queue: &[String], at: usize) -> Vec<String> {
    queue[at.min(queue.len())..].to_vec()
}

/// The queue 接着验收 starts: what was left, as far as it is still to check, then the rest.
fn resumed(rest: Vec<String>, queue: Vec<String>) -> Vec<String> {
    let mut ordered: Vec<String> = rest.into_iter().filter(|id| queue.contains(id)).collect();
    let later: Vec<String> = queue
        .into_iter()
        .filter(|id| !ordered.contains(id))
        .collect();
    ordered.extend(later);
    ordered
}

#[cfg(test)]
mod resume_tests {
    use super::{leave_queue, left_from, resumed};
    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn coming_back_picks_up_where_continue_left() {
        // Left at c (a, b already looked at); c was marked done meanwhile, e is new.
        let order = resumed(ids(&["c", "d"]), ids(&["a", "b", "d", "e"]));
        assert_eq!(order, ids(&["d", "a", "b", "e"]));
        assert_eq!(resumed(vec![], ids(&["a"])), ids(&["a"]));
    }
    #[test]
    fn continue_keeps_the_one_in_hand_and_after() {
        let queue = ids(&["a", "b", "c", "d"]);
        assert_eq!(left_from(&queue, 2), ids(&["c", "d"]));
        // Past the end (all looked at): nothing to come back to.
        assert_eq!(left_from(&queue, 4), Vec::<String>::new());
        assert_eq!(left_from(&queue, 9), Vec::<String>::new());
    }
    #[test]
    fn continue_parks_review_then_empties_the_queue() {
        // 逐个验收 at c: 继续 keeps c and d for 接着验收 and leaves the queue (#514).
        let mut queue = ids(&["a", "b", "c", "d"]);
        let mut rest = Vec::new();
        leave_queue(&mut queue, 2, true, &mut rest);
        assert_eq!(rest, ids(&["c", "d"]));
        assert!(queue.is_empty());
        // 逐个清理 is not 逐个验收: nothing is kept, an earlier 接着验收 stays as it was.
        let mut queue = ids(&["a", "b"]);
        let mut rest = ids(&["x"]);
        leave_queue(&mut queue, 1, false, &mut rest);
        assert_eq!(rest, ids(&["x"]));
        assert!(queue.is_empty());
    }
    #[test]
    fn opening_the_session_after_continue_keeps_what_continue_kept() {
        // 继续 leaves the queue, then opens the session, which leaves it again (#614): the
        // second finds no queue and keeps what 接着验收 comes back to.
        let mut queue = ids(&["a", "b", "c", "d"]);
        let mut rest = Vec::new();
        leave_queue(&mut queue, 2, true, &mut rest);
        leave_queue(&mut queue, 2, true, &mut rest);
        assert_eq!(rest, ids(&["c", "d"]));
        assert!(queue.is_empty());
    }
}
