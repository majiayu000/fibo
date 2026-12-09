use super::*;
use axum::extract::ws::{Message, WebSocket};
use futures_util::StreamExt;
use std::time::Instant;

pub(super) async fn run_agent(relay: Arc<Relay>, socket: WebSocket) {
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
                let _ = deliver(
                    &mut sink,
                    Message::Text(error.to_text().into()),
                    CONTROL_WRITE_TIMEOUT,
                )
                .await;
                let _ = deliver(&mut sink, close(code, message), CONTROL_WRITE_TIMEOUT).await;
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
        socket_slots: Arc::new(Semaphore::new(config.max_sockets_per_agent)),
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
                            let _ = tokio::time::timeout(CONTROL_WRITE_TIMEOUT, sink.close()).await;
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
                            for (m, permit) in b.pending.drain(..) {
                                let _ = agent.out.send(Out::Msg(bridged(&id, m, proto), permit));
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
