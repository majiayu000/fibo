//! The relay: machines register over `/agent`, phones open `/c/<token>/…`, and each phone
//! socket is bridged over its machine's socket as `wopen`/`wmsg`/`wclose`. It keeps only
//! `sha256(token)` in memory and never reads a message's contents.
//!
//! A slow side never stalls the others:
//! - Phone → machine: a phone's opened messages wait for room in its machine's send buffer,
//!   while pre-`wopened` messages stay inside the socket's own `open_queue` budget and acquire
//!   `agent.room` only once `wopened` arrives so unaccepted sockets cannot starve live ones.
//! - Machine → phone: a phone that falls more than `phone_buffer` behind is cut off; the
//!   machine's socket keeps flowing for its other phones. Fibo machines keep
//!   [`fibo_remote::secure::WINDOW`] per phone in flight, so only a phone that stops
//!   acknowledging gets there.
use crate::limit::{Limits, Rules, Slot};
use crate::usage::Usage;
use axum::{
    extract::{
        ws::{CloseFrame, Message, WebSocketUpgrade},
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
use futures_util::SinkExt;
use std::{
    collections::HashMap,
    future::Future,
    io,
    net::SocketAddr,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot, watch, OwnedSemaphorePermit, Semaphore},
};

mod agent;
mod phone;
mod push;
mod routes;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
pub struct Config {
    /// Configured by configure_push. No secrets are exposed by the service's Debug.
    pub push: Option<Arc<push::Service>>,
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
    /// How long a machine's phone route ownership stays protected after disconnect.
    pub route_lease_ttl: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            push: None,
            key: None,
            max_agents: 10_000,
            max_sockets_per_agent: 256,
            phone_buffer: 16 << 20,
            agent_buffer: 8 << 20,
            open_queue: 128 << 10,
            register_timeout: Duration::from_secs(10),
            ping: Duration::from_secs(25),
            limits: Rules::default(),
            usage: Arc::default(),
            usage_every: Duration::from_secs(3600),
            route_lease_ttl: routes::DEFAULT_ROUTE_LEASE_TTL,
        }
    }
}

/// Kept well below `tokio_tungstenite`'s 16 MiB default frame ceiling so a single phone
/// message can never kill its machine's multiplexed relay socket.
pub const AGENT_MAX_FRAME: usize = 2 << 20;
pub const PHONE_MAX_MESSAGE: usize = 1 << 20;
/// Minimum per-message accounting overhead for queued frames so empty (0-byte) frames still
/// advance `phone_buffer`, `open_queue`, and `agent_buffer` accounting.
pub(super) const QUEUED_FRAME_OVERHEAD: usize = 64;
/// An already registered host checks for freshly paired devices once a second.
const ROUTE_WAIT: Duration = Duration::from_millis(1500);
/// Upper bound for writing a refusal/close frame to a peer that may not be reading.
pub(super) const CONTROL_WRITE_TIMEOUT: Duration = Duration::from_secs(2);

pub async fn serve(listener: TcpListener, config: Config) -> io::Result<()> {
    serve_with_shutdown(listener, config, std::future::pending()).await
}

pub async fn serve_with_shutdown<F>(
    listener: TcpListener,
    config: Config,
    shutdown: F,
) -> io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let (usage, every) = (config.usage.clone(), config.usage_every);
    let usage_task = tokio::spawn(async move {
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
        routes: Mutex::default(),
    });
    let app = Router::new()
        .route("/healthz", get(health))
        .route(wire::AGENT_PATH, get(agent_upgrade))
        .route("/c/{*rest}", get(phone_upgrade))
        .with_state(relay.clone());
    let relay_shutdown = relay.clone();
    let result = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown.await;
        relay_shutdown.shutdown_all();
    })
    .await;
    usage_task.abort();
    for line in relay.config.usage.report() {
        println!("{line}");
    }
    result
}

pub(super) struct Relay {
    pub(super) config: Config,
    pub(super) limits: Limits,
    pub(super) agents: Mutex<HashMap<String, Arc<Agent>>>,
    /// Protocol 3 routes, revocations, retired tokens, bounded leases, and targeted waiters.
    /// Lock ordering whenever both are taken: always `agents` before `routes`.
    routes: Mutex<routes::RouteTable>,
}

enum ResolveStep {
    Agent(Arc<Agent>),
    Refuse(u16, &'static str),
    Wait(u64, oneshot::Receiver<()>),
    NotFound,
}

fn wake(waiters: Vec<oneshot::Sender<()>>) {
    for tx in waiters {
        let _ = tx.send(());
    }
}

impl Relay {
    /// Atomically enforces `max_agents`, installs `agent` (preempting any replaced connection),
    /// updates retired/route tables, and wakes only waiters targeting the newly installed hashes.
    pub(super) fn register_agent(
        &self,
        token_hash: String,
        agent: Arc<Agent>,
        proto: u32,
        retired: Vec<String>,
        routes: (Vec<String>, Vec<String>),
    ) -> Result<(), (u16, &'static str)> {
        let now = std::time::Instant::now();
        let (replaced, woken) = {
            let mut agents = self.agents.lock().unwrap_or_else(|e| e.into_inner());
            if !agents.contains_key(&token_hash) && agents.len() >= self.config.max_agents {
                return Err((1013, "This relay is full"));
            }
            let replaced = agents.insert(token_hash.clone(), agent);
            let mut table = self.routes.lock().unwrap_or_else(|e| e.into_inner());
            let mut woken =
                table.set_retired(&token_hash, retired, |h| agents.contains_key(h), now);
            if proto >= 3 {
                woken.extend(table.set_routes(
                    &token_hash,
                    routes.0,
                    routes.1,
                    self.config.route_lease_ttl,
                    now,
                ));
            } else {
                // Clear any stale v3 routes owned by this token if a protocol < 3 peer takes over.
                table.clear_routes_only(&token_hash);
                woken.extend(table.wake_hash(&token_hash));
            }
            (replaced, woken)
        };
        if let Some(old) = replaced {
            old.cut(4000, "Replaced by a newer connection");
        }
        wake(woken);
        Ok(())
    }

    /// Replaces `owner`'s routes and revocations only if `current` is still the active
    /// connection for `owner`, preventing a replaced connection's trailing `Frame::Routes`
    /// from overwriting the replacement's routing table.
    pub(super) fn set_routes_if_current(
        &self,
        owner: &str,
        current: &Arc<Agent>,
        routes: Vec<String>,
        revoked: Vec<String>,
    ) -> bool {
        let woken = {
            let agents = self.agents.lock().unwrap_or_else(|e| e.into_inner());
            if !agents.get(owner).is_some_and(|a| Arc::ptr_eq(a, current)) {
                return false;
            }
            let mut table = self.routes.lock().unwrap_or_else(|e| e.into_inner());
            table.set_routes(
                owner,
                routes,
                revoked,
                self.config.route_lease_ttl,
                std::time::Instant::now(),
            )
        };
        wake(woken);
        true
    }

    /// Atomically removes `owner` and clears its live routes if `current` is still registered.
    pub(super) fn disconnect_agent(&self, owner: &str, current: &Arc<Agent>) {
        let mut agents = self.agents.lock().unwrap_or_else(|e| e.into_inner());
        if agents.get(owner).is_some_and(|a| Arc::ptr_eq(a, current)) {
            agents.remove(owner);
            let mut table = self.routes.lock().unwrap_or_else(|e| e.into_inner());
            table.clear_agent(owner);
        }
    }

    /// Resolves a phone's route hash to its online agent, a refusal code, or a targeted waiter
    /// registered atomically under the route lock so no publication can slip between check and wait.
    fn resolve_or_wait(&self, hash: &str) -> ResolveStep {
        let agents = self.agents.lock().unwrap_or_else(|e| e.into_inner());
        let mut table = self.routes.lock().unwrap_or_else(|e| e.into_inner());
        match table.lookup(hash) {
            routes::RouteHit::Active(owner) => agents
                .get(&owner)
                .cloned()
                .map_or(ResolveStep::NotFound, ResolveStep::Agent),
            routes::RouteHit::Revoked => {
                ResolveStep::Refuse(close::UNPAIRED, "Unpaired by its machine")
            }
            routes::RouteHit::Retired => {
                ResolveStep::Refuse(close::UNKNOWN_MACHINE, "Machine has a new code; pair again")
            }
            routes::RouteHit::None => {
                if let Some(agent) = agents.get(hash).filter(|a| a.proto < 3).cloned() {
                    return ResolveStep::Agent(agent);
                }
                if agents.values().any(|a| a.proto >= 3) {
                    if let Some((id, rx)) = table.register_waiter(hash.to_owned()) {
                        return ResolveStep::Wait(id, rx);
                    }
                }
                ResolveStep::NotFound
            }
        }
    }

    fn cancel_waiter(&self, hash: &str, id: u64) {
        let mut table = self.routes.lock().unwrap_or_else(|e| e.into_inner());
        table.cancel_waiter(hash, id);
    }

    /// Ask every connected machine and phone to reconnect after a graceful relay stop.
    fn shutdown_all(&self) {
        let agents: Vec<Arc<Agent>> = self
            .agents
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        for agent in agents {
            agent.cut(close::MACHINE_GONE, "Relay shutting down");
            let gone: Vec<_> = agent.sockets().drain().map(|(_, b)| b).collect();
            for b in gone {
                let _ = b
                    .cut
                    .send(Some((close::MACHINE_GONE, "Relay shutting down".into())));
            }
        }
    }
}

pub(super) struct Agent {
    pub(super) out: mpsc::UnboundedSender<Out>,
    /// Preemptively ends this machine's connection (replaced or shutdown) without waiting behind
    /// queued frames or a stalled TCP write.
    pub(super) cut: watch::Sender<Option<(u16, &'static str)>>,
    /// Room in the send buffer, in bytes; phones take some before queueing a message.
    pub(super) room: Arc<Semaphore>,
    /// Concurrency cap enforced atomically at HTTP upgrade (`max_sockets_per_agent`).
    pub(super) socket_slots: Arc<Semaphore>,
    pub(super) sockets: Mutex<HashMap<String, Bridge>>,
    pub(super) next: AtomicU64,
    pub(super) proto: u32,
}

pub(super) enum Out {
    Msg(Message, Option<OwnedSemaphorePermit>),
}

pub(super) struct Bridge {
    pub(super) to_phone: mpsc::UnboundedSender<Message>,
    pub(super) behind: Arc<AtomicUsize>,
    /// Ends the phone's socket now, without waiting for what it has not read.
    pub(super) cut: watch::Sender<Option<(u16, String)>>,
    pub(super) opened: bool,
    /// Signals `phone::run_phone` once `Frame::Wopened` arrives so it flushes pre-open frames.
    pub(super) opened_tx: watch::Sender<bool>,
    /// Handle to abort the `register_timeout` task as soon as `Wopened` or teardown occurs.
    pub(super) open_timeout: Option<tokio::task::AbortHandle>,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        if let Some(handle) = self.open_timeout.take() {
            handle.abort();
        }
    }
}

impl Agent {
    pub(super) fn send(&self, frame: &Frame) {
        let _ = self
            .out
            .send(Out::Msg(Message::Text(frame.to_text().into()), None));
    }

    pub(super) fn cut(&self, code: u16, reason: &'static str) {
        let _ = self.cut.send(Some((code, reason)));
    }

    pub(super) fn sockets(&self) -> std::sync::MutexGuard<'_, HashMap<String, Bridge>> {
        self.sockets.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Passes a machine's message to its phone, cutting a phone that is too far behind.
    pub(super) fn to_phone(&self, id: &str, message: Message, limit: usize) {
        let mut sockets = self.sockets();
        let Some(b) = sockets.get(id) else { return };
        let n = queued_size(&message);
        if b.behind.fetch_add(n, Ordering::AcqRel).saturating_add(n) > limit {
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

    pub(super) fn close_phone(&self, id: &str, code: u16, reason: String) {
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

async fn agent_upgrade(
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
            agent::run_agent(relay, socket).await;
            drop(slot);
        })
}

struct WaiterGuard<'a> {
    relay: &'a Relay,
    hash: &'a str,
    id: u64,
    armed: bool,
}

impl Drop for WaiterGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.relay.cancel_waiter(self.hash, self.id);
        }
    }
}

async fn phone_upgrade(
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
    let deadline = tokio::time::Instant::now() + ROUTE_WAIT;
    let agent = loop {
        match relay.resolve_or_wait(&hash) {
            ResolveStep::Agent(agent) => break agent,
            ResolveStep::Refuse(code, why) => {
                // A token its machine replaced or unpaired: say so with a close code, which a
                // phone's WebSocket reports where an HTTP status before the upgrade is lost.
                return ws.on_upgrade(move |mut socket| async move {
                    let _ = deliver(&mut socket, close(code, why), CONTROL_WRITE_TIMEOUT).await;
                    drop(slot);
                });
            }
            ResolveStep::NotFound => return StatusCode::BAD_GATEWAY.into_response(),
            ResolveStep::Wait(id, rx) => {
                let mut guard = WaiterGuard {
                    relay: &relay,
                    hash: &hash,
                    id,
                    armed: true,
                };
                match tokio::time::timeout_at(deadline, rx).await {
                    Ok(Ok(())) => {
                        guard.armed = false;
                    }
                    _ => return StatusCode::BAD_GATEWAY.into_response(),
                }
            }
        }
    };
    // Acquire the per-agent socket permit atomically before upgrade to prevent TOCTOU.
    let Ok(socket_permit) = agent.socket_slots.clone().try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let rest = rest.to_owned();
    ws.max_message_size(PHONE_MAX_MESSAGE)
        .max_frame_size(PHONE_MAX_MESSAGE)
        .on_upgrade(move |socket| async move {
            phone::run_phone(relay, agent, rest, socket).await;
            drop(socket_permit);
            drop(slot);
        })
}

/// A phone's message as it travels on its machine's socket.
pub(super) fn bridged(id: &str, m: Message, proto: u32) -> Message {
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

pub(super) fn size(m: &Message) -> usize {
    match m {
        Message::Text(t) => t.len(),
        Message::Binary(b) => b.len(),
        _ => 0,
    }
}

/// Memory accounting size for a queued frame: enforces a minimum overhead so 0-byte frames
/// still advance slow-consumer and queue backpressure bounds.
pub(super) fn queued_size(m: &Message) -> usize {
    size(m).max(QUEUED_FRAME_OVERHEAD)
}

/// Effective per-agent send-buffer permit ceiling, clamped to `>= 1` so `agent_buffer == 0`
/// never panics in `clamp(1, ..)` or creates a permanently locked 0-permit semaphore.
pub(super) fn agent_room_limit(agent_buffer: usize) -> usize {
    agent_buffer.clamp(1, Semaphore::MAX_PERMITS.min(u32::MAX as usize))
}

pub(super) fn close(code: u16, reason: &str) -> Message {
    Message::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }))
}

/// Compares digests, not the keys: how long `==` takes then says nothing about how much
/// of a guessed key is right.
pub(super) fn same_key(want: &str, got: Option<&str>) -> bool {
    got.is_some_and(|got| wire::token_hash(got) == wire::token_hash(want))
}

/// Close codes a peer may set: normal, or the application range.
pub(super) fn sanitize(code: Option<u16>) -> u16 {
    code.filter(|c| matches!(c, 1000 | 3000..=4999))
        .unwrap_or(1000)
}

/// Sends one message, giving up once the peer has taken nothing for `limit`. A peer that
/// stops reading fills its TCP window and a plain `send` would wait forever, and with it
/// the socket's slot, its buffer and the ping that would have noticed.
pub(super) async fn deliver<S>(sink: &mut S, m: Message, limit: Duration) -> bool
where
    S: futures_util::Sink<Message> + Unpin,
{
    matches!(tokio::time::timeout(limit, sink.send(m)).await, Ok(Ok(())))
}

/// Resolves once the phone is cut; a bridge dropped without cutting is not a cut.
pub(super) async fn was_cut(rx: &mut watch::Receiver<Option<(u16, String)>>) -> (u16, String) {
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

/// Resolves once an agent cut signal fires; a dropped sender without a cut never resolves.
pub(super) async fn was_cut_static(
    rx: &mut watch::Receiver<Option<(u16, &'static str)>>,
) -> (u16, &'static str) {
    let why = rx.wait_for(Option::is_some).await.ok().and_then(|w| *w);
    match why {
        Some(why) => why,
        None => std::future::pending().await,
    }
}

pub(super) async fn wait_closed<T>(tx: &mpsc::UnboundedSender<T>) {
    tx.closed().await
}

#[cfg(test)]
mod tests;
