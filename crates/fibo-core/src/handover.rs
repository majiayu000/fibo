//! 换人: another Agent, or a new conversation with the same one, takes over as 总管. What it is
//! told is written here, from what Fibo itself keeps and the old conversation's log, never by
//! the old one: at its usage limit it can write nothing. The user reads it before anything
//! starts (docs/decisions/2026-12-30-manager-handover.md).
use crate::model::{Agent, StepMark, Task, Workspace, short_id};
use crate::protocol::ChatMessage;
use crate::reason::fit;
use crate::redact::redact;
use crate::task_flow::{Flow, StepState, flow};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

/// Everything about 总管 as a position but starting the first one (`StartManager`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeskAsk {
    /// What `agent` would be told, as `Reply::Text`. Starts nothing. `from`: the terminal of
    /// 总管 as the window saw it, None when it is not running.
    Read {
        id: String,
        from: Option<String>,
        agent: Agent,
    },
    /// The user read `text` and wants `agent` to take over. One terminal id never starts twice.
    Start {
        id: String,
        from: Option<String>,
        agent: Agent,
        text: String,
        terminal: String,
    },
    /// The receipt of the one taking over, from its own terminal `by`: the todos it checked.
    Accept {
        id: String,
        tasks: Vec<String>,
        by: Option<String>,
    },
    /// The user: wait for its receipt some more.
    Wait { id: String },
    /// The user: it takes over without a good receipt.
    Force { id: String },
    /// The user: it does not take over.
    Cancel { id: String },
    /// 总管, from its terminal `by`: answer the question `session` asks for the user.
    AskAnswer {
        by: String,
        terminal: String,
        session: String,
        text: String,
    },
    /// The user's say on that answer.
    Answer { ask: String, send: bool },
}

/// How a report and a sheet begin: what the user said never does.
pub const FROM_FIBO: &str = not_ui!("<fibo ");
/// The user's words kept, the newest: what was settled long ago is in the steps by now.
pub const SAID: usize = 40;
/// Columns of one of them.
const EACH: usize = 600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The user wants another one.
    Asked,
    /// The old one is at its usage limit.
    Limit,
    /// The same Agent, a new conversation.
    Fresh,
}

/// What is not in the workspace.
pub struct Sheet<'a> {
    pub id: &'a str,
    pub from: Agent,
    pub to: Agent,
    /// The old one stays until the receipt; false when there is none running.
    pub holds: bool,
    pub why: Why,
    /// What the user told 总管, oldest first.
    pub said: Vec<String>,
    /// More of it is only in the log.
    pub more: bool,
    pub last: Option<String>,
    /// Some of the old conversation could not be read: what it says is missing here.
    pub unread: bool,
    pub log: Option<&'a str>,
}

/// A todo 总管 has in hand: begun and not finished, or noted by it and not yet split.
pub struct InHand<'a> {
    pub task: &'a Task,
    pub flow: Option<Flow<'a>>,
}

/// What a receipt has to name, the newest first.
pub fn in_hand(w: &Workspace, now: u64) -> Vec<InHand<'_>> {
    let noted_by_it = |task: &Task| {
        (w.task_logs.get(&task.id))
            .and_then(|log| log.source.as_ref())
            .and_then(|id| w.agent_sessions.iter().find(|s| s.id == *id))
            .is_some_and(|s| w.is_manager(s))
    };
    (crate::status::unfinished_todos(w, now).into_iter())
        .filter_map(|task| match flow(w, task, now) {
            Some(flow) => (!flow.finished()).then_some(InHand {
                task,
                flow: Some(flow),
            }),
            None => noted_by_it(task).then_some(InHand { task, flow: None }),
        })
        .collect()
}

/// Whether a message in 总管's log is the user's: reports and an earlier sheet are typed into
/// the same input.
pub fn users_words(message: &ChatMessage) -> bool {
    message.user && !message.text.trim_start().starts_with(FROM_FIBO)
}

impl Sheet<'_> {
    pub fn text(&self, w: &Workspace, now: u64) -> String {
        let hand = in_hand(w, now);
        let (from, to) = (self.from.name(), self.to.name());
        let mut out = format!("<fibo handover=\"{}\">\n", self.id);
        out.push_str(&match self.holds {
            true => t!(
                "你来接手当总管。这张交接单是 Fibo 写的，不是用户说的话。原来的总管还在位，你核对完、交了回执，它才退下。"
            )
            .to_owned(),
            false => t!(
                "你来接手当总管。这张交接单是 Fibo 写的，不是用户说的话。原来的总管已经不在了，现在就是你在位。"
            )
            .to_owned(),
        });
        let why = match self.why {
            Why::Asked => t!("用户要换"),
            Why::Limit => t!("它的额度用完了"),
            Why::Fresh => t!("用户要开新对话"),
        };
        let _ = write!(
            out,
            "\n\n{}",
            t!(
                "编号：{id}\n谁交给谁：{from} → {to}\n为什么换：{why}",
                id = self.id,
                from,
                to,
                why
            )
        );
        let mut part = |title: String, lines: Vec<String>| {
            if !lines.is_empty() {
                let _ = write!(out, "\n\n{title}\n{}", lines.join("\n"));
            }
        };
        part(
            t!("手上有 {n} 件：", n = hand.len()),
            hand.iter().map(|h| h.lines(w)).collect(),
        );
        let finished = (w.tasks.iter())
            .filter_map(|task| flow(w, task, now))
            .filter(|f| f.finished() && open(w, f.task, now))
            .map(|f| format!("- {}", named(w, f.task)));
        part(
            t!("步骤都做好了，等用户标记完成，不用管：").into(),
            finished.collect(),
        );
        let said = (self.said.iter()).map(|s| format!("- {}", fit(&redact(s.trim()), EACH)));
        part(
            match self.more {
                true => t!("用户说过的话，原话，从旧到新（更早的在原来的记录里）：").into(),
                false => t!("用户说过的话，原话，从旧到新：").into(),
            },
            said.collect(),
        );
        if self.unread {
            let ask = t!("用户说过的话可能不全。手上的事以上面为准，拿不准的先问用户。");
            part(t!("原来的对话有一部分读不出来：").into(), vec![ask.into()]);
        }
        part(
            t!("说了还没办的，或在等别人的：").into(),
            marks(w, &hand, |f, s| match &f.steps[s].at.mark {
                StepMark::Waits(text) => Some(text.clone()),
                _ => None,
            }),
        );
        let mut waits = marks(w, &hand, |f, s| {
            let step = &f.steps[s];
            match (&step.at.mark, step.state) {
                (StepMark::Asks(text), StepState::Asks) => Some(text.clone()),
                (_, StepState::Session(state)) if state.blocked() => {
                    let c = w.content.get(&step.session?.id)?;
                    let said = [c.waiting.trim(), c.error.trim()];
                    let said = said.into_iter().find(|s| !s.is_empty());
                    Some(said.map_or(state.label().to_owned(), |said| {
                        t!(
                            "{label}：{more}",
                            label = state.label(),
                            more = fit(said, EACH)
                        )
                    }))
                }
                _ => None,
            }
        });
        waits.extend(w.manager_answers().map(|ask| {
            t!(
                "- 要替用户回答「{question}」，回的话是「{text}」：Fibo 已经问了用户，等他准",
                question = fit(ask.question.trim(), EACH),
                text = fit(ask.text.trim(), EACH)
            )
        }));
        part(t!("在等用户的：").into(), waits);
        if let Some(last) = &self.last {
            let last = fit(&redact(last.trim()), EACH * 2);
            part(t!("原来的总管最后说的：").into(), vec![last]);
        }
        if let Some(log) = self.log {
            let log = t!(
                "{log}\n每行一条 JSON，可能很大，要查用户早先说过什么就搜关键词，别整份读。",
                log
            );
            part(t!("原来的完整记录：").into(), vec![log]);
        }
        let _ = write!(out, "\n\n{}\n</fibo>", self.orders(w, &hand));
        // Each message was already hidden whole above: cut first, a key loses its end.
        redact(&out).into_owned()
    }
    /// The three things every new one is told, whoever it is.
    fn orders(&self, w: &Workspace, hand: &[InHand<'_>]) -> String {
        let check =
            t!("先读规矩和 mine.md，再用 fibo step list、fibo list --json 把上面每一件核对一遍");
        let after = t!(
            "已经在做的不要重派，用户定过的不要再问；派出去的会话做完，汇报会自己送到你这里，不要用 fibo wait 干等。核对完用三五句话告诉用户：手上几件、各到哪、要他做什么。"
        );
        if !self.holds {
            return t!("按这个顺序来：\n1. {check}。\n2. {after}", check, after);
        }
        let ids: Vec<_> = hand.iter().map(|h| short_id(w, &h.task.id)).collect();
        let receipt = match ids.is_empty() {
            true => format!("fibo handoff accept {}", self.id),
            false => format!("fibo handoff accept {} --tasks {}", self.id, ids.join(",")),
        };
        t!(
            "按这个顺序来：\n1. 现在只看不动：{check}。这时候派活、带话、改步骤，Fibo 都会拒绝。\n2. 核对完交回执，写上你核对过的每一件：{receipt}\n3. 它打印「你在位了」以后才开始做。{after}",
            check,
            receipt,
            after
        )
    }
}

fn open(w: &Workspace, task: &Task, now: u64) -> bool {
    (w.task_outcomes.get(&task.id)).is_none_or(|o| o.needs_review(now))
}
fn named(w: &Workspace, task: &Task) -> String {
    let id = short_id(w, &task.id);
    let title = redact(&task.title).into_owned();
    match w.spaces.iter().find(|s| s.id == task.space) {
        Some(space) => t!(
            "{title}（待办 {id}，空间「{space}」）",
            title,
            id,
            space = space.name
        ),
        None => t!("{title}（待办 {id}）", title, id),
    }
}
/// One line for each step `says` something about.
fn marks(
    w: &Workspace,
    hand: &[InHand<'_>],
    says: impl Fn(&Flow<'_>, usize) -> Option<String>,
) -> Vec<String> {
    let mut lines = vec![];
    for (task, flow) in hand.iter().filter_map(|h| Some((h.task, h.flow.as_ref()?))) {
        for (i, step) in flow.steps.iter().enumerate() {
            if let Some(text) = says(flow, i) {
                let id = short_id(w, &task.id);
                let text = redact(text.trim()).into_owned();
                lines.push(t!("- {id} / {step}：{text}", id, step = step.at.name, text));
            }
        }
    }
    lines
}

impl InHand<'_> {
    fn lines(&self, w: &Workspace) -> String {
        let mut out = format!("- {}", named(w, self.task));
        let Some(flow) = &self.flow else {
            let _ = write!(out, "\n  - {}", t!("还没分步，也没派出去"));
            return out;
        };
        for step in &flow.steps {
            let state = step.state.label();
            let stands = match (&step.at.mark, step.state) {
                (StepMark::Done { said, left }, StepState::Done) => {
                    // It goes on after these words: 「不打折。；没做到」 read as a slip.
                    let said = redact(said.trim().trim_end_matches(['。', '.']));
                    match left {
                        Some(left) => t!(
                            "{state}，{said}；没做到：{left}",
                            state,
                            said,
                            left = redact(left.trim())
                        ),
                        None => t!("{state}，{said}", state, said),
                    }
                }
                _ => state.to_owned(),
            };
            let stands = t!("{label}：{more}", label = step.at.name, more = stands);
            let _ = write!(out, "\n  - {stands}");
            if let Some(who) = step.who(w) {
                let (agent, who) = (agent_name(step.agent()), redact(&who));
                let runs = step.session.filter(|s| s.current);
                out.push_str(&match runs.and_then(|s| s.terminal.as_ref()) {
                    Some(terminal) => t!(
                        "（{agent}「{who}」，终端 {terminal}）",
                        agent,
                        who,
                        terminal
                    ),
                    None => t!("（{agent}「{who}」）", agent, who),
                });
            }
        }
        out
    }
}
fn agent_name(agent: Option<Agent>) -> &'static str {
    agent.map_or("", |a| a.name())
}

#[cfg(test)]
#[path = "handover_tests.rs"]
mod tests;
