//! What the host does later on its own, once a condition holds, because the user ticked it
//! for this one conversation (docs/decisions/2026-12-22-scheduled-sends.md). Nothing gets
//! here by default. The host's scheduler (`fibo-host` `host/scheduled`) acts on it; every
//! rule about when acting would be wrong is here, so the window says the same thing.
use super::*;
use crate::content::Turn;
use std::collections::BTreeMap;

/// Session (for `Work::Continue`) or todo (for `Work::Start`) -> what waits for it. None in `Workspace::scheduled`: a
/// host from before it, whose windows then offer none of this.
pub type Schedule = BTreeMap<String, Scheduled>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scheduled {
    pub work: Work,
    /// When the user ticked it.
    pub armed: u64,
    /// Not before this moment, Unix seconds.
    pub due: u64,
    pub step: Step,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Work {
    /// Say 继续 to the conversation whose `turn` its usage limit ended, in the terminal it
    /// ran in then.
    Continue {
        session: String,
        terminal: String,
        turn: String,
    },
    /// Start the todo as 开始 does, on its due day (`scheduled_start.rs`).
    Start { task: String, with: TaskStart },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Step {
    Waiting {
        /// Why it has not acted although it was due; None before that.
        hold: Option<Hold>,
        /// Not looked at again before this.
        again: u64,
        /// When it was first due and looked at. Counted from here, never from `due`: a
        /// computer asleep for three days has not tried for three days.
        tried: Option<u64>,
    },
    /// Written before the first byte is typed. Found after a crash, whether it arrived is
    /// unknown, and unknown is never sent again.
    Acting {
        at: u64,
    },
    Done {
        at: u64,
    },
    Dropped {
        at: u64,
        why: Dropped,
    },
}
/// Due, and waiting for one more thing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hold {
    /// Asked, and still used up; until then when the reading said.
    Spent(Option<u64>),
    /// The account's limits could not be read.
    Unread,
    /// The terminal shows an approval, a question or a menu.
    Prompt,
    /// Something is typed in the input box, or no input box can be made out.
    Draft,
    /// Another conversation on the same account went first.
    Queued,
    /// The Agent is doing something its log has not said yet, or something left running.
    Busy,
    /// Its moment passed while nothing could run here. Only the user's yes starts it now.
    Missed,
}
/// It will not act, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dropped {
    /// The conversation went on without it.
    WentOn,
    /// The terminal ended, or runs another conversation.
    Moved,
    /// The user marked it complete or gave it up.
    Settled,
    /// Still held back a day after it was first due.
    GaveUp,
    /// It was being typed when the host stopped, or the terminal did not confirm it.
    Unsure,
    /// The todo already has a conversation working on it, or one that finished it.
    Begun,
    /// The folder picked for it is gone.
    NoFolder,
    /// The terminal could not be started.
    Failed,
}

/// Past the moment the limit renews: the CLI drops its seconds, and clocks differ a little.
const MARGIN: u64 = 60;
/// How long a settled entry stays, to say on its card what came of it.
const KEPT: u64 = 7 * 86_400;

impl Scheduled {
    pub fn waiting(&self) -> bool {
        matches!(self.step, Step::Waiting { .. })
    }
    /// The conversation it is for; None for a todo.
    pub fn session(&self) -> Option<&str> {
        match &self.work {
            Work::Continue { session, .. } => Some(session),
            Work::Start { .. } => None,
        }
    }
    /// One line for the card: what will happen or what came of it.
    pub fn words(&self, now: u64) -> String {
        if let Some(words) = self.start_words(now, None, |a| a.name().to_owned()) {
            return words;
        }
        let when = |at| crate::time::upcoming(at, now);
        match self.step {
            Step::Waiting { hold: None, .. } if self.due > now => {
                t!("约 {when} 接着做", when = when(self.due))
            }
            Step::Waiting { hold: None, .. } => t!("正在确认额度").into(),
            Step::Waiting {
                hold: Some(Hold::Prompt),
                ..
            } if self.due > now => t!(
                "约 {when} 接着做；终端里有选择等你处理，不处理就发不了",
                when = when(self.due)
            ),
            Step::Waiting {
                hold: Some(Hold::Draft),
                ..
            } if self.due > now => t!(
                "约 {when} 接着做；终端输入框里有没发的字，不清空就发不了",
                when = when(self.due)
            ),
            Step::Waiting {
                hold: Some(hold), ..
            } => match hold {
                Hold::Spent(Some(until)) => {
                    t!("额度还没恢复，约 {when} 再看", when = when(until))
                }
                Hold::Spent(None) => t!("额度还没恢复，过几分钟再看").into(),
                Hold::Unread => t!("读不到额度，没有发，过几分钟再看").into(),
                Hold::Prompt => t!("终端里有选择等你处理，处理完才会发").into(),
                Hold::Draft => t!("终端输入框里有没发的字，清空后才会发").into(),
                Hold::Busy => t!("它还有事没做完，停下后才会发").into(),
                Hold::Missed => String::new(),
                Hold::Queued => t!("额度已恢复，排队等前一个发完").into(),
            },
            Step::Acting { .. } => t!("正在发「继续」").into(),
            Step::Done { at } => t!("已发「继续」· {ago}", ago = crate::time::ago(at, now)),
            Step::Dropped { why, .. } => match why {
                Dropped::WentOn => t!("没有自动发：这个对话已经继续过了"),
                Dropped::Moved => t!("没有自动发：原来的终端关了或换了对话"),
                Dropped::Settled => t!("没有自动发：你已经收尾了"),
                Dropped::GaveUp => t!("没有自动发：等了一天还是发不了"),
                Dropped::Unsure => t!("不确定「继续」有没有发到，请看一眼终端"),
                // Only a todo's.
                Dropped::Begun | Dropped::NoFolder | Dropped::Failed => "",
            }
            .into(),
        }
    }
}

impl Workspace {
    /// Whether the card offers to go on by itself, and from when: a live conversation whose
    /// turn its usage limit ended, on an Agent whose limits this machine can ask about.
    pub fn continue_offer(&self, session: &str) -> Option<u64> {
        self.scheduled.as_ref()?;
        let s = self.agent_sessions.iter().find(|s| s.id == session)?;
        let terminal = s.terminal.as_deref()?;
        if !s.runtime.spec().is_some_and(|a| a.asks_limits) || !self.runs_in(s, terminal) {
            return None;
        }
        self.current_turn(session)?;
        let at = crate::quota_limit::renews_at(self.content.get(session)?)?;
        Some(at + MARGIN)
    }
    /// The box and its line, for the window and the phone alike.
    pub fn continue_shown(
        &self,
        session: &str,
        now: u64,
    ) -> Option<fibo_core_types::ContinueAfter> {
        let entry = self.scheduled_for(session);
        let pending = entry.is_some_and(|e| e.waiting() || matches!(e.step, Step::Acting { .. }));
        let offer = self.continue_offer(session);
        let ticked = if pending {
            Some(true)
        } else {
            offer.map(|_| false)
        };
        let line = match (entry, offer) {
            (Some(e), _) => Some(e.words(now)),
            (None, Some(at)) if at > now => Some(t!(
                "额度预计 {when} 恢复",
                when = crate::time::upcoming(at, now)
            )),
            (None, Some(_)) => Some(t!("恢复时间已过，勾上后先确认额度再发").into()),
            (None, None) => None,
        };
        (ticked.is_some() || line.is_some())
            .then_some(fibo_core_types::ContinueAfter { ticked, line })
    }
    fn runs_in(&self, s: &AgentSession, terminal: &str) -> bool {
        s.current
            && s.terminal.as_deref() == Some(terminal)
            && (self.terminals.iter()).any(|t| t.id == terminal && t.state == ProcessState::Running)
    }
    /// What waits for `session`, while it is about the turn it is on.
    pub fn scheduled_for(&self, session: &str) -> Option<&Scheduled> {
        self.scheduled.as_ref()?.get(session)
    }
    /// Why `entry` must not act on what this workspace holds. Turn keys never come back, so
    /// an answer here is final. Ask the host's stored workspace, not a snapshot: what only
    /// the screen says for now is a `Hold`.
    pub fn scheduled_refusal(&self, entry: &Scheduled) -> Option<Dropped> {
        let (session, terminal, turn) = match &entry.work {
            Work::Continue {
                session,
                terminal,
                turn,
            } => (session, terminal, turn),
            Work::Start { task, .. } => return self.start_refusal(task, crate::time::now()),
        };
        let Some(s) = self.agent_sessions.iter().find(|s| &s.id == session) else {
            return Some(Dropped::Moved);
        };
        if matches!(s.outcome, Outcome::Completed | Outcome::Abandoned) {
            return Some(Dropped::Settled);
        }
        if !self.runs_in(s, terminal) {
            return Some(Dropped::Moved);
        }
        let stands = self.content.get(session).is_some_and(|c| {
            c.turn == Turn::Error && (&c.turn_key == turn || &c.turn_key_before_recovery == turn)
        });
        (!stands).then_some(Dropped::WentOn)
    }
    /// Ticked or unticked on the card showing `turn`.
    pub(super) fn continue_after_quota(
        &mut self,
        session: String,
        turn: &str,
        on: bool,
        now: u64,
    ) -> Result<(), String> {
        let acting =
            (self.scheduled_for(&session)).is_some_and(|e| matches!(e.step, Step::Acting { .. }));
        if acting {
            return Err(t!("正在发「继续」，来不及改了").into());
        }
        if !on {
            // A phone can still show the card of an earlier turn. The tick keeps the key it was
            // made with, which a card read after a recovery no longer has.
            let other = self.scheduled_for(&session).is_some_and(
                |e| !matches!(&e.work, Work::Continue { turn: kept, .. } if kept == turn),
            );
            if other && self.current_turn(&session) != Some(turn) {
                return Err(t!("这个对话已经是另一轮了，没有取消；看一眼现在的再定").into());
            }
            if let Some(all) = &mut self.scheduled {
                all.remove(&session);
            }
            return Ok(());
        }
        if self.current_turn(&session) != Some(turn) {
            return Err(t!("Agent 又开始了新的一轮，没有勾选；看完这一轮再定").into());
        }
        let due = (self.continue_offer(&session))
            .ok_or(t!("这个会话不是因为额度用完停下的，或者没写恢复时间"))?;
        let terminal = (self.agent_sessions.iter())
            .find(|s| s.id == session)
            .and_then(|s| s.terminal.clone())
            .unwrap_or_default();
        let entry = Scheduled {
            work: Work::Continue {
                session: session.clone(),
                terminal,
                turn: turn.into(),
            },
            armed: now,
            due,
            step: Step::Waiting {
                hold: None,
                again: 0,
                tried: None,
            },
        };
        self.scheduled
            .get_or_insert_default()
            .insert(session, entry);
        Ok(())
    }
    /// After the host that was typing it is gone: whether it arrived cannot be known.
    pub fn settle_interrupted_schedule(&mut self, now: u64) {
        let here = &self.terminals;
        for entry in self.scheduled.iter_mut().flat_map(|all| all.values_mut()) {
            if matches!(entry.step, Step::Acting { .. }) {
                // A start is stored with its terminal, so that one can be looked up.
                let started =
                    (entry.start_terminal()).is_some_and(|id| here.iter().any(|t| t.id == id));
                entry.step = if started {
                    Step::Done { at: now }
                } else {
                    Step::Dropped {
                        at: now,
                        why: Dropped::Unsure,
                    }
                };
            }
        }
    }
    /// Settled entries past their time, and those of conversations no longer listed.
    pub fn prune_schedule(&mut self, now: u64) {
        let listed: std::collections::HashSet<&str> =
            self.agent_sessions.iter().map(|s| s.id.as_str()).collect();
        let tasks: std::collections::HashSet<&str> =
            self.tasks.iter().map(|t| t.id.as_str()).collect();
        if let Some(all) = &mut self.scheduled {
            all.retain(|_, e| match e.step {
                Step::Done { at } | Step::Dropped { at, .. } => {
                    let there = match &e.work {
                        Work::Continue { session, .. } => listed.contains(session.as_str()),
                        Work::Start { task, .. } => tasks.contains(task.as_str()),
                    };
                    now.saturating_sub(at) < KEPT && there
                }
                _ => true,
            });
        }
    }
}

/// An entry this build cannot read (a newer host's kind of work) is left out, never a
/// failed refresh of the whole workspace.
pub(crate) fn read_schedule<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Schedule>, D::Error> {
    let all = Option::<BTreeMap<String, serde_json::Value>>::deserialize(d)?;
    Ok(all.map(|all| {
        (all.into_iter())
            .filter_map(|(id, e)| Some((id, serde_json::from_value(e).ok()?)))
            .collect()
    }))
}

#[cfg(test)]
#[path = "scheduled_tests.rs"]
mod tests;
