//! What happens to a sentence written on a review card, without the window: which turn it
//! belongs to, when it may go, and what is left of it after each outcome. The whole table is
//! in docs/decisions/2026-12-22-review-reply.md.
use super::super::requests::expired;
use super::super::*;
use fibo_core::delivery::Settled;
use fibo_core::protocol::{AgentControl, ControlTarget};
use std::time::SystemTime;

/// The turn a card showed, and how much had been typed in its terminal by then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Shown {
    terminal: String,
    target: ControlTarget,
    input: u64,
}
impl Shown {
    pub(super) fn of(w: &Workspace, s: &AgentSession) -> Option<Self> {
        Some(Self {
            terminal: live_terminal(w, s)?.id.clone(),
            target: ControlTarget {
                session: s.id.clone(),
                turn: w.current_turn(&s.id)?.to_owned(),
            },
            input: w.review_input(&s.id)?,
        })
    }
}

#[derive(Clone)]
pub(super) struct Sent {
    pub(super) text: String,
    pub(super) request: Request,
    since: SystemTime,
    /// This is 再确认一次. That it never connected says nothing about the first try.
    again: bool,
}

#[derive(Default)]
pub(super) enum Step {
    /// In the user's hands, with what became of the last try.
    #[default]
    Writing,
    Sending(Sent),
    /// It may have arrived. Only the same request may be sent again.
    Unsure(Sent),
}

#[derive(Default)]
pub(super) struct Draft {
    pub(super) text: String,
    pub(super) seen: Option<Shown>,
    pub(super) step: Step,
    pub(super) note: Option<String>,
}

impl Draft {
    /// The words changed. The first ones bind to the turn on screen; none left, none bound.
    pub(super) fn typed(&mut self, text: &str, now: Option<Shown>) {
        self.text = text.to_owned();
        if text.trim().is_empty() {
            if matches!(self.step, Step::Writing) {
                self.seen = None;
                self.note = None;
            }
        } else if self.seen.is_none() {
            self.seen = now;
        }
    }

    /// Enter. `refusal` is why the card cannot take a reply now, if it can't.
    pub(super) fn enter(&mut self, refusal: Option<&str>, now: Option<Shown>) -> Option<Request> {
        if self.text.trim().is_empty() {
            return None;
        }
        match self.step {
            Step::Writing => {}
            Step::Sending(_) => return None,
            Step::Unsure(_) => {
                self.note = Some(t!("上一句还没确认结果，先处理它").into());
                return None;
            }
        }
        let (None, Some(now)) = (refusal, now) else {
            // The card shows the refusal; the words stay.
            return None;
        };
        let seen = self.seen.get_or_insert_with(|| now.clone());
        if (&seen.terminal, &seen.target) != (&now.terminal, &now.target) {
            self.seen = Some(now);
            self.note = Some(
                t!("你写的时候它又有了新一轮，没有发送。看过现在的内容，再按回车发给这一轮").into(),
            );
            return None;
        }
        if seen.input != now.input {
            self.note = Some(
                t!("终端里又有过新输入，可能还留着没提交的文字，没有发送。先按 C 打开看过再发")
                    .into(),
            );
            return None;
        }
        let text = std::mem::take(&mut self.text).trim().to_owned();
        let request = Request::Once {
            request: RequestId::fresh(),
            inner: Box::new(Request::ControlAgent {
                id: now.terminal,
                target: now.target,
                action: AgentControl::Say {
                    text: text.clone(),
                    idle_input: Some(now.input),
                },
            }),
        };
        self.note = None;
        self.step = Step::Sending(Sent {
            text,
            request: request.clone(),
            since: SystemTime::now(),
            again: false,
        });
        Some(request)
    }

    /// 再确认一次: the same request, whose receipt says whether it already went in.
    pub(super) fn ask_again(&mut self) -> Option<Request> {
        let Step::Unsure(sent) = &self.step else {
            return None;
        };
        if expired(Some(sent.since)) {
            self.note = Some(t!("超过一天，已经查不到这次发送的结果：按 C 打开会话核对").into());
            return None;
        }
        let sent = Sent {
            again: true,
            ..sent.clone()
        };
        let request = sent.request.clone();
        self.note = None;
        self.step = Step::Sending(sent);
        Some(request)
    }

    /// 改写: the words come back. They stay bound to what the card showed, so if they did
    /// arrive, the next Enter finds the turn or the input moved and refuses.
    pub(super) fn take_back(&mut self) {
        if let Step::Unsure(_) = self.step {
            self.restore();
            self.note = Some(t!("上一句可能已经发出，先看过会话再发").into());
        }
    }

    /// The words of a try that did not go through, before anything typed since.
    fn restore(&mut self) {
        if let Step::Sending(sent) | Step::Unsure(sent) = std::mem::take(&mut self.step) {
            self.text = match self.text.trim() {
                "" => sent.text,
                more => format!("{} {more}", sent.text),
            };
        }
    }

    /// The reply to a send; true once the words are confirmed in the terminal.
    pub(super) fn settle(&mut self, settled: &Settled) -> bool {
        let Step::Sending(sent) = &self.step else {
            return false;
        };
        match settled {
            Settled::Confirmed(_) => {
                self.step = Step::Writing;
                self.seen = None;
                self.note = None;
                return true;
            }
            Settled::Refused(why) => {
                self.restore();
                self.note = Some(if why.starts_with("unsupported or invalid request") {
                    t!("那边的后台版本较旧，还不能从这里回话：更新后再发，或按 C 打开会话").into()
                } else {
                    why.clone()
                });
            }
            Settled::Unknown { sent: false, .. } if !sent.again => {
                self.restore();
                self.note = settled.words();
            }
            Settled::Unknown { .. } => {
                self.step = Step::Unsure(sent.clone());
                self.note = Some(t!("不确定有没有发到：等回复时断开了，文字没有丢").into());
            }
        }
        false
    }

    /// The user opened the session: whatever its terminal holds has been seen.
    pub(super) fn looked(&mut self) {
        if matches!(self.step, Step::Writing) {
            self.seen = None;
            self.note = None;
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        matches!(self.step, Step::Writing) && self.text.trim().is_empty()
    }
}

#[cfg(test)]
#[path = "draft_tests.rs"]
mod tests;
