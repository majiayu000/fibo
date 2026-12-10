//! End-to-end relay guards for 0-byte frame slow-consumer cutoffs, pre-`wopened` room
//! isolation, zero `agent_buffer` safety, atomic `max_agents`, and fast cut preemption.
use fibo_relay::server::{self, Config};
use fibo_remote::{
    close,
    wire::{self, bin, Frame},
};
use futures_util::{SinkExt, StreamExt};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{connect_async, tungstenite::Message, MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;
const TOKEN: &str = "backpressure-token-0123456789abc";

async fn relay(config: Config) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(server::serve(listener, config));
    format!("ws://{addr}")
}

async fn next_msg(ws: &mut Ws) -> Message {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("timed out waiting for message")
        {
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            Some(Ok(m)) => return m,
            other => panic!("socket ended unexpectedly: {other:?}"),
        }
    }
}

async fn next_frame(ws: &mut Ws) -> Frame {
    match next_msg(ws).await {
        Message::Text(t) => serde_json::from_str(&t).unwrap(),
        other => panic!("expected text frame, got {other:?}"),
    }
}

async fn register_v2(base: &str, token: &str) -> Ws {
    let hash = wire::token_hash(token);
    let (mut ws, _) = connect_async(format!("{base}/agent")).await.unwrap();
    let frame = Frame::Register {
        token_hash: hash,
        name: Some("test".into()),
        ver: None,
        key: None,
        proto: Some(2),
        retired: vec![],
        routes: vec![],
        revoked: vec![],
    };
    ws.send(Message::text(frame.to_text())).await.unwrap();
    assert_eq!(
        next_frame(&mut ws).await,
        Frame::Registered { proto: Some(2) }
    );
    ws
}

async fn phone(base: &str, token: &str) -> Ws {
    connect_async(format!("{base}/c/{token}/keepline"))
        .await
        .unwrap()
        .0
}

async fn closed_code(ws: &mut Ws) -> u16 {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("socket did not close")
        {
            Some(Ok(Message::Close(f))) => return f.map_or(1005, |f| u16::from(f.code)),
            Some(Ok(_)) => continue,
            _ => return 1006,
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn zero_byte_frame_flood_cuts_stalled_phone() {
    let base = relay(Config {
        phone_buffer: 1024,
        ..Default::default()
    })
    .await;
    let mut m = register_v2(&base, TOKEN).await;
    let _stalled = phone(&base, TOKEN).await; // kept open, never read
    let Frame::Wopen { id, .. } = next_frame(&mut m).await else {
        panic!("expected Wopen")
    };
    m.send(Message::text(Frame::Wopened { id: id.clone() }.to_text()))
        .await
        .unwrap();

    // Pipeline bursts of 0-byte binary frames; per-frame minimum accounting triggers TOO_SLOW.
    let empty = wire::encode(bin::WBIN, &id, b"");
    let mut cut = false;
    for _ in 0..128 {
        for _ in 0..64 {
            m.feed(Message::binary(empty.clone())).await.unwrap();
        }
        m.flush().await.unwrap();
        while let Ok(Some(Ok(Message::Text(t)))) =
            tokio::time::timeout(Duration::from_millis(2), m.next()).await
        {
            if let Ok(Frame::Wclose {
                id: gone,
                code: Some(code),
                ..
            }) = serde_json::from_str(&t)
            {
                assert_eq!(gone, id);
                assert_eq!(code, close::TOO_SLOW);
                cut = true;
            }
        }
        if cut {
            break;
        }
    }
    assert!(cut, "0-byte frame flood must trigger slow-consumer cutoff");
}

#[tokio::test]
async fn pre_wopened_phone_cannot_starve_live_phone_and_empty_frames_hit_open_queue() {
    let base = relay(Config {
        agent_buffer: 512,
        open_queue: 2048,
        ..Default::default()
    })
    .await;
    let mut m = register_v2(&base, TOKEN).await;

    // First phone opens normally.
    let mut live = phone(&base, TOKEN).await;
    let Frame::Wopen { id: live_id, .. } = next_frame(&mut m).await else {
        panic!("expected Wopen for live phone")
    };
    m.send(Message::text(
        Frame::Wopened {
            id: live_id.clone(),
        }
        .to_text(),
    ))
    .await
    .unwrap();

    // Second phone is NOT answered with `Wopened`, and queues > `agent_buffer` bytes.
    let mut unaccepted = phone(&base, TOKEN).await;
    let Frame::Wopen {
        id: unaccepted_id, ..
    } = next_frame(&mut m).await
    else {
        panic!("expected Wopen for unaccepted phone")
    };
    for _ in 0..3 {
        unaccepted
            .send(Message::binary(vec![b'x'; 512]))
            .await
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Live phone must still forward immediately (pre-`wopened` phone holds zero `agent.room`).
    live.send(Message::binary(b"still-fast".to_vec()))
        .await
        .unwrap();
    assert_eq!(
        next_msg(&mut m).await,
        Message::binary(wire::encode(bin::WBIN, &live_id, b"still-fast"))
    );

    // Flooding 0-byte frames on the unaccepted phone still trips `open_queue` (1009).
    for _ in 0..20 {
        if unaccepted.send(Message::binary(Vec::new())).await.is_err() {
            break;
        }
    }
    assert_eq!(closed_code(&mut unaccepted).await, 1009);
    assert_eq!(
        next_frame(&mut m).await,
        Frame::Wclose {
            id: unaccepted_id,
            code: Some(1009),
            reason: None,
        }
    );
}

#[tokio::test]
async fn zero_agent_buffer_does_not_panic_and_still_forwards() {
    let base = relay(Config {
        agent_buffer: 0,
        ..Default::default()
    })
    .await;
    let mut m = register_v2(&base, TOKEN).await;
    let mut p = phone(&base, TOKEN).await;
    let Frame::Wopen { id, .. } = next_frame(&mut m).await else {
        panic!("expected Wopen")
    };
    m.send(Message::text(Frame::Wopened { id: id.clone() }.to_text()))
        .await
        .unwrap();
    p.send(Message::binary(b"hello".to_vec())).await.unwrap();
    assert_eq!(
        next_msg(&mut m).await,
        Message::binary(wire::encode(bin::WBIN, &id, b"hello"))
    );
}

#[tokio::test]
async fn max_agents_is_enforced_atomically_under_concurrent_registers() {
    let base = relay(Config {
        max_agents: 2,
        ..Default::default()
    })
    .await;

    let attempts = (0..10).map(|i| {
        let base = base.clone();
        async move {
            let token = format!("concurrent-agent-token-{i:010}");
            let hash = wire::token_hash(&token);
            let (mut ws, _) = connect_async(format!("{base}/agent")).await.unwrap();
            let frame = Frame::Register {
                token_hash: hash,
                name: None,
                ver: None,
                key: None,
                proto: Some(3),
                retired: vec![],
                routes: vec![],
                revoked: vec![],
            };
            ws.send(Message::text(frame.to_text())).await.unwrap();
            let reply = next_frame(&mut ws).await;
            (ws, reply)
        }
    });
    let results = futures_util::future::join_all(attempts).await;
    let registered = results
        .iter()
        .filter(|(_, f)| matches!(f, Frame::Registered { .. }))
        .count();
    let refused = results
        .iter()
        .filter(|(_, f)| matches!(f, Frame::Error { .. }))
        .count();
    assert_eq!(
        registered, 2,
        "concurrent registers must not exceed max_agents"
    );
    assert_eq!(refused, 8);
}

#[tokio::test]
async fn replaced_stalled_agent_releases_its_slot_promptly_instead_of_two_pings() {
    let base = relay(Config {
        ping: Duration::from_secs(25),
        limits: fibo_relay::limit::Rules {
            open: 2,
            per_minute: 0,
            trust_proxy: false,
        },
        ..Default::default()
    })
    .await;
    let _old = register_v2(&base, TOKEN).await; // kept open, never read again
    let _new = register_v2(&base, TOKEN).await;

    // Replacing `_old` must release its `Limits` slot well before `ping * 2` (50s).
    let start = Instant::now();
    loop {
        if connect_async(format!("{base}/c/{TOKEN}/keepline"))
            .await
            .is_ok()
        {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "replaced agent held its slot for {:?}",
            start.elapsed()
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}
