//! What a conversation waits to be let do, 总管's own and those it sent out: read from its
//! terminal, which nobody sees from this page, and agreed to here only when all of it can be
//! read here.
use super::*;
use fibo_core::program_state::{Wait, wait};
use fibo_core::protocol::{ApprovalAnswer, ControlTarget};
use fibo_remote::protocol::Ask as About;

/// An approval, as the host will take the answer to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Approval {
    terminal: String,
    target: ControlTarget,
    question: String,
    instance: String,
}
pub(super) struct Approving {
    approval: Approval,
    /// What it is about, once its terminal was read.
    pub(super) about: Option<About>,
    answering: bool,
    /// Why the last answer was not taken.
    refused: Option<String>,
}
impl Approving {
    pub(super) fn read(&self) -> bool {
        self.about.is_some()
    }
    /// All of it can be read here: it can be agreed to here.
    pub(super) fn seen(&self) -> bool {
        (self.about.as_ref()).is_some_and(|a| !a.subject.is_empty() && !a.truncated)
    }
    pub(super) fn note(&self) -> String {
        self.about
            .as_ref()
            .map_or(String::new(), |a| a.note.clone())
    }
    pub(super) fn refused(&self) -> Option<String> {
        self.refused.clone()
    }
}
/// What it is about, in full; until that is read, the words it asks with.
pub(super) fn subject(of: Option<&Approving>, approval: &Approval) -> String {
    match of.and_then(|a| a.about.as_ref()) {
        Some(a) if a.subject.is_empty() => approval.question.clone(),
        Some(a) if a.detail.is_empty() => a.subject.clone(),
        Some(a) => format!("{}\n\n{}", a.subject, a.detail),
        None => approval.question.clone(),
    }
}

impl Workbench {
    /// The one `s` waits for now, when it is one the host can answer.
    pub(super) fn approval_of(&self, s: &AgentSession) -> Option<Approval> {
        let c = self.workspace.content.get(&s.id)?;
        (!c.approval.is_empty()).then_some(())?;
        Some(Approval {
            terminal: live_terminal(&self.workspace, s)?.id.clone(),
            target: ControlTarget {
                session: s.id.clone(),
                turn: (self.workspace.current_turn(&s.id).unwrap_or_default()).to_owned(),
            },
            question: c.approval.clone(),
            instance: c.wait_instance.clone()?,
        })
    }
    pub(super) fn approving(&self, approval: &Approval) -> Option<&Approving> {
        (self.overview.manager.approvals.get(&approval.terminal))
            .filter(|a| a.approval == *approval)
    }
    /// What a conversation stopped at: the question, and what to know before answering it.
    pub(super) fn prompt_of(&self, s: &AgentSession) -> (String, String) {
        let name = self.workspace.session_title(s);
        let content = self.workspace.content.get(&s.id);
        let said = content.map(|c| c.headline()).unwrap_or_default();
        if status_of(&self.workspace, s) == Status::Error {
            return (t!("「{name}」出了错，没能做完", name), said);
        }
        let wants = || t!("「{name}」要做一件事，准吗？", name);
        match wait(&said) {
            Wait::Approval(what) => (wants(), what.to_owned()),
            Wait::Question(_) if content.is_some_and(|c| !c.approval.is_empty()) => {
                (wants(), String::new())
            }
            Wait::Question(text) if text.is_empty() || text == t!("程序说在等你") => {
                (t!("「{name}」停下来等你", name), String::new())
            }
            Wait::Question(text) => fibo_core::task_ask::parts(text),
        }
    }

    /// With each workspace: each of `now` is read once.
    pub(super) fn read_approvals(&mut self, now: Vec<Approval>, cx: &mut Context<Self>) {
        let approvals = &mut self.overview.manager.approvals;
        approvals.retain(|_, a| now.contains(&a.approval));
        for approval in now {
            let approvals = &mut self.overview.manager.approvals;
            if approvals.contains_key(&approval.terminal) {
                continue;
            }
            approvals.insert(
                approval.terminal.clone(),
                Approving {
                    approval: approval.clone(),
                    about: None,
                    answering: false,
                    refused: None,
                },
            );
            let read = cx.background_spawn(self.store.send(Request::ReadApproval {
                id: approval.terminal.clone(),
                target: approval.target.clone(),
            }));
            cx.spawn(async move |this, cx| {
                let about = match read.await {
                    Ok(Reply::Approval(about)) => about,
                    _ => About::default(),
                };
                this.update(cx, |this, cx| {
                    if let Some(a) = this.approving_mut(&approval) {
                        a.about = Some(about);
                        cx.notify();
                    }
                })
            })
            .detach();
        }
    }
    fn approving_mut(&mut self, approval: &Approval) -> Option<&mut Approving> {
        (self.overview.manager.approvals.get_mut(&approval.terminal))
            .filter(|a| a.approval == *approval)
    }
    /// `button` answers `of`, as it is shown now.
    pub(super) fn answers(
        &self,
        button: gpui::Stateful<gpui::Div>,
        of: Option<&Approving>,
        allow: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let Some(of) = of.filter(|of| !of.answering) else {
            return button;
        };
        let (approval, about) = (of.approval.clone(), of.about.clone().unwrap_or_default());
        button.on_click(cx.listener(move |this, _, _, cx| {
            this.answer_approval(approval.clone(), about.clone(), allow, cx)
        }))
    }
    fn answer_approval(
        &mut self,
        shown: Approval,
        about: About,
        allow: bool,
        cx: &mut Context<Self>,
    ) {
        let asks = (self.workspace.agent_sessions.iter()).find(|s| s.id == shown.target.session);
        let same = asks.and_then(|s| self.approval_of(s)).as_ref() == Some(&shown);
        let Some(approving) = self.overview.manager.approvals.get_mut(&shown.terminal) else {
            return;
        };
        if !same {
            approving.refused = Some(t!("画面上的审批已经换了一条，请重新看一眼").into());
            return cx.notify();
        }
        (approving.answering, approving.refused) = (true, None);
        let approval = shown.clone();
        let sent = cx.background_spawn(self.store.send(Request::AnswerInstance {
            instance: shown.instance,
            answer: ApprovalAnswer {
                id: shown.terminal,
                target: Some(shown.target),
                question: shown.question,
                subject: (!about.subject.is_empty()).then_some(about.subject),
                detail: (!about.detail.is_empty()).then_some(about.detail),
                allow,
                ..Default::default()
            },
        }));
        cx.spawn(async move |this, cx| {
            let result = sent.await;
            this.update(cx, |this, cx| {
                if let Some(a) = this.approving_mut(&approval) {
                    (a.answering, a.refused) = (false, result.err().map(|e| e.to_string()));
                }
                this.request(Request::Workspace, cx);
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}
