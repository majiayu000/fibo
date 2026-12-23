//! What became of each 「让它修」, without the window. The host tells a resend from a new
//! message only by its request id, so while it is not known whether a send arrived, its
//! session gets that same request again and nothing else, whichever way it is opened. One
//! list for the App: another machine's session is offered by its card on the window's board
//! and by the drawer of its own workbench.
use super::super::requests::expired;
use super::*;
use fibo_core::delivery::{Settled, refused_before_sending};
use std::time::SystemTime;

pub(super) struct Try {
    pub(super) offer: Offer,
    pub(super) request: RequestId,
    pub(super) sending: bool,
    /// When it first went out, while it may have arrived: sending, or no answer came.
    since: Option<SystemTime>,
    /// This send repeats one that may have arrived. That it never left says nothing of that one.
    again: bool,
    pub(super) error: Option<String>,
}

impl Try {
    fn new(offer: Offer, error: Option<String>) -> Self {
        Self {
            offer,
            request: RequestId::fresh(),
            sending: false,
            since: None,
            again: false,
            error,
        }
    }
    /// It may have arrived: only this very request may go again.
    pub(super) fn unsure(&self) -> bool {
        self.since.is_some() && !self.sending
    }
}

#[derive(Default)]
pub(super) struct Tries {
    /// At most one for a session.
    list: Vec<Try>,
    /// By session: the failures it was last handed, and when. A new run of the checks has
    /// new links, so it no longer matches.
    sent: HashMap<String, (Vec<FailedCheck>, u64)>,
}
impl gpui::Global for Tries {}

impl Tries {
    pub(super) fn get(&self, id: &RequestId) -> Option<&Try> {
        self.list.iter().find(|t| &t.request == id)
    }
    pub(super) fn sent_at(&self, session: &str, failing: &[FailedCheck]) -> Option<u64> {
        let (was, at) = self.sent.get(session)?;
        (was == failing).then_some(*at)
    }
    #[cfg(feature = "visual-test")]
    pub(super) fn was_sent(&self, session: &str) -> bool {
        self.sent.contains_key(session)
    }

    /// The preview for `offer`'s session: the unsettled one as it was, else `offer`.
    pub(super) fn open(&mut self, offer: Offer) -> RequestId {
        let mut note = None;
        if let Some(i) = self.list.iter().position(|t| t.offer.same_session(&offer)) {
            let old = &mut self.list[i];
            if old.sending || (old.since.is_some() && !expired(old.since)) {
                if !old.sending {
                    // A restarted host still has its receipts, under a new instance.
                    old.offer.socket = offer.socket;
                    old.offer.instance = offer.instance;
                }
                return old.request.clone();
            }
            note = old.since.map(|_| past_asking());
            self.list.remove(i);
        }
        let new = Try::new(offer, note);
        let id = new.request.clone();
        self.list.push(new);
        id
    }

    /// The preview went away. Only what may have arrived is kept.
    pub(super) fn close(&mut self, id: &RequestId) {
        self.list.retain(|t| &t.request != id || t.since.is_some());
    }

    /// 发送 or 再确认一次: what to put on the wire, if anything.
    pub(super) fn send(&mut self, id: &RequestId) -> Option<Offer> {
        let t = self.list.iter_mut().find(|t| &t.request == id)?;
        if t.sending {
            return None;
        }
        if expired(t.since) {
            // The host forgot it too, and would type it as if new.
            t.error = Some(past_asking());
            return None;
        }
        t.again = t.since.is_some();
        t.since.get_or_insert_with(SystemTime::now);
        t.sending = true;
        t.error = None;
        Some(t.offer.clone())
    }

    /// Who got it, or why that is not known or did not happen.
    pub(super) fn settle(
        &mut self,
        id: &RequestId,
        settled: &Settled,
    ) -> Option<Result<String, String>> {
        let i = self.list.iter().position(|t| &t.request == id)?;
        let Some(why) = settled.words() else {
            let Offer { target, pr, to, .. } = self.list.remove(i).offer;
            let failing = pr.failing.clone();
            self.sent.insert(target.session, (failing, now()));
            return Some(Ok(to));
        };
        let t = &mut self.list[i];
        t.sending = false;
        t.error = Some(why.clone());
        let unsure = match settled {
            Settled::Refused(why) => t.again && refused_before_sending(why),
            Settled::Unknown { sent, .. } => *sent || t.again,
            Settled::Confirmed(_) => false,
        };
        if !unsure {
            t.since = None;
        }
        Some(Err(why))
    }

    #[cfg(all(test, feature = "visual-test"))]
    pub(super) fn age(&mut self, by: Duration) {
        for t in &mut self.list {
            t.since = t.since.map(|at| at - by);
        }
    }
}

fn past_asking() -> String {
    t!("上次发送超过一天，已经查不到结果。它可能收到过，先打开会话核对").into()
}
