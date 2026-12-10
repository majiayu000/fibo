use super::*;
use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use std::collections::VecDeque;
use std::time::Instant;

enum ForwardStop {
    Cut,
    WriterEnded,
}

async fn forward_to_agent(
    agent: &Agent,
    id: &str,
    m: Message,
    max_room: usize,
    cut_rx: &mut watch::Receiver<Option<(u16, String)>>,
    writer_ended: &mut watch::Receiver<bool>,
) -> Result<(), ForwardStop> {
    let want = queued_size(&m).clamp(1, max_room) as u32;
    let permit = tokio::select! {
        biased;
        _ = was_cut(cut_rx) => return Err(ForwardStop::Cut),
        _ = writer_ended.wait_for(|done| *done) => return Err(ForwardStop::WriterEnded),
        p = agent.room.clone().acquire_many_owned(want) => p.ok(),
    };
    let _ = agent
        .out
        .send(Out::Msg(bridged(id, m, agent.proto), permit));
    Ok(())
}

async fn flush_pending(
    agent: &Agent,
    id: &str,
    pending: &mut VecDeque<Message>,
    pending_bytes: &mut usize,
    max_room: usize,
    cut_rx: &mut watch::Receiver<Option<(u16, String)>>,
    writer_ended: &mut watch::Receiver<bool>,
) -> Result<(), ForwardStop> {
    while let Some(m) = pending.pop_front() {
        *pending_bytes = pending_bytes.saturating_sub(queued_size(&m));
        forward_to_agent(agent, id, m, max_room, cut_rx, writer_ended).await?;
    }
    *pending_bytes = 0;
    Ok(())
}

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
    let (opened_tx, mut opened_rx) = watch::channel(false);
    agent.sockets().insert(
        id.clone(),
        Bridge {
            to_phone,
            behind: behind.clone(),
            cut,
            opened: false,
            opened_tx,
            open_timeout: None,
        },
    );
    // A machine that never answers `wopened` does not hold the phone's slot forever.
    let open_timeout = {
        let (agent, id, limit) = (agent.clone(), id.clone(), relay.config.register_timeout);
        tokio::spawn(async move {
            tokio::time::sleep(limit).await;
            let mut sockets = agent.sockets();
            if sockets.get(&id).is_some_and(|b| !b.opened) {
                let mut b = sockets.remove(&id).expect("present");
                b.open_timeout = None;
                drop(sockets);
                let _ = b.cut.send(Some((1013, "Machine did not answer".into())));
                agent.send(&Frame::Wclose {
                    id,
                    code: Some(1013),
                    reason: None,
                });
            }
        })
    };
    {
        let mut sockets = agent.sockets();
        if let Some(b) = sockets.get_mut(&id).filter(|b| !b.opened) {
            b.open_timeout = Some(open_timeout.abort_handle());
        } else {
            open_timeout.abort();
        }
    }
    agent.send(&Frame::Wopen {
        id: id.clone(),
        path,
    });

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
                        let n = queued_size(&m);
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
    let max_room = agent_room_limit(relay.config.agent_buffer);
    let mut opened = false;
    let mut pending: VecDeque<Message> = VecDeque::new();
    let mut pending_bytes: usize = 0;
    let mut code = 1000;
    loop {
        if !opened && *opened_rx.borrow_and_update() {
            opened = true;
            if let Err(stop) = flush_pending(
                &agent,
                &id,
                &mut pending,
                &mut pending_bytes,
                max_room,
                &mut cut_rx,
                &mut writer_ended,
            )
            .await
            {
                if matches!(stop, ForwardStop::WriterEnded) {
                    code = 1006;
                }
                break;
            }
        }
        let m = tokio::select! {
            biased;
            _ = was_cut(&mut cut_rx) => break,
            _ = writer_ended.wait_for(|done| *done) => {
                code = 1006;
                break;
            }
            Ok(()) = opened_rx.changed(), if !opened => continue,
            m = stream.next() => m,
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
        if !opened && *opened_rx.borrow_and_update() {
            opened = true;
            if let Err(stop) = flush_pending(
                &agent,
                &id,
                &mut pending,
                &mut pending_bytes,
                max_room,
                &mut cut_rx,
                &mut writer_ended,
            )
            .await
            {
                if matches!(stop, ForwardStop::WriterEnded) {
                    code = 1006;
                }
                break;
            }
        }
        if !opened {
            // Buffer pre-`wopened` messages strictly under this socket's independent
            // `open_queue` budget without holding permits from shared `agent.room`.
            pending_bytes = pending_bytes.saturating_add(queued_size(&m));
            if pending_bytes > open_queue {
                if let Some(b) = agent.sockets().remove(&id) {
                    let _ = b.cut.send(Some((
                        1009,
                        "Too much data before the machine answered".into(),
                    )));
                    agent.send(&Frame::Wclose {
                        id: id.clone(),
                        code: Some(1009),
                        reason: None,
                    });
                }
                break;
            }
            pending.push_back(m);
            continue;
        }
        if let Err(stop) =
            forward_to_agent(&agent, &id, m, max_room, &mut cut_rx, &mut writer_ended).await
        {
            if matches!(stop, ForwardStop::WriterEnded) {
                code = 1006;
            }
            break;
        }
    }
    open_timeout.abort();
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
