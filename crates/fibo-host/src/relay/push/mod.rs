//! One event subscriber per relay worker, even with several paths or no live phone.
//! The device file owns consent. All transient notices and local CLI offers die on restart.
use crate::remote::{self, Access};
use fibo_core::protocol::{rpc, ControlTarget, Reply, Request, RequestId};
use fibo_host::devices::{self, push as subscriptions, Device};
use fibo_remote::{
    ops::{
        push::{self, Action, Delivery, Kind},
        Op,
    },
    wire::Frame,
};
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc::{UnboundedSender, WeakUnboundedSender};
use tokio_tungstenite::tungstenite::Message;

#[cfg(test)]
mod tests;
mod watch;

#[derive(Default, Clone)]
pub(crate) struct Hub(Arc<Mutex<State>>);

#[derive(Clone)]
pub(crate) struct Session {
    hub: Hub,
    delivery: bool,
    epoch: Arc<Mutex<String>>,
}

pub(crate) fn advertised(access: &Access, op: &str) -> bool {
    match op {
        "pushdisable" => access.device.is_some() && access.push.is_some(),
        "push" | "pushopen" | "pushanswer" | "pushreminder" => {
            access.push.as_ref().is_some_and(|s| s.delivery)
        }
        _ => true,
    }
}

struct Tunnel {
    project: String,
    sender: WeakUnboundedSender<Message>,
}

#[derive(Default)]
struct State {
    watching: bool,
    paths: HashMap<String, Tunnel>,
    pending: HashMap<String, Pending>,
    receipts: HashMap<String, Receipt>,
    /// The last reminder rung per device and conversation, by when it ran out: once each,
    /// however long after a receipt is forgotten its state is reported again.
    reminded: HashMap<(String, String), u64>,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
struct Event {
    terminal: String,
    target: ControlTarget,
    kind: Kind,
    // Local only. Identifies a dialog even when two share a turn and a question.
    episode: String,
    question: Option<String>,
    // Scope changes revoke old actions without announcing a new episode.
    action: Option<String>,
    // When the 稍后提醒 behind it ran out; none for news of its own. The relay is told only
    // `kind`: one already deployed refuses a kind it does not know.
    reminder: Option<u64>,
}

impl Event {
    fn wanted(&self, prefs: &push::Enrollment, now: u64) -> bool {
        prefs.accepts(self.kind, now) || self.reminder.is_some() && prefs.accepts_reminder(now)
    }
}

#[derive(Clone)]
struct Offer {
    token: String,
    path: String,
}

#[derive(Clone)]
struct Pending {
    device: String,
    revision: String,
    event: Event,
    expires: u64,
    offer: Option<Offer>,
    opened: bool,
    claim: Option<String>,
}

struct Receipt {
    relay: String,
    device: String,
    revision: String,
    // The local delivery outlives an offer revoked by approval_gone. Keep
    // neither the prompt nor the contents of an error in a delivery receipt.
    event: [u8; 32],
    allow_once: bool,
    expires: u64,
}

fn expired() -> io::Error {
    io::Error::other("push notice unavailable")
}

fn random_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn proof(key: &[u8; 32], notice: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts a 32-byte key");
    mac.update(b"fibo push 1:");
    mac.update(notice.as_bytes());
    format!("{:x}", mac.finalize().into_bytes())
}

impl Hub {
    pub(super) fn session(&self, phone: &Device, delivery: bool) -> Session {
        Session {
            hub: self.clone(),
            delivery,
            epoch: Arc::new(Mutex::new(phone.push_epoch.clone())),
        }
    }

    pub(super) fn attach(
        &self,
        socket: &Path,
        relay: &str,
        project: String,
        tx: &UnboundedSender<Message>,
    ) -> bool {
        if !push::valid_project(&project) {
            return false;
        }
        let Ok(mut state) = self.0.lock() else {
            return false;
        };
        state.paths.insert(
            relay.to_owned(),
            Tunnel {
                project,
                sender: tx.downgrade(),
            },
        );
        if !state.watching {
            state.watching = watch::start(socket.to_owned(), Arc::downgrade(&self.0));
        }
        state.watching
    }

    pub(super) fn invalid(&self, socket: &Path, relay: &str, notice: &str) {
        let Ok(mut state) = self.0.lock() else { return };
        if !state
            .receipts
            .get(notice)
            .is_some_and(|r| r.relay == relay && r.expires > devices::now())
        {
            return;
        }
        let Some(receipt) = state.receipts.remove(notice) else {
            return;
        };
        drop(state);
        let _ = subscriptions::invalidate(socket, &receipt.device, &receipt.revision);
    }
}

impl State {
    fn cancel(&mut self, device: &str, revision: &str, now: u64) {
        self.pending
            .retain(|_, p| p.device != device || p.revision != revision);
        self.receipts.retain(|notice, receipt| {
            if receipt.device != device || receipt.revision != revision {
                return true;
            }
            if now < receipt.expires.saturating_sub(3600 - push::TTL) {
                if let Some(tx) = self
                    .paths
                    .get(&receipt.relay)
                    .and_then(|p| p.sender.upgrade())
                {
                    let frame = Frame::PushCancel {
                        notice: notice.clone(),
                    };
                    let _ = tx.send(Message::text(frame.to_text()));
                }
            }
            false
        });
    }

    fn path(&self, relay: &str, project: &str) -> Option<UnboundedSender<Message>> {
        let path = self.paths.get(relay)?;
        if path.project != project {
            return None;
        }
        path.sender.upgrade().filter(|tx| !tx.is_closed())
    }

    fn send(&mut self, device: &Device, mut alert: Pending, now: u64) -> Option<()> {
        let sub = device.push.as_ref()?;
        let prefs = &sub.preferences;
        let tx = self.path(&sub.relay, &prefs.project)?;
        if !subscriptions::eligible(device, now * 1000)
            || device.id != alert.device
            || sub.revision != alert.revision
            || !prefs.valid()
            || !alert.event.wanted(prefs, now)
            || alert.expires <= now
        {
            return None;
        }
        if alert.event.action.is_none() || !device.role.allows("pushanswer") {
            alert.offer = None;
        }
        self.pending.retain(|_, p| p.expires > now);
        self.receipts.retain(|_, r| r.expires > now);
        // An episode already identifies the turn as first observed. Its
        // wording and the subsequently confirmed turn belong to the action
        // checks in Pending::valid, not to the decision to ring again.
        use sha2::Digest;
        let e = &alert.event;
        let event: [u8; 32] =
            Sha256::digest(serde_json::to_vec(&(&e.terminal, &e.target.session, &e.episode)).ok()?)
                .into();
        let allow_once = alert.offer.is_some();
        if self.pending.len() >= 1024
            || self.receipts.len() >= 4096
            || self.receipts.values().any(|receipt| {
                receipt.device == alert.device
                    && receipt.revision == alert.revision
                    && receipt.event == event
                    && (receipt.allow_once || !allow_once)
            })
        {
            return None;
        }
        let reminded =
            (alert.event.reminder).map(|at| ((alert.device.clone(), e.target.session.clone()), at));
        if let Some((who, at)) = &reminded {
            if self.reminded.get(who) == Some(at) {
                return None;
            }
        }
        let notice = random_id();
        let delivery = Delivery {
            token: prefs.token.clone(),
            project: prefs.project.clone(),
            route: device.route_hash()?,
            language: prefs.language,
            kind: alert.event.kind,
            allow_once,
            expires: alert.expires,
            proof: proof(&device.key()?.bytes(), &notice),
            notice: notice.clone(),
        };
        tx.send(Message::text(Frame::Push { delivery }.to_text()))
            .ok()?;
        self.reminded.extend(reminded);
        // A later identified approval supersedes the generic waiting card for this owner.
        self.pending
            .retain(|_, p| p.device != alert.device || p.event.terminal != alert.event.terminal);
        self.receipts.insert(
            notice.clone(),
            Receipt {
                relay: sub.relay.clone(),
                device: device.id.clone(),
                revision: sub.revision.clone(),
                event,
                allow_once,
                expires: now + 3600,
            },
        );
        self.pending.insert(notice, alert);
        Some(())
    }

    fn open(
        &mut self,
        device: &str,
        notice: &str,
        action: Action,
        now: u64,
    ) -> io::Result<Pending> {
        let p = self.pending.get_mut(notice).ok_or_else(expired)?;
        if p.opened || p.device != device || p.expires <= now {
            return Err(expired());
        }
        if action == Action::AllowOnce {
            if p.event.kind != Kind::Approval || p.offer.is_none() {
                return Err(expired());
            }
            p.claim = Some(random_id());
        }
        p.opened = true;
        Ok(p.clone())
    }
}

impl Pending {
    fn request(&self, token: Option<String>) -> Request {
        Request::PhoneApproval {
            device: self.device.clone(),
            revision: self.revision.clone(),
            expires: self.expires,
            id: self.event.terminal.clone(),
            question: self.event.question.clone().unwrap_or_default(),
            target: self.event.target.clone(),
            token,
        }
    }

    fn valid(&self, socket: &Path, role: devices::Role) -> io::Result<()> {
        let device = subscriptions::lookup(socket, &self.device, &self.revision)?;
        if device.role != role
            || self.expires <= devices::now()
            || !device
                .push
                .is_some_and(|p| self.event.wanted(&p.preferences, devices::now()))
            || !watch::current(socket, &self.event)?
        {
            return Err(expired());
        }
        Ok(())
    }

    fn opened(&self, notice: &str) -> Value {
        let ControlTarget { session, turn } = &self.event.target;
        let mut body = json!({
            "notice": notice, "kind": self.event.kind, "device": self.device, "expires": self.expires,
            "terminal": self.event.terminal, "session": session, "turn": turn,
        });
        if self.event.reminder.is_some() {
            // Its phone may have this kind's own alerts off.
            body["reminder"] = json!(true);
        }
        if let (Some(claim), Some(offer)) = (&self.claim, &self.offer) {
            body["approval"] = json!({
                "claim": claim, "instance": self.event.action, "kind": "read", "question": self.event.question,
                "subject": self.event.question, "detail": "", "path": offer.path,
            });
        }
        body
    }

    fn answer(&self, device: &str, op: &Op) -> io::Result<Request> {
        let Op::PushAnswer {
            claim,
            request,
            terminal,
            session,
            turn,
            question,
            subject,
            detail,
            path,
        } = op
        else {
            return Err(expired());
        };
        let offer = self.offer.as_ref().ok_or_else(expired)?;
        if !self.opened
            || self.device != device
            || self.claim.as_deref() != Some(claim)
            || self.event.kind != Kind::Approval
            || self.event.terminal != *terminal
            || self.event.target
                != (ControlTarget {
                    session: session.clone(),
                    turn: turn.clone(),
                })
            || self.event.question.as_ref() != Some(question)
            || subject != question
            || !detail.is_empty()
            || offer.path != *path
        {
            return Err(expired());
        }
        Ok(Request::Once {
            request: RequestId {
                client: format!("push:{device}"),
                id: request.clone(),
            },
            inner: Box::new(self.request(Some(offer.token.clone()))),
        })
    }
}

/// Decode only the documented request and refuse extra fields such as device, relay,
/// URL or always. The connection's paired identity is the only device selector.
pub(crate) fn request(socket: &Path, access: &Access, raw: &Value) -> io::Result<Value> {
    let (Some(session), Some((device, _)), Some(relay)) =
        (&access.push, &access.device, &access.relay)
    else {
        return Err(expired());
    };
    let request: fibo_remote::ops::Request =
        serde_json::from_value(raw.clone()).map_err(|_| expired())?;
    if serde_json::to_value(&request).map_err(|_| expired())? != *raw
        || !access.role.allows(request.op.name())
    {
        return Err(expired());
    }
    if !session.delivery
        && !matches!(
            request.op,
            Op::Push {
                enabled: false,
                enrollment: None
            }
        )
    {
        return Err(expired());
    }
    let lock = || session.hub.0.lock().map_err(|_| expired());
    match request.op {
        Op::Push {
            enabled,
            enrollment,
        } => {
            if enabled != enrollment.is_some() {
                return Err(expired());
            }
            if let Some(config) = &enrollment {
                if !config.valid() || lock()?.path(relay, &config.project).is_none() {
                    return Err(expired());
                }
            }
            if let Some(retired) = subscriptions::update(
                socket,
                device,
                access.role,
                &mut *session.epoch.lock().map_err(|_| expired())?,
                enrollment.map(|c| (c, relay.as_str())),
            )? {
                lock()?.cancel(device, &retired, devices::now());
            }
            Ok(json!({ "enabled": enabled }))
        }
        Op::PushOpen { notice, action } => {
            if action == Action::AllowOnce && !access.role.allows("pushanswer") {
                return Err(expired());
            }
            let alert = lock()?.open(device, &notice, action, devices::now())?;
            alert.valid(socket, access.role)?;
            Ok(alert.opened(&notice))
        }
        ref op @ Op::PushAnswer { ref request, .. } => {
            let notice = request
                .strip_prefix("push-")
                .filter(|v| push::valid_notice(v))
                .ok_or_else(expired)?;
            let alert = lock()?.pending.get(notice).cloned().ok_or_else(expired)?;
            let answer = alert.answer(device, op)?;
            alert.valid(socket, access.role)?;
            match rpc(socket, &answer) {
                Ok(Reply::Ok) => Ok(json!({"allowed":true})),
                _ => Err(expired()),
            }
        }
        _ => Err(expired()),
    }
}
