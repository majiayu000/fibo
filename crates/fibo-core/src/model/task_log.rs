//! What a todo keeps beyond its words: when it was written down and closed, the
//! conversation it was noted in, and the progress Agents wrote back. Kept apart from
//! `Task` so the user's own words stay what the user wrote.
use super::*;

/// The longest note an Agent may write. Progress is a conclusion and a next step, not a
/// transcript; more is refused rather than cut, so nothing is silently lost.
pub const NOTE_LIMIT: usize = 1000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskLog {
    /// None for a todo written before this was kept.
    #[serde(default)]
    pub created: Option<u64>,
    /// When you completed or abandoned it; empty again when you reopen it.
    #[serde(default)]
    pub closed: Option<u64>,
    /// The conversation it was noted in. Where it came from, not who works on it: that
    /// conversation may be about something else, and closing this must not close it.
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub notes: Vec<TaskNote>,
    /// The day to look at it again, `YYYY-MM-DD` on this machine's calendar (`task_due`).
    /// Logs written before this have none; an older build rewriting a log drops it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskNote {
    pub at: u64,
    /// The conversation that wrote it, when it was written from one.
    pub session: Option<String>,
    pub text: String,
    /// The Agent says the todo is done and `text` is its evidence. Only a claim: the todo
    /// reads 等你确认 until you complete it or a later note takes the claim back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub done: bool,
}

/// The short form of a todo's id that commands print and take: its first eight characters,
/// or the whole id when another todo starts the same (the app's ids share a long prefix).
pub fn short_id<'a>(w: &Workspace, id: &'a str) -> &'a str {
    let Some(start) = id.get(..8) else {
        return id;
    };
    let shared = w
        .tasks
        .iter()
        .any(|t| t.id != id && t.id.starts_with(start));
    if shared { id } else { start }
}

impl Workspace {
    /// What an Agent is handed for a todo: its words, the progress so far, and how to
    /// write back. A later conversation starts from what the earlier ones found.
    /// `note` is the command that writes back, as the caller can reach it, and the id goes
    /// in whole: an Agent may run commands from a daemon, whose terminal is not this one.
    pub fn task_handoff(&self, task: &Task, note: &str) -> String {
        let mut parts = vec![task.prompt()];
        let notes: Vec<String> = self
            .task_logs
            .get(&task.id)
            .map(|log| log.notes.iter().map(|n| format!("- {}", n.text)).collect())
            .unwrap_or_default();
        if !notes.is_empty() {
            parts.push(t!("目前进展：\n{notes}", notes = notes.join("\n")));
        }
        parts.push(t!(
            "（这是 Fibo 待办。每做完一段就运行 {note} --task {id} \"做了什么、剩什么、要用户定什么\"，一两句就够。完成后加 --done，文字写证据，由用户确认。）",
            note,
            id = &task.id,
        ));
        parts.join("\n\n")
    }
    /// The first binding of a new conversation consumes this choice. An explicit
    /// cancellation or a closed override must not expose the tab's default.
    pub(super) fn next_task_id(&self, terminal: &str) -> Option<&str> {
        let id = match self.pending_tasks.get(terminal) {
            Some(task) => task.as_deref()?,
            None => self.terminal_tab(terminal)?.default_task.as_deref()?,
        };
        (!matches!(
            self.task_outcomes.get(id),
            Some(Outcome::Completed | Outcome::Abandoned)
        ))
        .then_some(id)
    }

    fn pane_task_id<'a>(
        &'a self,
        terminal: &str,
        session: Option<&'a AgentSession>,
    ) -> Option<&'a str> {
        match session {
            Some(s) => s.task.as_deref(),
            None => self.next_task_id(terminal),
        }
    }

    /// A pane may already have found the conversation it shows, including a
    /// historical one. Its own assignment, even an empty one, is final.
    pub fn pane_task(&self, terminal: &str, session: Option<&AgentSession>) -> Option<&Task> {
        let id = self.pane_task_id(terminal, session)?;
        self.tasks.iter().find(|t| t.id == id)
    }

    /// The current conversation's todo, or what a new conversation would take.
    pub fn terminal_task(&self, terminal: &str) -> Option<&Task> {
        self.pane_task(terminal, self.current_agent(terminal))
    }

    /// Prefer a running conversation to a candidate. Keep terminal order among equals.
    pub fn task_terminal(&self, task: &str) -> Option<&Terminal> {
        let current = self.current_agents();
        let mut candidate = None;
        for t in self
            .terminals
            .iter()
            .filter(|t| t.state == ProcessState::Running)
        {
            let session = current.get(t.id.as_str()).copied();
            if self.pane_task_id(&t.id, session) == Some(task) {
                if session.is_some() {
                    return Some(t);
                }
                candidate.get_or_insert(t);
            }
        }
        candidate
    }

    /// The open todos a conversation is tied to: the ones it works for or was noted in.
    /// What the window offers to complete with it when you mark it done; nothing guessed.
    pub fn session_todos(&self, session: &str, now: u64) -> Vec<&Task> {
        let works = (self.agent_sessions.iter())
            .find(|s| s.id == session)
            .and_then(|s| s.task.as_deref());
        (self.tasks.iter())
            .filter(|t| {
                works == Some(t.id.as_str())
                    || (self.task_logs.get(&t.id)).and_then(|l| l.source.as_deref())
                        == Some(session)
            })
            .filter(|t| !crate::status::task_state(self, t, now).closed())
            .collect()
    }
    pub(super) fn add_task_note(
        &mut self,
        task: String,
        session: Option<String>,
        text: String,
        done: bool,
    ) -> Result<(), String> {
        if !self.tasks.iter().any(|t| t.id == task) {
            return Err(t!("待办不存在").into());
        }
        if session
            .as_ref()
            .is_some_and(|id| !self.agent_sessions.iter().any(|s| &s.id == id))
        {
            return Err(t!("会话不存在").into());
        }
        let text = text.trim().to_owned();
        if text.is_empty() {
            return Err(t!("进展不能为空").into());
        }
        if text.chars().count() > NOTE_LIMIT {
            return Err(t!(
                "进展超过 {limit} 字，没有写入；只写结论和下一步",
                limit = NOTE_LIMIT,
            ));
        }
        self.task_logs
            .entry(task)
            .or_default()
            .notes
            .push(TaskNote {
                at: crate::time::now(),
                session,
                text,
                done,
            });
        Ok(())
    }
    pub(super) fn push_task(&mut self, task: Task) -> Result<(), String> {
        self.check_task(&task)?;
        if self.tasks.iter().any(|s| s.id == task.id) {
            return Err(t!("待办 ID 已存在").into());
        }
        self.stamp_task_created(&task.id);
        self.tasks.push(task);
        Ok(())
    }
    /// Adds a todo noted in a conversation, which is remembered as where it came from.
    pub(super) fn add_task_from(
        &mut self,
        task: Task,
        session: Option<String>,
    ) -> Result<(), String> {
        if session
            .as_ref()
            .is_some_and(|id| !self.agent_sessions.iter().any(|s| &s.id == id))
        {
            return Err(t!("会话不存在").into());
        }
        let id = task.id.clone();
        self.push_task(task)?;
        self.task_logs.entry(id).or_default().source = session;
        Ok(())
    }
    pub(super) fn stamp_task_created(&mut self, id: &str) {
        self.task_logs.entry(id.to_owned()).or_default().created = Some(crate::time::now());
    }
    pub(super) fn stamp_task_closed(&mut self, id: &str, outcome: &Outcome) {
        let closed =
            matches!(outcome, Outcome::Completed | Outcome::Abandoned).then(crate::time::now);
        self.task_logs.entry(id.to_owned()).or_default().closed = closed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> Workspace {
        let mut w = Workspace::default();
        w.spaces.push(Space {
            id: "s".into(),
            name: "空间".into(),
            cwd: "/tmp".into(),
        });
        w
    }
    fn task(id: &str) -> Task {
        Task {
            id: id.into(),
            space: "s".into(),
            title: "沙箱起不来".into(),
            description: "同时开 3 个就失败".into(),
            acceptance: vec![],
            agent: Agent::Claude,
        }
    }

    #[test]
    fn a_later_conversation_is_handed_what_the_earlier_ones_found() {
        let mut w = workspace();
        w.edit(Edit::AddTask(task("t1234567890"))).unwrap();
        let first = w.task_handoff(&w.tasks[0], "/app/mooring todo note --runtime /rt");
        assert!(first.starts_with("沙箱起不来\n\n同时开 3 个就失败"));
        assert!(!first.contains("目前进展"));
        assert!(
            first.contains("/app/mooring todo note --runtime /rt --task t1234567890 "),
            "the whole id and where the command is, not this terminal's PATH: {first}"
        );
        w.edit(Edit::AddTaskNote {
            task: "t1234567890".into(),
            session: None,
            text: "  查清了是容量不够  ".into(),
            done: false,
        })
        .unwrap();
        let next = w.task_handoff(&w.tasks[0], "fibo todo note");
        assert!(next.contains("目前进展：\n- 查清了是容量不够"), "{next}");
        assert_eq!(w.tasks[0].description, "同时开 3 个就失败", "原话不变");
    }

    #[test]
    fn a_short_id_is_only_short_when_it_names_one_todo() {
        let mut w = workspace();
        w.edit(Edit::AddTask(task("35883-1793-1"))).unwrap();
        w.edit(Edit::AddTask(task("35883-1793-2"))).unwrap();
        w.edit(Edit::AddTask(task("d545a741-aaaa"))).unwrap();
        assert_eq!(short_id(&w, "35883-1793-1"), "35883-1793-1");
        assert_eq!(short_id(&w, "d545a741-aaaa"), "d545a741");
    }

    #[test]
    fn a_note_too_long_or_empty_is_refused_whole() {
        let mut w = workspace();
        w.edit(Edit::AddTask(task("t"))).unwrap();
        for text in ["   ".to_owned(), "长".repeat(NOTE_LIMIT + 1)] {
            let refused = w.edit(Edit::AddTaskNote {
                task: "t".into(),
                session: None,
                text,
                done: false,
            });
            assert!(refused.is_err());
        }
        assert!(w.task_logs["t"].notes.is_empty());
        assert!(
            w.edit(Edit::AddTaskNote {
                task: "gone".into(),
                session: None,
                text: "x".into(),
                done: false,
            })
            .is_err()
        );
    }

    #[test]
    fn writing_down_and_closing_are_timed_and_reopening_clears_it() {
        let mut w = workspace();
        w.edit(Edit::AddTask(task("t"))).unwrap();
        assert!(w.task_logs["t"].created.is_some());
        assert_eq!(w.task_logs["t"].closed, None);
        let set = |w: &mut Workspace, outcome| {
            w.edit(Edit::SetTaskOutcome {
                id: "t".into(),
                outcome,
                seen: None,
            })
            .unwrap()
        };
        set(&mut w, Outcome::Completed);
        assert!(w.task_logs["t"].closed.is_some());
        set(&mut w, Outcome::Open);
        assert_eq!(w.task_logs["t"].closed, None);
        set(&mut w, Outcome::Abandoned);
        assert!(w.task_logs["t"].closed.is_some());
    }

    #[test]
    fn noting_a_todo_in_a_conversation_does_not_tie_that_conversation_to_it() {
        let mut w = crate::sample::every_state();
        let tasks = w.tasks.len();
        let mut noted = task("noted");
        noted.space = w.spaces[0].id.clone();
        assert!(
            w.edit(Edit::AddTaskFrom {
                task: noted.clone(),
                session: Some("gone".into()),
            })
            .is_err()
        );
        assert_eq!(w.tasks.len(), tasks, "refused whole");
        let session = w.agent_sessions[0].clone();
        w.edit(Edit::AddTaskFrom {
            task: noted,
            session: Some(session.id.clone()),
        })
        .unwrap();
        assert_eq!(w.task_logs["noted"].source, Some(session.id.clone()));
        let after = w
            .agent_sessions
            .iter()
            .find(|s| s.id == session.id)
            .unwrap();
        assert_eq!(
            after.task, session.task,
            "where it came from, not who works on it"
        );
    }

    #[test]
    fn an_agents_done_waits_for_you_and_a_later_note_takes_it_back() {
        use crate::status::{TaskState, task_state};
        let mut w = workspace();
        w.edit(Edit::AddTask(task("t"))).unwrap();
        let now = crate::time::now();
        let note = |w: &mut Workspace, text: &str, done| {
            w.edit(Edit::AddTaskNote {
                task: "t".into(),
                session: None,
                text: text.into(),
                done,
            })
            .unwrap()
        };
        assert_eq!(task_state(&w, &w.tasks[0], now), TaskState::NotStarted);
        note(&mut w, "查清了", false);
        assert_eq!(
            task_state(&w, &w.tasks[0], now),
            TaskState::Noted,
            "not 未开始"
        );
        note(&mut w, "PR #12 已合并", true);
        assert_eq!(task_state(&w, &w.tasks[0], now), TaskState::Claimed);
        assert!(!TaskState::Claimed.closed(), "only you close it");
        note(&mut w, "用户退回：还没做完", false);
        assert_eq!(task_state(&w, &w.tasks[0], now), TaskState::Noted);
    }

    #[test]
    fn a_note_an_older_build_wrote_is_not_a_claim() {
        let old: TaskNote = serde_json::from_str(r#"{"at":1,"session":null,"text":"x"}"#).unwrap();
        assert!(!old.done);
        assert!(!serde_json::to_string(&old).unwrap().contains("done"));
        let edit: Edit =
            serde_json::from_str(r#"{"AddTaskNote":{"task":"t","session":null,"text":"x"}}"#)
                .unwrap();
        assert!(matches!(edit, Edit::AddTaskNote { done: false, .. }));
    }

    #[test]
    fn a_todo_nothing_moved_on_is_idle_but_one_with_no_time_is_not() {
        use crate::status::{TODO_IDLE_DAYS, TaskState, task_state};
        let mut w = workspace();
        w.edit(Edit::AddTask(task("t"))).unwrap();
        let now = crate::time::now();
        let later = now + TODO_IDLE_DAYS * 86400 + 1;
        assert_eq!(task_state(&w, &w.tasks[0], later), TaskState::Idle);
        assert!(TaskState::Idle.folded() && !TaskState::Idle.closed());
        w.task_logs.get_mut("t").unwrap().created = None;
        assert_eq!(
            task_state(&w, &w.tasks[0], later),
            TaskState::NotStarted,
            "written before created was kept: unknown is not old"
        );
    }

    #[test]
    fn a_conversation_offers_the_todos_it_noted_or_works_for_and_no_other() {
        let mut w = crate::sample::every_state();
        let session = w.agent_sessions[0].id.clone();
        let space = w.spaces[0].id.clone();
        let now = crate::time::now();
        let before = w.session_todos(&session, now).len();
        for id in ["noted", "elsewhere", "closed"] {
            let mut t = task(id);
            t.space = space.clone();
            let from = (id != "elsewhere").then(|| session.clone());
            w.edit(Edit::AddTaskFrom {
                task: t,
                session: from,
            })
            .unwrap();
        }
        w.edit(Edit::SetTaskOutcome {
            id: "closed".into(),
            outcome: Outcome::Completed,
            seen: None,
        })
        .unwrap();
        let ids: Vec<&str> = (w.session_todos(&session, now).into_iter())
            .map(|t| t.id.as_str())
            .collect();
        assert!(ids.contains(&"noted"));
        assert!(!ids.contains(&"elsewhere"), "noted in another conversation");
        assert!(!ids.contains(&"closed"), "already closed");
        assert_eq!(ids.len(), before + 1);
    }
}
