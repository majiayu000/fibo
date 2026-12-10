use super::*;
use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use std::time::Instant;

pub(super) async fn run_phone(
    relay: Arc<Relay>,
    agent: Arc<Agent>,
    path: String,
    socket: WebSocket,
) {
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
    let mut writer = {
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
                        let _ = tokio::time::timeout(Duration::from_millis(200), sink.close()).await;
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
                        if silent > ping * 2 {
                            break;
                        }
                        let pinged = tokio::select! {
                            biased;
                            _ = was_cut(&mut writer_cut) => false,
                            sent = deliver(&mut sink, Message::Ping(Default::default()), ping * 2) => sent,
                        };
                        if !pinged {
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
        // Acquire agent send-buffer backpressure before queueing (even pre-`wopened`) so
        // pre-open messages cannot bypass `agent.room` when flushed on `wopened`.
        let want = n.clamp(1, relay.config.agent_buffer) as u32;
        let permit = tokio::select! {
            p = agent.room.clone().acquire_many_owned(want) => p.ok(),
            _ = was_cut(&mut cut_rx) => break,
            _ = writer_ended.wait_for(|done| *done) => {
                code = 1006;
                break;
            }
        };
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
                b.pending.push((m, permit));
                continue;
            }
        }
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
    // Bound writer teardown so a stalled peer socket never holds `slot` or `socket_permit`.
    if tokio::time::timeout(CONTROL_WRITE_TIMEOUT, &mut writer)
        .await
        .is_err()
    {
        writer.abort();
    }
}
