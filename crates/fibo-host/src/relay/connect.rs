use super::bridge::{Bridge, Serve};
use super::live::Live;
use super::{HANDSHAKE_LIMIT, MAX_PENDING_HANDSHAKES, MAX_SESSIONS, PING, RECHECK, SILENCE};
use crate::remote::Access;
use fibo_core::protocol::RemoteState;
use fibo_host::devices::{self, Device, Kind, Role};
use fibo_remote::{
    close,
    secure::{self, Code, RecvHalf, SendHalf},
    wire::{self, bin, Frame},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

enum Ended {
    /// Another process on this machine took over; this one leaves.
    Refused(String),
    /// The relay turned this machine away (a bad key, too old a relay): asked again only
    /// every [`REJECTED_WAIT`], or at once when the setting is saved again.
    Rejected(String),
    /// Another connection registered with this machine's code (4000). It may be another
    /// computer given the same code, or someone who read the code's hash off a proxy log
    /// (#69): either way leaving for good hands the code over, so it tries again later.
    Replaced,
    Lost(String),
}

/// How long a machine pushed off by another connection on its code waits before it takes
/// the code back. Long, so two computers sharing a code take turns for minutes at a time
/// instead of throwing each other off every second.
pub(super) const REPLACED_WAIT: Duration = Duration::from_secs(5 * 60);

/// How long a relay that turned this machine away waits before it is asked again: someone
/// may fix the key or upgrade the relay without touching this computer.
pub(super) const REJECTED_WAIT: Duration = Duration::from_secs(5 * 60);

/// Which process on this machine last dialed the relay for this runtime. Written before each
/// dial, so when the relay pushes one off (4000) it can tell a newer process here (a host
/// restarted beside an old child, say) from a connection elsewhere: the first it leaves to,
/// as it always did, the second it takes the code back from later.
fn owner_file(socket: &Path) -> std::path::PathBuf {
    socket.with_file_name("remote-relay.owner")
}

fn claim(socket: &Path) {
    let _ = std::fs::write(owner_file(socket), std::process::id().to_string());
}

/// Whether another live process on this machine dialed after this one. A build before 11-09
/// writes no owner: replaced by one, this process takes the code back in [`REPLACED_WAIT`]
/// and that build, on its 4000, leaves for good.
pub(super) fn taken_here(socket: &Path) -> bool {
    std::fs::read_to_string(owner_file(socket))
        .ok()
        .and_then(|t| t.trim().parse::<u32>().ok())
        .is_some_and(|pid| pid != std::process::id() && fibo_platform::process::exists(pid as i32))
}

/// What follows a connection that ended: give up, or how long to wait before the next one,
/// what to say meanwhile and as what state. `wait` is the backoff after a lost connection;
/// it starts over once one got registered.
fn after(
    ended: Ended,
    was_up: bool,
    wait: &mut Duration,
) -> io::Result<(Duration, String, RemoteState)> {
    match ended {
        Ended::Refused(why) => Err(io::Error::other(why)),
        Ended::Rejected(why) => {
            *wait = Duration::from_secs(1);
            let why = t!(
                "{why}。{v1} 分钟后再试；改好后可以在 设置 › 手机与远程 点「重新连接」",
                why,
                v1 = REJECTED_WAIT.as_secs() / 60
            );
            Ok((REJECTED_WAIT, why, RemoteState::Failed))
        }
        Ended::Replaced => {
            *wait = Duration::from_secs(1);
            let why = t!(
                "另一个连接用这台电脑的配对码连上了中继，把它顶了下来（同一个码在另一台电脑上，或码被别人拿到了），{v1} 分钟后再连",
                v1 = REPLACED_WAIT.as_secs() / 60
            );
            Ok((REPLACED_WAIT, why, RemoteState::Connecting))
        }
        Ended::Lost(why) => {
            if was_up {
                *wait = Duration::from_secs(1);
            }
            let now = *wait;
            *wait = (now * 2).min(Duration::from_secs(30));
            Ok((
                now,
                t!("{why}，{as_secs} 秒后重连", why, as_secs = now.as_secs()),
                RemoteState::Connecting,
            ))
        }
    }
}

pub(super) async fn stay_connected(
    base: &str,
    code: &Code,
    key: Option<String>,
    name: String,
    socket: &Path,
    live: &Live,
) -> io::Result<()> {
    let mut wait = Duration::from_secs(1);
    loop {
        let (ended, was_up) = connect(base, code, key.as_deref(), &name, socket, live).await;
        let (pause, again, state) = after(ended, was_up, &mut wait)?;
        eprintln!("fibo remote: 和中继断开：{again:?}");
        live.state(state, again);
        tokio::time::sleep(pause).await;
    }
}

/// One connection to the relay, until it ends; says whether it got registered.
async fn connect(
    base: &str,
    code: &Code,
    key: Option<&str>,
    name: &str,
    socket: &Path,
    live: &Live,
) -> (Ended, bool) {
    let hash = wire::token_hash(&code.token());
    // Nothing secret in the URL: proxies log it, and the hash is all it takes to register as
    // this machine (#69). The relay never read a query here; the hash goes in `Register`.
    let url = format!("{base}{}", wire::AGENT_PATH);
    claim(socket);
    let ws = match tokio::time::timeout(
        Duration::from_secs(20),
        tokio_tungstenite::connect_async(&url),
    )
    .await
    {
        Ok(Ok((ws, _))) => ws,
        Ok(Err(e)) => return (Ended::Lost(super::words::dial_failed(&e)), false),
        Err(_) => {
            return (
                Ended::Lost(t!("连中继超时：网络不通，或者中继没有回应").into()),
                false,
            )
        }
    };
    let (mut sink, mut stream) = ws.split();
    let mut paired = Paired::default();
    // Each phone reaches this machine by its own route; the list goes again on change.
    let mut sent = paired
        .load(socket)
        .map(|current| relay_routes(socket, current))
        .unwrap_or_default();
    let register = Frame::Register {
        routes: sent.0.clone(),
        revoked: sent.1.clone(),
        token_hash: hash,
        name: Some(name.into()),
        ver: Some(format!("fibo/{}", env!("CARGO_PKG_VERSION"))),
        key: key.map(Into::into),
        proto: Some(wire::PROTOCOL),
        retired: devices::retired(socket),
    };
    if let Err(e) = sink.send(Message::text(register.to_text())).await {
        return (Ended::Lost(super::words::dial_failed(&e)), false);
    }
    let mut refusal = None;
    let proto = loop {
        let m = tokio::time::timeout(Duration::from_secs(10), stream.next()).await;
        match m {
            Ok(Some(Ok(Message::Text(t)))) => match serde_json::from_str::<Frame>(&t) {
                Ok(Frame::Registered { proto }) => match wire::relay_too_old(proto) {
                    Some(old) => {
                        let why = t!(
                            "中继版本太旧（协议 {old}，这台 Fibo 要 {min} 以上）：请中继的维护者升级它",
                            old,
                            min = wire::MIN_RELAY
                        );
                        return (Ended::Rejected(why), false);
                    }
                    None => break proto.unwrap_or(1),
                },
                Ok(Frame::Error { message }) => refusal = Some(format!("{message:?}")),
                _ => (),
            },
            Ok(Some(Ok(Message::Close(f)))) => {
                let code = f.as_ref().map_or(1005, |f| u16::from(f.code));
                let why = refusal.unwrap_or_else(|| t!("中继关闭了连接（{code}）", code));
                // Bad key, bad token, or full: the same again soon would fail the same way.
                return match code {
                    4002 | 4003 | 4401 => {
                        (Ended::Rejected(super::words::refused(code, &why)), false)
                    }
                    _ => (Ended::Lost(why), false),
                };
            }
            Ok(Some(Ok(_))) => (),
            Ok(Some(Err(e))) => return (Ended::Lost(super::words::dial_failed(&e)), false),
            Ok(None) => return (Ended::Lost(t!("中继断开").into()), false),
            Err(_) => return (Ended::Lost(t!("中继没有回应注册").into()), false),
        }
    };
    eprintln!("fibo remote: 已连上中继 {base:?}");
    live.state(RemoteState::Connected, String::new());

    // Split control and data lanes: control frames (Wopened, Wclose, Routes, handshake answers,
    // Pings) preempt queued bridge DATA chunks, and every sink.send is bounded by SILENCE so a
    // half-open TCP socket cannot hang the writer forever. Each session's own window
    // (`secure::WINDOW` unacknowledged) bounds its data lane.
    let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel::<Message>();
    let (data_tx, mut data_rx) = mpsc::unbounded_channel::<Message>();
    let mut writer = tokio::spawn(async move {
        let mut tick = tokio::time::interval(PING);
        tick.tick().await;
        loop {
            let next = tokio::select! {
                biased;
                m = ctrl_rx.recv() => match m {
                    Some(m) => m,
                    None => break,
                },
                _ = tick.tick() => Message::Ping(Default::default()),
                m = data_rx.recv() => match m {
                    Some(m) => m,
                    None => break,
                },
            };
            match tokio::time::timeout(SILENCE, sink.send(next)).await {
                Ok(Ok(())) => (),
                _ => break,
            }
        }
    });

    let mut sessions: HashMap<String, Session> = HashMap::new();
    let log = devices::log_file(socket);
    let mut recheck = tokio::time::interval(RECHECK);
    let mut deadline = tokio::time::Instant::now() + SILENCE;
    let ended = loop {
        let m = tokio::select! {
            m = tokio::time::timeout_at(deadline, stream.next()) => m,
            _ = &mut writer => break Ended::Lost(t!("中继发送连接已结束").into()),
            // A phone paired or unpaired since is told to the relay; an unpaired one on
            // now is dropped within RECHECK, and one that never finishes its handshake
            // within HANDSHAKE_LIMIT, including proof of the channel key afterward.
            _ = recheck.tick() => {
                let current = paired.load(socket).ok();
                if let Some(devices) = current {
                    let routes = relay_routes(socket, devices);
                    if routes != sent {
                        sent = routes;
                        let (routes, revoked) = sent.clone();
                        let _ = ctrl_tx.send(Message::text(Frame::Routes { routes, revoked }.to_text()));
                    }
                }
                let gone: Vec<(String, Dropped)> = sessions
                    .iter()
                    .filter_map(|(id, s)| match s {
                        Session::Open { device, role, since, .. } => {
                            current
                                .and_then(|devices| dropped(devices, device, *role, *since))
                                .map(|why| (id.clone(), why))
                        }
                        Session::AwaitingProof { device, since, deadline, .. } => {
                            current
                                .and_then(|devices| dropped(devices, &device.id, device.role, *since))
                                .or_else(|| {
                                    (tokio::time::Instant::now() >= *deadline)
                                        .then_some(Dropped::Handshake)
                                })
                                .map(|why| (id.clone(), why))
                        }
                        Session::Pairing(_, at) => (at.elapsed() > HANDSHAKE_LIMIT)
                            .then(|| (id.clone(), Dropped::Handshake)),
                    })
                    .collect();
                for (id, why) in gone {
                    // Tell the phone why before the session ends and says only "done".
                    let (code, reason) = why.close();
                    close(&ctrl_tx, &id, code, reason).await;
                    if let Some(Session::Open { device, .. }) = sessions.remove(&id) {
                        live.left(&id);
                        eprintln!("fibo remote: 设备 {device:?} {}", why.label());
                        devices::log(
                            &log,
                            json!({ "event": "dropped", "device": device, "why": reason }),
                        );
                    }
                }
                continue;
            }
        };
        let m = match m {
            Err(_) => break Ended::Lost(t!("中继很久没有消息").into()),
            Ok(None) => break Ended::Lost(t!("中继断开").into()),
            Ok(Some(Err(e))) => break Ended::Lost(super::words::dial_failed(&e)),
            Ok(Some(Ok(m))) => m,
        };
        deadline = tokio::time::Instant::now() + SILENCE;
        // A phone's message: a binary frame, or JSON with base64 on a protocol-1 relay.
        let phone = match &m {
            Message::Binary(b) => match wire::decode(b) {
                Some((bin::WBIN, id, payload)) => Some((id.to_owned(), payload.to_vec())),
                _ => continue,
            },
            Message::Text(t) => match serde_json::from_str::<Frame>(t) {
                Ok(Frame::Wmsg { id, b: Some(b), .. }) => {
                    use base64::Engine;
                    match base64::engine::general_purpose::STANDARD.decode(b) {
                        Ok(b) => Some((id, b)),
                        Err(_) => continue,
                    }
                }
                _ => None,
            },
            _ => None,
        };
        if let Some((id, payload)) = phone {
            let payload = &payload[..];
            let next = match sessions.remove(&id) {
                Some(Session::Pairing(device, _)) => {
                    let Ok(current) = paired.load(socket) else {
                        close(&ctrl_tx, &id, close::NORMAL, "pairing state unavailable").await;
                        continue;
                    };
                    let known = current
                        .iter()
                        .find(|d| d.id == device && !d.pairing_expired(devices::now()))
                        .cloned();
                    // Verify the Noise handshake before checking kick cooldown so an
                    // unauthenticated caller cannot probe cooling status.
                    let answered = known.as_ref().and_then(|d| {
                        let key = d.key()?;
                        secure::respond_split(&key, payload).ok().map(|r| (d, r))
                    });
                    match answered {
                        Some((d, _)) if d.cooling(devices::now_ms()) => {
                            close(
                                &ctrl_tx,
                                &id,
                                close::KICKED,
                                "disconnected; try in 5 minutes",
                            )
                            .await;
                            None
                        }
                        // Only the record decides a native session, and only with full
                        // control: a computer turned down to less is refused, not served
                        // the phone protocol it never asked for.
                        Some((d, _)) if d.kind == Kind::Computer && d.role != Role::Full => {
                            eprintln!("fibo remote: 电脑 {:?} 不是完全控制，已拒绝", d.name);
                            devices::log(
                                &log,
                                json!({ "event": "refused", "device": d.id, "why": "computer without full control" }),
                            );
                            close(
                                &ctrl_tx,
                                &id,
                                close::UNPAIRED,
                                "computer needs full control",
                            )
                            .await;
                            None
                        }
                        Some((d, (mut send, recv, answer))) => {
                            if ctrl_tx.send(to_phone(proto, &id, &answer)).is_err() {
                                break Ended::Lost(t!("写不进中继").into());
                            }
                            // A computer is told first where it has arrived, as `ssh` asks.
                            // Defer Bridge/FD/thread creation until the peer proves channel-key
                            // possession with its first encrypted transport frame.
                            let mut initial_credit = 0;
                            if d.kind == Kind::Computer {
                                let about = super::computer::about(socket);
                                match send.data(&about) {
                                    Ok(sealed) => {
                                        initial_credit = about.len() as u64;
                                        let _ = ctrl_tx.send(to_phone(proto, &id, &sealed));
                                    }
                                    Err(e) => eprintln!("fibo remote: 电脑 {id:?}：{e:?}"),
                                }
                            }
                            Some(Session::AwaitingProof {
                                send,
                                recv,
                                device: d.clone(),
                                since: devices::now_ms(),
                                deadline: tokio::time::Instant::now() + HANDSHAKE_LIMIT,
                                initial_credit,
                            })
                        }
                        None => {
                            eprintln!("fibo remote: 设备 {device:?} 没有配对或密钥不对，已拒绝");
                            devices::log(&log, json!({ "event": "refused", "device": device }));
                            close(&ctrl_tx, &id, close::UNPAIRED, "not paired").await;
                            None
                        }
                    }
                }
                Some(Session::AwaitingProof {
                    send,
                    mut recv,
                    device,
                    since,
                    initial_credit,
                    ..
                }) => match recv.open(payload) {
                    Err(e) => {
                        eprintln!("fibo remote: 手机 {id:?} 断开：{e:?}");
                        close(&ctrl_tx, &id, close::BAD_MESSAGE, "bad message").await;
                        None
                    }
                    Ok(opened) => {
                        let Ok(current) = paired.load(socket) else {
                            close(&ctrl_tx, &id, close::NORMAL, "pairing state unavailable").await;
                            continue;
                        };
                        if let Some(why) = dropped(current, &device.id, device.role, since) {
                            let (code, reason) = why.close();
                            close(&ctrl_tx, &id, code, reason).await;
                            continue;
                        }
                        if current
                            .iter()
                            .find(|d| d.id == device.id)
                            .is_some_and(|d| d.cooling(devices::now_ms()))
                        {
                            close(
                                &ctrl_tx,
                                &id,
                                close::KICKED,
                                "disconnected; try in 5 minutes",
                            )
                            .await;
                            continue;
                        }
                        if open_count(&sessions) >= MAX_SESSIONS {
                            close(&ctrl_tx, &id, close::NORMAL, "too many phones").await;
                            continue;
                        }
                        let needs_confirm = current
                            .iter()
                            .find(|d| d.id == device.id)
                            .is_some_and(|d| d.pairing_expires.is_some());
                        if needs_confirm {
                            if devices::confirm_pairing(socket, &device.id).is_err() {
                                close(&ctrl_tx, &id, close::NORMAL, "pairing state unavailable")
                                    .await;
                                continue;
                            }
                            let _ = paired.load(socket);
                        }
                        let serve = match device.kind {
                            Kind::Phone => Serve::Phone(Access {
                                role: device.role,
                                device: Some((device.id.clone(), device.name.clone())),
                                relay: Some(live.relay().to_owned()),
                                log: Some(log.clone()),
                                observer: Some(live.observer(&id)),
                            }),
                            Kind::Computer => Serve::Native,
                        };
                        let bridge = match Bridge::start(
                            &id,
                            send,
                            recv,
                            initial_credit,
                            data_tx.clone(),
                            socket,
                            proto,
                            serve,
                        ) {
                            Ok(bridge) => bridge,
                            Err(e) => {
                                eprintln!("fibo remote: 手机 {id:?} 无法启动会话：{e:?}");
                                close(&ctrl_tx, &id, close::NORMAL, "session unavailable").await;
                                continue;
                            }
                        };
                        if let Err(e) = bridge.deliver(opened) {
                            eprintln!("fibo remote: 手机 {id:?} 断开：{e:?}");
                            close(&ctrl_tx, &id, close::BAD_MESSAGE, "bad message").await;
                            continue;
                        }
                        eprintln!(
                            "fibo remote: 「{:?}」已连上（{}）",
                            device.name,
                            device.role.label()
                        );
                        devices::log(
                            &log,
                            json!({ "event": "connected", "device": device.id, "name": device.name, "role": device.role, "kind": device.kind }),
                        );
                        live.joined(&id, &device.id);
                        Some(Session::Open {
                            bridge,
                            device: device.id,
                            role: device.role,
                            since,
                        })
                    }
                },
                Some(Session::Open {
                    bridge,
                    device,
                    role,
                    since,
                }) => match bridge.receive(payload) {
                    Ok(()) => Some(Session::Open {
                        bridge,
                        device,
                        role,
                        since,
                    }),
                    Err(e) => {
                        eprintln!("fibo remote: 手机 {id:?} 断开：{e:?}");
                        live.left(&id);
                        close(&ctrl_tx, &id, close::BAD_MESSAGE, "bad message").await;
                        None
                    }
                },
                None => None,
            };
            if let Some(s) = next {
                sessions.insert(id, s);
            }
            continue;
        }
        match m {
            Message::Text(t) => match serde_json::from_str::<Frame>(&t) {
                Ok(Frame::Wopen { id, path }) => {
                    let ours = path.split('?').next() == Some(wire::MOORING_PATH);
                    // The relay picks the id. Every message to this phone carries it in a
                    // binary frame, so one that does not fit never becomes a session.
                    let reply = if id.len() > wire::MAX_ID_LEN {
                        Frame::Werr {
                            id,
                            message: "id too long".into(),
                        }
                    } else if !ours {
                        Frame::Werr {
                            id,
                            message: "not found".into(),
                        }
                    } else if pending_count(&sessions) >= MAX_PENDING_HANDSHAKES
                        || open_count(&sessions) >= MAX_SESSIONS
                    {
                        Frame::Werr {
                            id,
                            message: "too many phones".into(),
                        }
                    } else {
                        sessions.insert(
                            id.clone(),
                            Session::Pairing(query(&path, "d"), tokio::time::Instant::now()),
                        );
                        Frame::Wopened { id }
                    };
                    let _ = ctrl_tx.send(Message::text(reply.to_text()));
                }
                Ok(Frame::Wclose { id, .. }) => {
                    if let Some(Session::Open { device, .. }) = sessions.remove(&id) {
                        live.left(&id);
                        eprintln!("fibo remote: 设备 {device:?} 已离开");
                        devices::log(&log, json!({ "event": "left", "device": device }));
                    }
                }
                // Text messages from a phone are not part of this protocol.
                Ok(Frame::Wmsg { id, s: Some(_), .. }) => {
                    if let Some(Session::Open { .. }) = sessions.remove(&id) {
                        live.left(&id);
                    }
                    close(&ctrl_tx, &id, close::BAD_MESSAGE, "binary only").await;
                }
                Ok(Frame::Hreq { id }) => {
                    let head = Frame::Hres {
                        id: id.clone(),
                        status: 404,
                        headers: Default::default(),
                    };
                    let _ = ctrl_tx.send(Message::text(head.to_text()));
                    let _ = ctrl_tx.send(Message::text(Frame::Hend { id }.to_text()));
                }
                _ => (),
            },
            Message::Close(f) => {
                let code = f.as_ref().map_or(1005, |f| u16::from(f.code));
                break match code {
                    4000 if taken_here(socket) => Ended::Refused(
                        t!("这台电脑上另一个连接中继的进程接管了，这一个退出").into(),
                    ),
                    4000 => Ended::Replaced,
                    _ => Ended::Lost(t!("中继关闭了连接（{code}）", code)),
                };
            }
            _ => (),
        }
    };
    // Dropping a bridge ends its session.
    drop(sessions);
    drop(ctrl_tx);
    drop(data_tx);
    writer.abort();
    (ended, true)
}

/// A message to one phone, in the form the relay speaks.
pub(super) fn to_phone(proto: u32, id: &str, bytes: &[u8]) -> Message {
    if proto >= 2 {
        return Message::binary(wire::encode(bin::WBIN, id, bytes));
    }
    use base64::Engine;
    let b = base64::engine::general_purpose::STANDARD.encode(bytes);
    Message::text(
        Frame::Wmsg {
            id: id.into(),
            s: None,
            b: Some(b),
        }
        .to_text(),
    )
}

async fn close(out: &mpsc::UnboundedSender<Message>, id: &str, code: u16, reason: &str) {
    let frame = Frame::Wclose {
        id: id.into(),
        code: Some(code),
        reason: Some(reason.into()),
    };
    let _ = out.send(Message::text(frame.to_text()));
}

fn pending_count(sessions: &HashMap<String, Session>) -> usize {
    sessions
        .values()
        .filter(|s| !matches!(s, Session::Open { .. }))
        .count()
}

fn open_count(sessions: &HashMap<String, Session>) -> usize {
    sessions
        .values()
        .filter(|s| matches!(s, Session::Open { .. }))
        .count()
}

enum Session {
    /// Opened by the device the path names; its first message is its half of the handshake.
    /// When it opened: one that never finishes is closed after `HANDSHAKE_LIMIT`.
    Pairing(String, tokio::time::Instant),
    /// Handshake answered, waiting for the peer's first encrypted transport frame before
    /// allocating a bridge, sockets, threads, or confirming pairing.
    AwaitingProof {
        send: SendHalf,
        recv: RecvHalf,
        device: Device,
        since: u64,
        deadline: tokio::time::Instant,
        initial_credit: u64,
    },
    Open {
        bridge: Bridge,
        device: String,
        /// The role it connected with; a change drops the session.
        role: Role,
        /// Unix milliseconds; a "disconnect now" after it drops the session.
        since: u64,
    },
}

/// Why an open session ends before the phone leaves; each has its own close code, since
/// the phone does something different for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dropped {
    /// No longer paired: only a new pairing helps.
    Unpaired,
    /// "Disconnect" on the computer: still paired, may come back.
    Kicked,
    /// A new role: connecting again gives it.
    RoleChanged,
    /// Opened but never finished its handshake within HANDSHAKE_LIMIT.
    Handshake,
}

impl Dropped {
    fn close(self) -> (u16, &'static str) {
        match self {
            Dropped::Unpaired => (close::UNPAIRED, "unpaired"),
            Dropped::Kicked => (close::KICKED, "disconnected"),
            Dropped::RoleChanged => (close::ROLE_CHANGED, "role changed"),
            // A plain close (the relay passes only 1000 and 3000–4999 on): a real phone
            // that was merely slow retries later.
            Dropped::Handshake => (1000, "handshake timeout"),
        }
    }
    fn label(self) -> &'static str {
        match self {
            Dropped::Unpaired => t!("被取消配对"),
            Dropped::Kicked => t!("被电脑断开"),
            Dropped::RoleChanged => t!("改了权限，断开等它重连"),
            Dropped::Handshake => t!("没在时限内完成握手，已断开"),
        }
    }
}

/// Whether a session the device opened at `since` (ms) with `role` must end now.
fn dropped(now: &[Device], device: &str, role: Role, since: u64) -> Option<Dropped> {
    let Some(d) = now.iter().find(|d| d.id == device) else {
        return Some(Dropped::Unpaired);
    };
    if d.pairing_expired(devices::now()) {
        Some(Dropped::Unpaired)
    } else if d.kicked >= since {
        Some(Dropped::Kicked)
    } else if d.role != role {
        Some(Dropped::RoleChanged)
    } else {
        None
    }
}

/// A revocation is published only once the device table no longer contains its route.
fn relay_routes(socket: &Path, paired: &[Device]) -> (Vec<String>, Vec<String>) {
    let mut revoked = devices::revoked(socket);
    if !revoked.is_empty() {
        let paired_routes: HashSet<_> = paired.iter().filter_map(Device::route_hash).collect();
        revoked.retain(|route| !paired_routes.contains(route));
        let older = revoked.len().saturating_sub(wire::MAX_ROUTES);
        revoked.drain(..older);
    }
    (devices::routes(paired), revoked)
}

/// The paired devices, read again only when their file changed.
#[derive(Default)]
struct Paired {
    stamp: Option<(std::time::SystemTime, u64)>,
    devices: Vec<Device>,
}
impl Paired {
    fn load(&mut self, socket: &Path) -> io::Result<&[Device]> {
        let stamp = std::fs::metadata(socket.with_file_name("remote-devices.json"))
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        if stamp.is_none() || stamp != self.stamp {
            // A broken read cannot confirm a revocation. Keep the last successful
            // snapshot and retry the read at the next check.
            self.devices = devices::load_for_update(socket)?;
            self.stamp = stamp;
        }
        Ok(&self.devices)
    }
}

/// `name`'s value in a path's query, or empty.
fn query(path: &str, name: &str) -> String {
    path.split_once('?')
        .map(|(_, q)| q)
        .unwrap_or_default()
        .split('&')
        .find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_default()
        .to_owned()
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
