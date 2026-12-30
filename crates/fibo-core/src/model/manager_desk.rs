//! 总管 is a position, and this is what belongs to it rather than to whoever fills it: the
//! handover under way, the answers it wants to give for the user, and the conversations that
//! were started to take over and never did (docs/decisions/2026-12-30-manager-handover.md).
use super::*;

/// How long one that takes over has to say it checked what it was given.
pub const HANDOVER_PATIENCE: u64 = 120;
/// A terminal asked for is there within this, or it is not coming.
const ARRIVES: u64 = 15;
/// Conversations remembered as never having been 总管.
const PASSED_OVER: usize = 50;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagerDesk {
    #[serde(default)]
    pub handover: Option<Handover>,
    #[serde(default)]
    pub answers: Vec<AnswerAsk>,
    /// Never gone on with when 总管 starts again: the user did not let them take over.
    #[serde(default)]
    pub passed_over: Vec<String>,
}

/// One taking over from another. Until it is settled the old one is 总管 and the new one only
/// reads: there is never a moment with two that hand out work.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handover {
    /// What the sheet calls it and the receipt names.
    pub id: String,
    /// The terminal of the one there is, and of the one that takes over.
    pub from: String,
    pub to: String,
    pub agent: Agent,
    pub at: u64,
    /// A receipt after this is still good; the user is told that none came.
    pub until: u64,
    /// The todos its last receipt left out, and how many receipts left some out.
    #[serde(default)]
    pub left_out: Vec<String>,
    #[serde(default)]
    pub tries: u32,
}

/// Where a handover stands: read from its terminal, its receipts and the time, never stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandoverStand {
    /// It is starting, or reads what it was given.
    Checking,
    /// Its receipt left these todos out; it looks again.
    Again(Vec<String>),
    /// It left some out twice. Only the user takes it further.
    Wrong(Vec<String>),
    /// No receipt in time.
    Late,
    /// Its terminal ended before it took over, with this exit status.
    Ended(Option<i32>),
}

/// What 总管 would answer for the user in a conversation that asks something. Nothing is typed
/// there until the user says so.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerAsk {
    pub id: String,
    pub terminal: String,
    pub session: String,
    pub question: String,
    /// The occurrence of the question (`Content::event_key`): a later one is another question.
    pub event: String,
    pub text: String,
    /// The key of the option `text` is, for a question that takes no words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
    pub at: u64,
}

impl Handover {
    pub fn stand(&self, w: &Workspace, now: u64) -> HandoverStand {
        match w.terminals.iter().find(|t| t.id == self.to) {
            Some(t) if !matches!(t.state, ProcessState::Starting | ProcessState::Running) => {
                HandoverStand::Ended(t.exit_code)
            }
            None if now > self.at + ARRIVES => HandoverStand::Ended(None),
            _ if self.tries > 1 => HandoverStand::Wrong(self.left_out.clone()),
            _ if now > self.until => HandoverStand::Late,
            _ if self.tries == 1 => HandoverStand::Again(self.left_out.clone()),
            _ => HandoverStand::Checking,
        }
    }
}
impl HandoverStand {
    /// It goes no further by itself.
    pub fn needs_you(&self) -> bool {
        !matches!(self, Self::Checking | Self::Again(_))
    }
}

impl ManagerDesk {
    pub fn pass_over(&mut self, session: Option<String>) {
        let Some(session) = session.filter(|s| !self.passed_over.contains(s)) else {
            return;
        };
        self.passed_over.push(session);
        let extra = self.passed_over.len().saturating_sub(PASSED_OVER);
        self.passed_over.drain(..extra);
    }
}

impl Workspace {
    /// The handover under way. None on a host from before them too, which `manager_desk` says.
    pub fn handover(&self) -> Option<&Handover> {
        self.manager_desk.as_ref()?.handover.as_ref()
    }
    /// Whether a terminal is the one taking over, which is not 总管 yet.
    pub fn takes_over(&self, terminal: &str) -> bool {
        self.handover().is_some_and(|h| h.to == terminal)
    }
    /// The answers that wait for the user. One whose question is gone waits for nobody.
    pub fn manager_answers(&self) -> impl Iterator<Item = &AnswerAsk> {
        (self.manager_desk.iter())
            .flat_map(|desk| &desk.answers)
            .filter(|ask| self.still_asks(ask))
    }
    pub fn still_asks(&self, ask: &AnswerAsk) -> bool {
        (self.current_agent(&ask.terminal)).is_some_and(|s| s.id == ask.session)
            && self.content.get(&ask.session).is_some_and(|c| {
                c.waits_for_answer() && c.event_key(crate::hook::Event::Waiting) == ask.event
            })
    }
    /// A host that starts with its terminals gone: nobody took over, so the old conversation
    /// is the one to go on with. `lost_agents` still says which the new one was.
    pub fn settle_lost_handover(&mut self) {
        let Some(handover) = self.handover().cloned() else {
            return;
        };
        let there = |id: &str| {
            (self.terminals.iter())
                .any(|t| t.id == id && !matches!(t.state, ProcessState::Interrupted))
        };
        if there(&handover.to) {
            return;
        }
        let session = (self.lost_agents.get(&handover.to).cloned().flatten())
            .or_else(|| self.current_agent(&handover.to).map(|s| s.id.clone()));
        let desk = self.manager_desk.get_or_insert_default();
        desk.handover = None;
        desk.pass_over(session);
        // As closing its tab does; the terminal's row stays, as every ended one's.
        let gone = self.terminal_tab(&handover.to).map(|t| t.id.clone());
        self.tabs.retain(|t| Some(&t.id) != gone.as_ref());
        self.lost_agents.remove(&handover.to);
    }
}

#[cfg(test)]
#[path = "manager_desk_tests.rs"]
pub(super) mod tests;
