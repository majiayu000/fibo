//! 逐个验收: the finished turns in 要你处理, one at a time on 逐个清理's page.
//!
//! Only 等你验收 goes in. Enter closes the terminal, so a question (等你回答), a failure
//! (出错了), a wakeup (等后台) or a turn that left a server running stays out: one key must
//! not skip an answer or end a server. A session that leaves 等你验收 while queued stays in the queue, can only be
//! opened or skipped, and is never marked. Those whose reply ends in a question come first.
use super::board::Column;
use super::board::remote::RemoteCard;
use super::*;

/// A button keeps the host and the session ids seen together on this board.
struct HostReview {
    host: String,
    instance: String,
    label: String,
    queue: Vec<String>,
}

impl Workbench {
    /// What 逐个验收 may mark and queue, of this workspace's sessions.
    pub(super) fn session_reviewable(&self, s: &AgentSession) -> bool {
        fibo_core::status::can_complete_review(&self.workspace, s, now())
    }
    pub(super) fn review_label(&self) -> &'static str {
        if self.overview.review_rest.is_empty() {
            t!("逐个验收 →")
        } else {
            t!("接着验收 →")
        }
    }

    /// Cards arrive grouped by machine and already filtered by the window.
    /// Keep transcripts, Git changes and completion edits on their owner.
    fn host_reviews(&self, cards: &[RemoteCard], cx: &gpui::App) -> Vec<HostReview> {
        cards
            .chunk_by(|a, b| a.index == b.index)
            .filter_map(|group| {
                let first = &group[0];
                if !first.online {
                    return None;
                }
                let visible: HashSet<_> = group
                    .iter()
                    .filter(|r| r.column == Column::Needs)
                    .filter_map(RemoteCard::session)
                    .collect();
                if visible.is_empty() {
                    return None;
                }
                let host = self.machine_host(first.index)?;
                let view = self.machine_view_by_host(&host)?;
                let owner = view.read(cx);
                let mut sessions: Vec<_> = owner
                    .workspace
                    .agent_sessions
                    .iter()
                    .filter(|s| visible.contains(s.id.as_str()) && owner.session_reviewable(s))
                    .map(|s| &**s)
                    .collect();
                if sessions.is_empty() {
                    return None;
                }
                owner.sort_column(Column::Needs, &mut sessions);
                super::review_reply::asking_first(&owner.workspace, &mut sessions);
                Some(HostReview {
                    host,
                    instance: owner.store.workspace_instance()?.to_owned(),
                    label: format!("{} · {}", first.machine, owner.review_label()),
                    queue: sessions.into_iter().map(|s| s.id.clone()).collect(),
                })
            })
            .collect()
    }
    pub(super) fn remote_reviews(
        &self,
        cards: &[RemoteCard],
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        self.host_reviews(cards, cx)
            .into_iter()
            .map(|review| {
                button(format!("review-{}", review.host), review.label.clone())
                    .h(px(T::SEGMENT_HEIGHT))
                    .mb(px(T::S6))
                    .px(px(T::S8))
                    .max_w_full()
                    .truncate()
                    .text_color(T::color(T::link()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_host_review(&review, cx);
                    }))
                    .into_any_element()
            })
            .collect()
    }
    fn open_host_review(&mut self, review: &HostReview, cx: &mut Context<Self>) {
        let Some(view) = self.machine_view_by_host(&review.host) else {
            return;
        };
        let owner = view.read(cx);
        if owner.store.workspace_instance() != Some(&review.instance)
            || super::hosts::embedded_link(&owner.store) != crate::machines::Link::Online
        {
            return;
        }
        view.update(cx, |w, cx| w.start_review_queue(review.queue.clone(), cx));
        self.close_peek(cx);
        self.draw_over_board(review.host.clone(), cx);
        cx.notify();
    }

    pub(super) fn start_review(&mut self, at: u64, cx: &mut Context<Self>) {
        let mut sessions = self.column_sessions(Column::Needs, at);
        sessions.retain(|s| self.session_reviewable(s));
        super::review_reply::asking_first(&self.workspace, &mut sessions);
        let queue = sessions.iter().map(|s| s.id.clone()).collect();
        self.start_review_queue(queue, cx);
    }
    fn start_review_queue(&mut self, queue: Vec<String>, cx: &mut Context<Self>) {
        // 接着验收: what was left when 继续 opened one comes first, in its order, as far
        // as it is still to check; the rest of 要你处理 after it.
        let rest = std::mem::take(&mut self.overview.review_rest);
        self.start_cleanup(resumed(rest, queue), cx);
        self.overview.cleanup_review = true;
        // Fresh input counts for the replies: the host does not announce typing.
        self.request(Request::Workspace, cx);
    }
    /// Opening a session leaves the queue, by its 继续 or from outside it (a sidebar row,
    /// ⌘J, 回到刚才), whose page would cover the session again each frame (#614). See
    /// `leave_queue`.
    pub(super) fn leave_for_one(&mut self) {
        let o = &mut self.overview;
        o.review_output = None;
        o.review_changes = None;
        leave_queue(
            &mut o.cleanup,
            o.cleanup_index,
            o.cleanup_review,
            &mut o.review_rest,
        );
    }
    /// The state that keeps this queued session from being marked here, if any.
    pub(super) fn queue_blocked(&self, s: &AgentSession) -> Option<String> {
        let at = now();
        if self.overview.cleanup_review {
            if let Some(reason) = self.reply_unsettled(&s.id) {
                return Some(reason);
            }
            return fibo_core::status::review_refusal(&self.workspace, s, at);
        }
        (!fibo_core::status::can_cleanup_session(&self.workspace, s, at)).then(|| {
            t!(
                "它现在{label}，这里不能标记：打开看看或跳过",
                label = status_of(&self.workspace, s).label()
            )
        })
    }
    /// Capture the turn and its terminal from the card. During review the host makes
    /// the decision and takes the pane out as one edit.
    pub(super) fn queue_completion(&self, session: &AgentSession) -> Edit {
        let id = session.id.clone();
        let seen = self.workspace.seen_session(session);
        if self.overview.cleanup_review {
            Edit::AcceptReview {
                input: self.workspace.review_input(&id),
                version: self
                    .workspace
                    .session_outcome_version(&id)
                    .unwrap_or_default(),
                id,
                seen,
                run: live_terminal(&self.workspace, session)
                    .and_then(|t| self.workspace.agent_run(&t.id)),
            }
        } else {
            Edit::CleanupSession {
                id,
                seen,
                outcome: Outcome::Completed,
            }
        }
    }

    /// When the accepted snapshot removes the selected tab, keep the close navigation:
    /// the next surviving tab on the right, or one on the left.
    pub(super) fn follow_closed_tab(&mut self, next: &Workspace) {
        let Some(current) = self.nav.tab.as_deref() else {
            return;
        };
        let survives = |id: &str| next.tabs.iter().any(|tab| tab.id == id);
        if survives(current) {
            return;
        }
        let Some(at) = self.workspace.tabs.iter().position(|tab| tab.id == current) else {
            return;
        };
        let (left, right) = self.workspace.tabs.split_at(at);
        let tab = right[1..]
            .iter()
            .chain(left.iter().rev())
            .find(|tab| tab.space == self.nav.space && survives(&tab.id))
            .map(|tab| tab.id.clone());
        self.resuming.held = tab.clone().filter(|id| holds_lost(next, id));
        self.nav.tab = tab;
        self.nav.zoomed = None;
        self.nav.focused = None;
        self.nav.pending_focus = true;
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub fn visual_remote_review(&mut self, cx: &mut Context<Self>) -> bool {
        let cards = self.remote_cards(cx, |_| {});
        let Some(review) = self.host_reviews(&cards, cx).into_iter().next() else {
            return false;
        };
        self.open_host_review(&review, cx);
        self.hosted_view().is_some() && self.overview.cleanup.is_empty()
    }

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
            "back" => self.go(Navigate::BackToBoard, cx),
            "skip" => self.skip_cleanup(),
            "query" => self.set_query(title, cx),
            "workspace-update" => {
                let mut updated = self.workspace.clone();
                updated.revision += 1;
                self.apply_workspace(updated, cx);
            }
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
        let sessions: Vec<String> = (self.workspace.agent_sessions.iter())
            .map(|s| row(s))
            .collect();
        format!(
            "overview={} queue={} index={} review={} rest={} current={:?} here={:?} blocked={:?} defer_form={} review_changes={} button={} sessions={sessions:?}",
            self.nav.overview(),
            self.overview.cleanup.len(),
            self.overview.cleanup_index,
            self.overview.cleanup_review,
            self.overview.review_rest.len(),
            current.map(|s| self.workspace.session_title(s)),
            here.map(|s| self.workspace.session_title(s)),
            current
                .filter(|s| self.queue_blocked(s).is_some())
                .map(|s| status_of(&self.workspace, s).key()),
            self.tasks.form.is_some(),
            self.review_changes_view().is_some(),
            needs.iter().any(|s| self.session_reviewable(s)),
        )
    }
    /// The selected destinations and attached pane count for the native navigation walk.
    pub fn visual_review_destination(&self) -> (Option<String>, usize, Option<String>) {
        (
            self.nav.tab.clone(),
            self.layout.panes.len(),
            self.nav.task_detail.clone(),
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
