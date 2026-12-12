use super::*;
use axum::extract::ws::{Message, WebSocket};
use futures_util::StreamExt;
use std::time::Instant;

async fn refuse_agent<S>(sink: &mut S, code: u16, message: &'static str)
where
    S: futures_util::Sink<Message> + Unpin,
{
    let error = Frame::Error {
        message: message.into(),
    };
    let _ = deliver(
        sink,
        Message::Text(error.to_text().into()),
        CONTROL_WRITE_TIMEOUT,
    )
    .await;
    let _ = deliver(sink, close(code, message), CONTROL_WRITE_TIMEOUT).await;
}

async fn close_agent_sink<S>(sink: &mut S, code: u16, reason: &'static str, budget: Duration)
where
    S: futures_util::Sink<Message> + Unpin,
{
    let _ = tokio::time::timeout(budget, async {
        if sink.send(close(code, reason)).await.is_ok() {
            let _ = sink.close().await;
        }
    })
    .await;
}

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
                None
            };
            if let Some((code, message)) = refuse {
                refuse_agent(&mut sink, code, message).await;
                return;
            }
            let retired: Vec<String> = retired
                .into_iter()
                .filter(|h| wire::is_token_hash(h) && *h != token_hash)
                .take(wire::MAX_RETIRED)
                .collect();
            (
                token_hash,
                proto.filter(|&p| p >= 2).map_or(1, |p| {
                    if p > wire::PROTOCOL {
                        wire::MIN_RELAY
                    } else {
                        p
                    }
                }),
                retired,
                (routes, revoked),
            )
        }
        _ => return,
    };

    let (out, mut outbox) = mpsc::unbounded_channel();
    let (cut, cut_rx) = watch::channel(None);
    let agent = Arc::new(Agent {
        out,
        cut,
        room: Arc::new(Semaphore::new(agent_room_limit(config.agent_buffer))),
        socket_slots: Arc::new(Semaphore::new(config.max_sockets_per_agent)),
        sockets: Mutex::default(),
        next: AtomicU64::new(1),
        proto,
    });
    if let Err((code, message)) =
        relay.register_agent(token_hash.clone(), agent.clone(), proto, retired, routes)
    {
        refuse_agent(&mut sink, code, message).await;
        return;
    }
    agent.send(&Frame::Registered { proto: Some(proto) });
    if let Some(push) = config.service(proto) {
        agent.send(&push.ready());
    }

    let meter = config.usage.meter(&token_hash);
    let seen = Arc::new(Mutex::new(Instant::now()));
    let ping = config.ping;
    let mut writer_cut = cut_rx.clone();
    let mut writer = {
        let (seen, meter) = (seen.clone(), meter.clone());
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(ping);
            tick.tick().await;
            loop {
                tokio::select! {
                    biased;
                    (code, reason) = was_cut_static(&mut writer_cut) => {
                        close_agent_sink(&mut sink, code, reason, CONTROL_WRITE_TIMEOUT).await;
                        break;
                    }
                    next = outbox.recv() => match next {
                        Some(Out::Msg(m, _permit)) => {
                            meter.to_machine(size(&m));
                            let sent = tokio::select! {
                                biased;
                                (code, reason) = was_cut_static(&mut writer_cut) => {
                                    close_agent_sink(
                                        &mut sink,
                                        code,
                                        reason,
                                        Duration::from_millis(200),
                                    )
                                    .await;
                                    false
                                }
                                sent = deliver(&mut sink, m, ping * 2) => sent,
                            };
                            if !sent {
                                break;
                            }
                        }
                        None => break,
                    },
                    _ = tick.tick() => {
                        let silent = seen.lock().map(|s| s.elapsed()).unwrap_or_default();
                        if silent > ping * 2 {
                            break;
                        }
                        let pinged = tokio::select! {
                            biased;
                            (code, reason) = was_cut_static(&mut writer_cut) => {
                                close_agent_sink(
                                    &mut sink,
                                    code,
                                    reason,
                                    Duration::from_millis(200),
                                )
                                .await;
                                false
                            }
                            sent = deliver(&mut sink, Message::Ping(Default::default()), ping * 2) => sent,
                        };
                        if !pinged {
                            break;
                        }
                    }
                }
            }
        })
    };

    let limit = config.phone_buffer;
    let mut reader_cut = cut_rx;
    let mut cut_ended = false;
    loop {
        let next = tokio::select! {
            biased;
            _ = was_cut_static(&mut reader_cut) => {
                cut_ended = true;
                break;
            }
            // The writer ended: gone silent or the socket broke.
            _ = wait_closed(&agent.out) => break,
            m = stream.next() => m,
        };
        let Some(Ok(m)) = next else { break };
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
                            if let Some(handle) = b.open_timeout.take() {
                                handle.abort();
                            }
                            let _ = b.opened_tx.send(true);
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
                    if !relay.set_routes_if_current(&token_hash, &agent, routes, revoked) {
                        cut_ended = true;
                        break;
                    }
                }
                Ok(Frame::Push { delivery }) => {
                    if let Some(push) = config.service(proto) {
                        push.dispatch(&relay, &agent, &token_hash, delivery);
                    }
                }
                Ok(Frame::PushCancel { notice }) => {
                    if let Some(push) = config.service(proto) {
                        push.cancel(&relay, &agent, &token_hash, &notice);
                    }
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

    relay.disconnect_agent(&token_hash, &agent);
    // Phones redial instead of talking into a dead tunnel.
    let gone: Vec<_> = agent.sockets().drain().map(|(_, b)| b).collect();
    for b in gone {
        let _ = b
            .cut
            .send(Some((close::MACHINE_GONE, "Machine disconnected".into())));
    }
    if cut_ended {
        if tokio::time::timeout(
            CONTROL_WRITE_TIMEOUT + Duration::from_millis(250),
            &mut writer,
        )
        .await
        .is_err()
        {
            writer.abort();
        }
    } else {
        writer.abort();
    }
}
