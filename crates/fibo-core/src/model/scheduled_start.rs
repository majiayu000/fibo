//! 到期自动开工: a todo with a due day, ticked with an Agent and a folder, is started by the
//! host that morning the way 开始 starts it. A moment that passed while this machine was off
//! or asleep is asked about, never made up for (docs/decisions/2026-12-22-scheduled-sends.md).
use super::*;
use crate::status::{TaskState, task_state};

/// A due day has no hour of its own; this one, on the machine's clock, is when it starts.
pub const START_HOUR: i64 = 9;
/// Noticed later than this after its moment, it was missed and the user is asked.
pub const ON_TIME: u64 = 10 * 60;

/// What to start the todo with, picked when it was ticked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskStart {
    pub agent: Agent,
    pub cwd: String,
}

fn moment_words(at: u64) -> String {
    let t = fibo_platform::clock::local(at);
    format!("{:02}-{:02} {:02}:{:02}", t.month, t.day, t.hour, t.minute)
}

impl Scheduled {
    /// The terminal a start opens, the same however often this entry is acted on: the host
    /// never starts one terminal twice.
    pub fn start_terminal(&self) -> Option<String> {
        match &self.work {
            Work::Start { task, .. } => Some(format!("due-{task}-{}", self.armed)),
            Work::Continue { .. } => None,
        }
    }
    /// The Agent and folder of a todo's start.
    pub fn start_with(&self) -> Option<&TaskStart> {
        match &self.work {
            Work::Start { with, .. } => Some(with),
            Work::Continue { .. } => None,
        }
    }
    /// It waits for the user to say whether to start it after all.
    pub fn missed(&self) -> bool {
        matches!(
            self.step,
            Step::Waiting {
                hold: Some(Hold::Missed),
                ..
            }
        )
    }
    /// Both the calendar and the Agent label belong to the executing computer.
    pub fn start_words(
        &self,
        now: u64,
        host_time: Option<String>,
        name: impl FnOnce(Agent) -> String,
    ) -> Option<String> {
        let agent = self.start_with()?.agent;
        Some(match self.step {
            Step::Waiting {
                hold: Some(Hold::Missed),
                ..
            } => t!(
                "错过了 {when} 的开工，那时电脑没开着或在睡眠",
                when = host_time.unwrap_or_else(|| moment_words(self.due))
            ),
            Step::Waiting { .. } if self.due > now => {
                let when = host_time.unwrap_or_else(|| crate::time::upcoming(self.due, now));
                t!("{when} 用 {agent} 开工", when, agent = name(agent))
            }
            Step::Waiting { .. } | Step::Acting { .. } => t!("正在开工").into(),
            Step::Done { at } => t!("已自动开工 · {ago}", ago = crate::time::ago(at, now)),
            Step::Dropped { why, .. } => match why {
                Dropped::Begun => t!("没有自动开工：已经有会话做过或在做"),
                Dropped::NoFolder => t!("没有自动开工：选的目录不在了"),
                Dropped::Unsure => t!("不确定有没有开工成功，请看一眼标签"),
                Dropped::Failed | Dropped::Moved | Dropped::WentOn | Dropped::GaveUp => {
                    t!("没有自动开工：终端没启动起来")
                }
                Dropped::Settled => t!("没有自动开工：待办已收尾或先放下了"),
            }
            .into(),
        })
    }
}

impl Workspace {
    /// On the host, once per distinct calendar day. Eligibility is checked only for
    /// the todo being shown or saved, never for every todo in a snapshot.
    pub fn project_due_start_times(&mut self) {
        use std::collections::btree_map::Entry;
        self.due_start_times.clear();
        for day in self.task_logs.values().filter_map(|log| log.due.as_ref()) {
            if let Entry::Vacant(slot) = self.due_start_times.entry(day.clone())
                && let Some(at) = task_due::moment(day, START_HOUR)
            {
                slot.insert(at);
            }
        }
    }
    /// A window can cross the deadline without a new snapshot. An older host which
    /// has not supplied its deadline cannot safely be scheduled from another zone.
    pub fn shown_start_offer(&self, task: &str, now: u64) -> Option<u64> {
        let at = *self.due_start_times.get(self.task_due(task)?)?;
        self.start_offer_at(task, now, at)
    }
    /// The due date is already on that host's calendar. Never turn it into “today”
    /// or translate its 9:00 through the window's own time zone.
    pub fn remote_start_time(&self, task: &str, host: &str) -> Option<String> {
        let day = self.task_due(task)?;
        let time = format!("{START_HOUR:02}:00");
        Some(t!("{day} {time}（{host} 时间）", day, time, host))
    }
    /// When a todo would start by itself, for one that may be ticked: due on a day whose
    /// moment has not passed, and nobody on it yet. The host checks again on save.
    pub fn start_offer(&self, task: &str, now: u64) -> Option<u64> {
        let at = task_due::moment(self.task_due(task)?, START_HOUR)?;
        self.start_offer_at(task, now, at)
    }
    fn start_offer_at(&self, task: &str, now: u64, at: u64) -> Option<u64> {
        self.scheduled.as_ref()?;
        (at > now && self.start_refusal(task, now).is_none()).then_some(at)
    }
    pub(super) fn start_refusal(&self, task: &str, now: u64) -> Option<Dropped> {
        let Some(t) = self.tasks.iter().find(|t| t.id == task) else {
            return Some(Dropped::Settled);
        };
        if self.task_terminal(task).is_some() {
            return Some(Dropped::Begun);
        }
        match task_state(self, t, now) {
            TaskState::NotStarted | TaskState::Noted | TaskState::Idle => None,
            TaskState::Working | TaskState::Settled | TaskState::Claimed | TaskState::Proven => {
                Some(Dropped::Begun)
            }
            TaskState::Completed | TaskState::Deferred | TaskState::Abandoned => {
                Some(Dropped::Settled)
            }
        }
    }
    pub(super) fn start_when_due(
        &mut self,
        task: String,
        start: Option<TaskStart>,
        now: u64,
    ) -> Result<(), String> {
        let acting =
            (self.scheduled_for(&task)).is_some_and(|e| matches!(e.step, Step::Acting { .. }));
        if acting {
            return Err(t!("正在开工，来不及改了").into());
        }
        let Some(with) = start else {
            if let Some(all) = &mut self.scheduled {
                all.remove(&task);
            }
            return Ok(());
        };
        let due = (self.start_offer(&task, now)).ok_or(t!(
            "这条待办现在不能勾：没有到期日、时间已过，或已经有人在做"
        ))?;
        if !std::path::Path::new(&with.cwd).is_absolute() {
            return Err(t!("先选好在哪个目录开工").into());
        }
        let entry = Scheduled {
            work: Work::Start {
                task: task.clone(),
                with,
            },
            armed: now,
            due,
            step: Step::Waiting {
                hold: None,
                again: 0,
                tried: None,
            },
        };
        self.scheduled.get_or_insert_default().insert(task, entry);
        Ok(())
    }
    pub(super) fn start_missed_task(&mut self, task: &str, now: u64) -> Result<(), String> {
        let entry = (self.scheduled.as_mut())
            .and_then(|all| all.get_mut(task))
            .filter(|e| e.missed())
            .ok_or(t!("这条待办没有在等你定要不要开工"))?;
        entry.due = now;
        entry.step = Step::Waiting {
            hold: None,
            again: 0,
            tried: None,
        };
        Ok(())
    }
    /// The due day was changed: a start still waiting moves with it, and goes with it.
    pub(super) fn reschedule_start(&mut self, task: &str, now: u64) {
        let at = (self.task_due(task)).and_then(|due| task_due::moment(due, START_HOUR));
        let Some(all) = &mut self.scheduled else {
            return;
        };
        let Some(entry) = all.get_mut(task).filter(|e| e.waiting()) else {
            return;
        };
        match at {
            Some(at) if at == entry.due => {}
            Some(at) if at > now => {
                entry.due = at;
                entry.step = Step::Waiting {
                    hold: None,
                    again: 0,
                    tried: None,
                };
            }
            // No day any more, or one that is over: nothing left to wait for.
            _ => {
                all.remove(task);
            }
        }
    }
}

#[cfg(test)]
#[path = "scheduled_start_tests.rs"]
mod tests;
