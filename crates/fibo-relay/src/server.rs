//! The relay: machines register over `/agent`, phones open `/c/<token>/…`, and each phone
//! socket is bridged over its machine's socket as `wopen`/`wmsg`/`wclose`. It keeps only
//! `sha256(token)` in memory and never reads a message's contents.
//!
//! A slow side never stalls the others:
//! - Phone → machine: a phone's messages wait for room in its machine's send buffer, so
//!   a machine that reads slowly slows phones down instead of filling the relay.
//! - Machine → phone: a phone that falls more than `phone_buffer` behind is cut off; the
//!   machine's socket keeps flowing for its other phones. Fibo machines keep
//!   [`fibo_remote::secure::WINDOW`] per phone in flight, so only a phone that stops
//!   acknowledging gets there.
use crate::limit::{Limits, Rules, Slot};
use crate::usage::Usage;
use axum::{
    extract::{
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
        ConnectInfo, OriginalUri, State,
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use fibo_remote::{
    close,
    wire::{self, bin, Frame},
};
use futures_util::{SinkExt, StreamExt};
use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore},
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
pub struct Config {
    /// When set, a machine must register with this key.
    pub key: Option<String>,
    pub max_agents: usize,
    pub max_sockets_per_agent: usize,
    /// Bytes a phone may fall behind before it is cut off.
    pub phone_buffer: usize,
    /// Bytes queued toward one machine before its phones wait.
    pub agent_buffer: usize,
    /// Bytes a phone may send before its machine answers `wopened`.
    pub open_queue: usize,
    pub register_timeout: Duration,
    /// How often the relay pings machines; one silent for two of these is dropped.
    pub ping: Duration,
    /// Sockets per address, open at once and opened per minute.
    pub limits: Rules,
    /// Bytes per machine, printed as `usage` lines every `usage_every`.
    pub usage: Arc<Usage>,
    pub usage_every: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            key: None,
            max_agents: 10_000,
            max_sockets_per_agent: 256,
            phone_buffer: 16 << 20,
            agent_buffer: 8 << 20,
            open_queue: 4 << 20,
            register_timeout: Duration::from_secs(10),
            ping: Duration::from_secs(25),
            limits: Rules::default(),
            usage: Arc::default(),
            usage_every: Duration::from_secs(3600),
        }
    }
}

const AGENT_MAX_FRAME: usize = 32 << 20;
const PHONE_MAX_MESSAGE: usize = 24 << 20;
/// An already registered host checks for freshly paired devices once a second.
const ROUTE_WAIT: Duration = Duration::from_millis(1500);

pub async fn serve(listener: TcpListener, config: Config) -> io::Result<()> {
    let (usage, every) = (config.usage.clone(), config.usage_every);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(every);
        tick.tick().await;
        loop {
            tick.tick().await;
            for line in usage.report() {
                println!("{line}");
            }
        }
    });
    let relay = Arc::new(Relay {
        limits: Limits::new(config.limits.clone()),
        config,
        agents: Mutex::default(),
        retired: Mutex::default(),
        routes: Mutex::default(),
        revoked: Mutex::default(),
        route_changes: watch::channel(()).0,
    });
    let app = Router::new()
        .route("/healthz", get(health))
        .route(wire::AGENT_PATH, get(agent))
        .route("/c/{*rest}", get(phone))
        .with_state(relay);
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
}

struct Relay {
    config: Config,
    limits: Limits,
    agents: Mutex<HashMap<String, Arc<Agent>>>,
    /// Token hashes a registered machine said it no longer uses, to the hash it uses now;
    /// kept only while that machine is on.
    retired: Mutex<HashMap<String, String>>,
    /// Protocol 3: each phone's route hash to the machine it reaches, as that machine
    /// listed them; kept only while that machine is on.
    routes: Mutex<HashMap<String, String>>,
    /// Route hashes of phones a machine unpaired, to that machine.
    revoked: Mutex<HashMap<String, String>>,
    route_changes: watch::Sender<()>,
}

impl Relay {
    /// `owner`'s whole list of routes and revoked routes, replacing what it sent before.
    /// A route another machine already listed stays with that one.
    fn set_routes(&self, owner: &str, routes: Vec<String>, revoked: Vec<String>) {
        for (map, list) in [(&self.routes, routes), (&self.revoked, revoked)] {
            let mut map = map.lock().unwrap_or_else(|e| e.into_inner());
            map.retain(|_, o| o != owner);
            for h in (list.into_iter())
                .filter(|h| wire::is_token_hash(h) && h != owner)
                .take(wire::MAX_ROUTES)
            {
                map.entry(h).or_insert_with(|| owner.to_owned());
            }
        }
        self.route_changes.send_replace(());
    }
    /// The machine a phone's token reaches: by its own route on protocol 3, by the
    /// machine's token on older machines.
    fn reach(&self, hash: &str) -> Option<Arc<Agent>> {
        let agents = self.agents.lock().ok()?;
        let routed = (self.routes.lock().ok()?.get(hash)).and_then(|owner| agents.get(owner));
        match routed {
            Some(a) => Some(a.clone()),
            None => agents.get(hash).filter(|a| a.proto < 3).cloned(),
        }
    }
}

struct Agent {
    out: mpsc::UnboundedSender<Out>,
    /// Room in the send buffer, in bytes; phones take some before queueing a message.
    room: Arc<Semaphore>,
    sockets: Mutex<HashMap<String, Bridge>>,
    next: AtomicU64,
    proto: u32,
}

enum Out {
    Msg(Message, Option<OwnedSemaphorePermit>),
    Close(u16, &'static str),
}

struct Bridge {
    to_phone: mpsc::UnboundedSender<Message>,
    behind: Arc<AtomicUsize>,
    /// Ends the phone's socket now, without waiting for what it has not read.
    cut: watch::Sender<Option<(u16, String)>>,
    opened: bool,
    pending: Vec<Message>,
    pending_bytes: usize,
}

impl Agent {
    fn send(&self, frame: &Frame) {
        let _ = self
            .out
            .send(Out::Msg(Message::Text(frame.to_text().into()), None));
    }
    fn sockets(&self) -> std::sync::MutexGuard<'_, HashMap<String, Bridge>> {
        self.sockets.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Passes a machine's message to its phone, cutting a phone that is too far behind.
    fn to_phone(&self, id: &str, message: Message, limit: usize) {
        let mut sockets = self.sockets();
        let Some(b) = sockets.get(id) else { return };
        let n = size(&message);
        if b.behind.fetch_add(n, Ordering::AcqRel) + n > limit {
            let b = sockets.remove(id).expect("present");
            drop(sockets);
            let _ = b
                .cut
                .send(Some((close::TOO_SLOW, "phone too far behind".into())));
            self.send(&Frame::Wclose {
                id: id.into(),
                code: Some(close::TOO_SLOW),
                reason: Some("phone too far behind".into()),
            });
            return;
        }
        let _ = b.to_phone.send(message);
    }
    fn close_phone(&self, id: &str, code: u16, reason: String) {
        if let Some(b) = self.sockets().remove(id) {
            let _ = b.to_phone.send(Message::Close(Some(CloseFrame {
                code,
                reason: reason.into(),
            })));
        }
    }
}

/// Says it is up and what it speaks; how many machines are on is for whoever runs it.
async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "ok": true,
        "edition": "keepline",
        "version": VERSION,
        "protocol": wire::PROTOCOL,
    }))
}

/// A place for this socket under its address's limits; `None` is answered with 429.
fn admit(relay: &Relay, peer: SocketAddr, headers: &HeaderMap) -> Option<Slot> {
    relay.limits.admit(relay.limits.address(peer, headers))
}

async fn agent(
    State(relay): State<Arc<Relay>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let Some(slot) = admit(&relay, peer, &headers) else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    ws.max_message_size(AGENT_MAX_FRAME)
        .max_frame_size(AGENT_MAX_FRAME)
        .on_upgrade(move |socket| async move {
            run_agent(relay, socket).await;
            drop(slot);
        })
}

async fn phone(
    State(relay): State<Arc<Relay>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    ws: WebSocketUpgrade,
) -> Response {
    let Some(slot) = admit(&relay, peer, &headers) else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let target = uri.path_and_query().map_or(uri.path(), |p| p.as_str());
    let Some((token, rest)) = wire::client_path(target) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let hash = wire::token_hash(token);
    // Subscribe before reading the route, so a publication during the read wakes us.
    let mut route_changes = relay.route_changes.subscribe();
    let deadline = tokio::time::Instant::now() + ROUTE_WAIT;
    let agent = loop {
        if let Some(agent) = relay.reach(&hash) {
            break agent;
        }
        // A token its machine replaced or unpaired: say so with a close code, which a
        // phone's WebSocket reports where an HTTP status before the upgrade is lost.
        let known =
            |m: &Mutex<HashMap<String, String>>| m.lock().is_ok_and(|r| r.contains_key(&hash));
        let refusal = if known(&relay.revoked) {
            Some((close::UNPAIRED, "Unpaired by its machine"))
        } else if known(&relay.retired) {
            Some((close::UNKNOWN_MACHINE, "Machine has a new code; pair again"))
        } else {
            None
        };
        if let Some((code, why)) = refusal {
            return ws.on_upgrade(move |mut socket| async move {
                let _ = socket.send(close(code, why)).await;
            });
        }
        if !relay.agents.lock().is_ok_and(|agents| !agents.is_empty())
            || !matches!(
                tokio::time::timeout_at(deadline, route_changes.changed()).await,
                Ok(Ok(()))
            )
        {
            return StatusCode::BAD_GATEWAY.into_response();
        }
    };
    if agent.sockets().len() >= relay.config.max_sockets_per_agent {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let rest = rest.to_owned();
    ws.max_message_size(PHONE_MAX_MESSAGE)
        .on_upgrade(move |socket| async move {
            run_phone(relay, agent, rest, socket).await;
            drop(slot);
        })
}

async fn run_agent(relay: Arc<Relay>, socket: WebSocket) {
    let (mut sink, mut stream) = socket.split();
    let config = &relay.config;
    let register = tokio::time::timeout(config.register_timeout, async {
        while let Some(Ok(m)) = stream.next().await {
            if let Message::Text(t) = m {
                return serde_json::from_str::<Frame>(&t).ok();
            }
        }
        None
    });
    let (token_hash, proto, retired, routes) = match register.await {
        Ok(Some(Frame::Register {
            token_hash,
            key,
            proto,
            retired,
            routes,
            revoked,
            ..
        })) => {
            let refuse = if config
                .key
                .as_ref()
                .is_some_and(|k| !same_key(k, key.as_deref()))
            {
                Some((4003, "A valid relay key is required"))
            } else if !wire::is_token_hash(&token_hash) {
                Some((4002, "Invalid token hash"))
            } else {
                let agents = relay.agents.lock().unwrap_or_else(|e| e.into_inner());
                (!agents.contains_key(&token_hash) && agents.len() >= config.max_agents)
                    .then_some((1013, "This relay is full"))
            };
            if let Some((code, message)) = refuse {
                let error = Frame::Error {
                    message: message.into(),
                };
                let _ = sink.send(Message::Text(error.to_text().into())).await;
                let _ = sink.send(close(code, message)).await;
                return;
            }
            let retired: Vec<String> = retired
                .into_iter()
                .filter(|h| wire::is_token_hash(h) && *h != token_hash)
                .take(wire::MAX_RETIRED)
                .collect();
            (
                token_hash,
                proto
                    .filter(|&p| p >= 2)
                    .map_or(1, |p| p.min(wire::PROTOCOL)),
                retired,
                (routes, revoked),
            )
        }
        _ => return,
    };

    let (out, mut outbox) = mpsc::unbounded_channel();
    let agent = Arc::new(Agent {
        out,
        room: Arc::new(Semaphore::new(config.agent_buffer)),
        sockets: Mutex::default(),
        next: AtomicU64::new(1),
        proto,
    });
    let replaced = relay
        .agents
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(token_hash.clone(), agent.clone());
    if let Some(old) = replaced {
        let _ = old
            .out
            .send(Out::Close(4000, "Replaced by a newer connection"));
    }
    {
        let mut r = relay.retired.lock().unwrap_or_else(|e| e.into_inner());
        // What this machine listed last time goes; the list it sends now is the whole list.
        r.retain(|_, owner| *owner != token_hash);
        for old in retired {
            r.insert(old, token_hash.clone());
        }
    }
    if proto >= 3 {
        relay.set_routes(&token_hash, routes.0, routes.1);
    } else {
        relay.route_changes.send_replace(());
    }
    agent.send(&Frame::Registered { proto: Some(proto) });

    let meter = config.usage.meter(&token_hash);
    let seen = Arc::new(Mutex::new(Instant::now()));
    let ping = config.ping;
    let writer = {
        let (seen, meter) = (seen.clone(), meter.clone());
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(ping);
            tick.tick().await;
            loop {
                tokio::select! {
                    next = outbox.recv() => match next {
                        Some(Out::Msg(m, _permit)) => {
                            meter.to_machine(size(&m));
                            if !deliver(&mut sink, m, ping * 2).await { break }
                        }
                        Some(Out::Close(code, reason)) => {
                            deliver(&mut sink, close(code, reason), ping * 2).await;
                            break;
                        }
                        None => break,
                    },
                    _ = tick.tick() => {
                        let silent = seen.lock().map(|s| s.elapsed()).unwrap_or_default();
                        if silent > ping * 2 || !deliver(&mut sink, Message::Ping(Default::default()), ping * 2).await {
                            break;
                        }
                    }
                }
            }
        })
    };

    let limit = config.phone_buffer;
    while let Some(Ok(m)) = tokio::select! {
        m = stream.next() => m,
        // The writer ended: replaced, gone silent, or the socket broke.
        _ = wait_closed(&agent.out) => None,
    } {
        if let Ok(mut s) = seen.lock() {
            *s = Instant::now();
        }
        meter.from_machine(size(&m));
        match m {
            Message::Binary(b) if proto >= 2 => {
                if let Some((kind @ (bin::WBIN | bin::WTEXT), id, payload)) = wire::decode(&b) {
                    let m = if kind == bin::WBIN {
                        Message::Binary(payload.to_vec().into())
                    } else {
                        match std::str::from_utf8(payload) {
                            Ok(s) => Message::Text(s.into()),
                            Err(_) => continue,
                        }
                    };
                    agent.to_phone(id, m, limit);
                }
            }
            Message::Text(t) => match serde_json::from_str::<Frame>(&t) {
                Ok(Frame::Wopened { id }) => {
                    let mut sockets = agent.sockets();
                    match sockets.get_mut(&id) {
                        Some(b) => {
                            b.opened = true;
                            b.pending_bytes = 0;
                            for m in b.pending.drain(..) {
                                let _ = agent.out.send(Out::Msg(bridged(&id, m, proto), None));
                            }
                        }
                        None => {
                            drop(sockets);
                            agent.send(&Frame::Wclose {
                                id,
                                code: Some(1000),
                                reason: None,
                            });
                        }
                    }
                }
                Ok(Frame::Routes { routes, revoked }) if proto >= 3 => {
                    relay.set_routes(&token_hash, routes, revoked)
                }
                Ok(Frame::Werr { id, .. }) => {
                    agent.close_phone(&id, 1011, "Machine could not open the socket".into())
                }
                Ok(Frame::Wmsg { id, s: Some(s), .. }) => {
                    agent.to_phone(&id, Message::Text(s.into()), limit)
                }
                Ok(Frame::Wmsg { id, b: Some(b), .. }) => {
                    use base64::Engine;
                    if let Ok(b) = base64::engine::general_purpose::STANDARD.decode(b) {
                        agent.to_phone(&id, Message::Binary(b.into()), limit);
                    }
                }
                Ok(Frame::Wclose { id, code, reason }) => agent.close_phone(
                    &id,
                    sanitize(code),
                    reason.unwrap_or_default().chars().take(120).collect(),
                ),
                _ => (),
            },
            Message::Close(_) => break,
            _ => (),
        }
    }

    writer.abort();
    {
        let mut agents = relay.agents.lock().unwrap_or_else(|e| e.into_inner());
        if agents
            .get(&token_hash)
            .is_some_and(|a| Arc::ptr_eq(a, &agent))
        {
            agents.remove(&token_hash);
            relay
                .retired
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|_, owner| *owner != token_hash);
            relay.set_routes(&token_hash, vec![], vec![]);
        }
    }
    // Phones redial instead of talking into a dead tunnel.
    let gone: Vec<_> = agent.sockets().drain().map(|(_, b)| b).collect();
    for b in gone {
        let _ = b
            .cut
            .send(Some((close::MACHINE_GONE, "Machine disconnected".into())));
    }
}

async fn run_phone(relay: Arc<Relay>, agent: Arc<Agent>, path: String, socket: WebSocket) {
    let id = format!("w{}", agent.next.fetch_add(1, Ordering::Relaxed));
    let (to_phone, mut inbox) = mpsc::unbounded_channel();
    let behind = Arc::new(AtomicUsize::new(0));
    let (cut, mut cut_rx) = watch::channel(None);
    agent.sockets().insert(
        id.clone(),
        Bridge {
            to_phone,
            behind: behind.clone(),
            cut,
            opened: false,
            pending: vec![],
            pending_bytes: 0,
        },
    );
    agent.send(&Frame::Wopen {
        id: id.clone(),
        path,
    });
    // A machine that never answers `wopened` does not hold the phone's slot forever.
    {
        let (agent, id, limit) = (agent.clone(), id.clone(), relay.config.register_timeout);
        tokio::spawn(async move {
            tokio::time::sleep(limit).await;
            let mut sockets = agent.sockets();
            if sockets.get(&id).is_some_and(|b| !b.opened) {
                let b = sockets.remove(&id).expect("present");
                drop(sockets);
                let _ = b.cut.send(Some((1013, "Machine did not answer".into())));
                agent.send(&Frame::Wclose {
                    id,
                    code: Some(1013),
                    reason: None,
                });
            }
        });
    }
    let (mut sink, mut stream) = socket.split();
    let mut writer_cut = cut_rx.clone();
    // A phone gone without a close (battery out, NAT dropped) answers no ping: after two
    // silent ones it is dropped, as a machine is, instead of holding its slot forever.
    let seen = Arc::new(Mutex::new(Instant::now()));
    let ping = relay.config.ping;
    let (writer_done, mut writer_ended) = watch::channel(false);
    let writer = {
        let seen = seen.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(ping);
            tick.tick().await;
            loop {
                tokio::select! {
                    // A cut wins over a closed inbox: the bridge is dropped right after it.
                    biased;
                    (code, reason) = was_cut(&mut writer_cut) => {
                        let close = Message::Close(Some(CloseFrame { code, reason: reason.into() }));
                        let _ = tokio::time::timeout(Duration::from_millis(200), sink.send(close)).await;
                        break;
                    }
                    m = inbox.recv() => {
                        let Some(m) = m else { break };
                        let n = size(&m);
                        let closing = matches!(m, Message::Close(_));
                        // A cut while this send waits on a phone that stopped reading ends
                        // it now: the reader is already gone and waits on this task.
                        let sent = tokio::select! {
                            biased;
                            _ = was_cut(&mut writer_cut) => false,
                            sent = deliver(&mut sink, m, ping * 2) => sent,
                        };
                        if !sent || closing { break }
                        behind.fetch_sub(n, Ordering::AcqRel);
                    }
                    _ = tick.tick() => {
                        let silent = seen.lock().map(|s| s.elapsed()).unwrap_or_default();
                        if silent > ping * 2 || !deliver(&mut sink, Message::Ping(Default::default()), ping * 2).await {
                            break;
                        }
                    }
                }
            }
            // The reader learns the socket is gone even while the phone says nothing.
            let _ = writer_done.send(true);
        })
    };

    let open_queue = relay.config.open_queue;
    let mut code = 1000;
    loop {
        let m = tokio::select! {
            m = stream.next() => m,
            _ = was_cut(&mut cut_rx) => break,
            _ = writer_ended.wait_for(|done| *done) => {
                code = 1006;
                break;
            }
        };
        if let Ok(mut s) = seen.lock() {
            *s = Instant::now();
        }
        let m = match m {
            Some(Ok(m @ (Message::Text(_) | Message::Binary(_)))) => m,
            Some(Ok(Message::Close(f))) => {
                code = f.map_or(1000, |f| f.code);
                break;
            }
            Some(Ok(_)) => continue,
            _ => {
                code = 1006;
                break;
            }
        };
        let n = size(&m);
        {
            let mut sockets = agent.sockets();
            let Some(b) = sockets.get_mut(&id) else { break };
            if !b.opened {
                b.pending_bytes += n;
                if b.pending_bytes > open_queue {
                    let b = sockets.remove(&id).expect("present");
                    drop(sockets);
                    let _ = b.cut.send(Some((
                        1009,
                        "Too much data before the machine answered".into(),
                    )));
                    agent.send(&Frame::Wclose {
                        id: id.clone(),
                        code: Some(1009),
                        reason: None,
                    });
                    break;
                }
                b.pending.push(m);
                continue;
            }
        }
        let want = n.clamp(1, relay.config.agent_buffer) as u32;
        let permit = tokio::select! {
            p = agent.room.clone().acquire_many_owned(want) => p.ok(),
            _ = was_cut(&mut cut_rx) => break,
        };
        let _ = agent
            .out
            .send(Out::Msg(bridged(&id, m, agent.proto), permit));
    }
    // Still registered: the phone left on its own, so tell the machine.
    if agent.sockets().remove(&id).is_some() {
        agent.send(&Frame::Wclose {
            id: id.clone(),
            code: Some(sanitize(Some(code))),
            reason: None,
        });
    }
    let _ = writer.await;
}

/// A phone's message as it travels on its machine's socket.
fn bridged(id: &str, m: Message, proto: u32) -> Message {
    use base64::Engine;
    match (m, proto >= 2) {
        (Message::Binary(b), true) => Message::Binary(wire::encode(bin::WBIN, id, &b).into()),
        (Message::Text(t), true) => {
            Message::Binary(wire::encode(bin::WTEXT, id, t.as_bytes()).into())
        }
        (Message::Binary(b), false) => Message::Text(
            Frame::Wmsg {
                id: id.into(),
                s: None,
                b: Some(base64::engine::general_purpose::STANDARD.encode(b)),
            }
            .to_text()
            .into(),
        ),
        (Message::Text(t), false) => Message::Text(
            Frame::Wmsg {
                id: id.into(),
                s: Some(t.to_string()),
                b: None,
            }
            .to_text()
            .into(),
        ),
        (m, _) => m,
    }
}

fn size(m: &Message) -> usize {
    match m {
        Message::Text(t) => t.len(),
        Message::Binary(b) => b.len(),
        _ => 0,
    }
}

fn close(code: u16, reason: &str) -> Message {
    Message::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }))
}

/// Compares digests, not the keys: how long `==` takes then says nothing about how much
/// of a guessed key is right.
fn same_key(want: &str, got: Option<&str>) -> bool {
    got.is_some_and(|got| wire::token_hash(got) == wire::token_hash(want))
}

/// Close codes a peer may set: normal, or the application range.
fn sanitize(code: Option<u16>) -> u16 {
    code.filter(|c| matches!(c, 1000 | 3000..=4999))
        .unwrap_or(1000)
}

/// Resolves once the phone is cut; a bridge dropped without cutting is not a cut.
/// Sends one message, giving up once the peer has taken nothing for `limit`. A peer that
/// stops reading fills its TCP window and a plain `send` would wait forever, and with it
/// the socket's slot, its buffer and the ping that would have noticed.
async fn deliver<S>(sink: &mut S, m: Message, limit: Duration) -> bool
where
    S: futures_util::Sink<Message> + Unpin,
{
    matches!(tokio::time::timeout(limit, sink.send(m)).await, Ok(Ok(())))
}

async fn was_cut(rx: &mut watch::Receiver<Option<(u16, String)>>) -> (u16, String) {
    let why = rx
        .wait_for(Option::is_some)
        .await
        .ok()
        .and_then(|w| w.clone());
    match why {
        Some(why) => why,
        None => std::future::pending().await,
    }
}

async fn wait_closed<T>(tx: &mpsc::UnboundedSender<T>) {
    tx.closed().await
}
