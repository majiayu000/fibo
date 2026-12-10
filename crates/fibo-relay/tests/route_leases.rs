//! Guards per-agent route-lease isolation across sleep/disconnect and protocol downgrade.
use fibo_relay::server::{self, Config};
use fibo_remote::{
    close,
    wire::{self, Frame},
};
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{connect_async, tungstenite::Message, MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn relay(config: Config) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(server::serve(listener, config));
    format!("ws://{addr}")
}

async fn next_frame(ws: &mut Ws) -> Frame {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("timed out waiting for frame")
        {
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            Some(Ok(Message::Text(t))) => return serde_json::from_str(&t).unwrap(),
            other => panic!("unexpected frame: {other:?}"),
        }
    }
}

async fn register_v3(
    base: &str,
    token: &str,
    routes: &[&str],
    revoked: &[&str],
    retired: &[&str],
) -> Ws {
    let hash = wire::token_hash(token);
    let (mut ws, _) = connect_async(format!("{base}/agent?th={hash}"))
        .await
        .unwrap();
    let frame = Frame::Register {
        token_hash: hash,
        name: Some("host".into()),
        ver: None,
        key: None,
        proto: Some(3),
        retired: retired.iter().map(|t| wire::token_hash(t)).collect(),
        routes: routes.iter().map(|t| wire::token_hash(t)).collect(),
        revoked: revoked.iter().map(|t| wire::token_hash(t)).collect(),
    };
    ws.send(Message::text(frame.to_text())).await.unwrap();
    assert_eq!(
        next_frame(&mut ws).await,
        Frame::Registered { proto: Some(3) }
    );
    ws
}

async fn phone_status(base: &str, route: &str) -> Result<Ws, u16> {
    match connect_async(format!("{base}/c/{route}/keepline")).await {
        Ok((ws, _)) => Ok(ws),
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => Err(resp.status().as_u16()),
        Err(other) => panic!("unexpected connect error: {other:?}"),
    }
}

#[tokio::test]
async fn sleeping_machines_route_lease_blocks_hijack_and_forged_4401_revocation() {
    let base = relay(Config::default()).await;
    let host_a = "host-a-token-0123456789abcdef";
    let host_b = "host-b-token-0123456789abcdef";
    let phone_route = "phone-route-a-0123456789abcdef";

    // Host A registers phone_route and then goes to sleep (disconnects).
    let a = register_v3(&base, host_a, &[phone_route], &[], &[]).await;
    drop(a);
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Host B attempts to hijack phone_route via routes, permanently brick it via revoked
    // (4401), or poison it via retired. Every attempt must be refused while A's lease holds.
    let mut b = register_v3(&base, host_b, &[phone_route], &[], &[]).await;
    assert_eq!(
        phone_status(&base, phone_route).await.unwrap_err(),
        502,
        "host B must not hijack sleeping host A's leased route"
    );
    b.send(Message::text(
        Frame::Routes {
            routes: vec![],
            revoked: vec![wire::token_hash(phone_route)],
        }
        .to_text(),
    ))
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        phone_status(&base, phone_route).await.unwrap_err(),
        502,
        "host B must not permanently revoke (4401) sleeping host A's phone route"
    );
    drop(b);
    let _b2 = register_v3(&base, host_b, &[], &[], &[phone_route]).await;
    assert_eq!(
        phone_status(&base, phone_route).await.unwrap_err(),
        502,
        "host B must not retire sleeping host A's leased route"
    );

    // When Host A wakes up and reconnects, its phone reaches it cleanly again.
    let mut a2 = register_v3(&base, host_a, &[phone_route], &[], &[]).await;
    let _p = phone_status(&base, phone_route).await.unwrap();
    assert!(matches!(next_frame(&mut a2).await, Frame::Wopen { .. }));

    // Host A itself CAN still legitimately revoke its own phone route.
    a2.send(Message::text(
        Frame::Routes {
            routes: vec![],
            revoked: vec![wire::token_hash(phone_route)],
        }
        .to_text(),
    ))
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut revoked_phone = phone_status(&base, phone_route).await.unwrap();
    let code = loop {
        match tokio::time::timeout(Duration::from_secs(5), revoked_phone.next())
            .await
            .unwrap()
        {
            Some(Ok(Message::Close(f))) => break f.map_or(1005, |f| u16::from(f.code)),
            Some(Ok(_)) => continue,
            _ => break 1006,
        }
    };
    assert_eq!(code, close::UNPAIRED);
}

#[tokio::test]
async fn expired_route_lease_allows_legitimate_reclaim() {
    let base = relay(Config {
        route_lease_ttl: Duration::from_millis(80),
        ..Default::default()
    })
    .await;
    let host_a = "host-a-expire-0123456789abcdef";
    let host_b = "host-b-expire-0123456789abcdef";
    let phone_route = "phone-route-exp-0123456789abcd";

    let a = register_v3(&base, host_a, &[phone_route], &[], &[]).await;
    drop(a);
    tokio::time::sleep(Duration::from_millis(120)).await;

    let mut b = register_v3(&base, host_b, &[phone_route], &[], &[]).await;
    let _p = phone_status(&base, phone_route).await.unwrap();
    assert!(matches!(next_frame(&mut b).await, Frame::Wopen { .. }));
}

#[tokio::test]
async fn protocol_downgrade_clears_stale_v3_routes() {
    let base = relay(Config::default()).await;
    let host = "host-down-token-0123456789abcd";
    let phone_route = "phone-route-v3-0123456789abcde";

    let _v3 = register_v3(&base, host, &[phone_route], &[], &[]).await;

    // A protocol-2 replacement for the same host must clear stale v3 routes instead of
    // keeping them pointed at the downgraded connection.
    let hash = wire::token_hash(host);
    let (mut v2, _) = connect_async(format!("{base}/agent?th={hash}"))
        .await
        .unwrap();
    let register = Frame::Register {
        token_hash: hash,
        name: Some("downgraded".into()),
        ver: None,
        key: None,
        proto: Some(2),
        retired: vec![],
        routes: vec![],
        revoked: vec![],
    };
    v2.send(Message::text(register.to_text())).await.unwrap();
    assert_eq!(
        next_frame(&mut v2).await,
        Frame::Registered { proto: Some(2) }
    );
    assert_eq!(
        phone_status(&base, phone_route).await.unwrap_err(),
        502,
        "stale v3 route must not reach a downgraded proto-2 connection"
    );
}

#[tokio::test]
async fn replaced_agent_trailing_routes_cannot_overwrite_replacement() {
    let base = relay(Config::default()).await;
    let host = "host-race-token-0123456789abcd";
    let old_route = "old-route-race-0123456789abcde";
    let new_route = "new-route-race-0123456789abcde";

    let mut old = register_v3(&base, host, &[old_route], &[], &[]).await;
    let mut replacement = register_v3(&base, host, &[new_route], &[], &[]).await;

    // Even if the superseded agent had a `Frame::Routes` already in flight attempting to
    // re-install `old_route` and revoke `new_route`, it must be ignored.
    let _ = old
        .send(Message::text(
            Frame::Routes {
                routes: vec![wire::token_hash(old_route)],
                revoked: vec![wire::token_hash(new_route)],
            }
            .to_text(),
        ))
        .await;
    tokio::time::sleep(Duration::from_millis(50)).await;

    let _p = phone_status(&base, new_route).await.unwrap();
    assert!(matches!(
        next_frame(&mut replacement).await,
        Frame::Wopen { .. }
    ));
    assert_eq!(
        phone_status(&base, old_route).await.unwrap_err(),
        502,
        "replaced agent's stale Frame::Routes must not restore old routes"
    );
}

#[tokio::test]
async fn single_agent_route_spam_cannot_evict_sleeping_machines_lease() {
    let base = relay(Config::default()).await;
    let victim = "victim-host-token-0123456789ab";
    let attacker = "attack-host-token-0123456789ab";
    let victim_route = "victim-phone-route-0123456789a";

    let v = register_v3(&base, victim, &[victim_route], &[], &[]).await;
    drop(v);
    tokio::time::sleep(Duration::from_millis(50)).await;

    let mut a = register_v3(&base, attacker, &[], &[], &[]).await;
    for batch in 0..8 {
        let routes: Vec<String> = (0..wire::MAX_ROUTES)
            .map(|i| format!("{:064x}", 0x1000 + batch * wire::MAX_ROUTES + i))
            .collect();
        a.send(Message::text(
            Frame::Routes {
                routes,
                revoked: vec![],
            }
            .to_text(),
        ))
        .await
        .unwrap();
    }
    a.send(Message::text(
        Frame::Routes {
            routes: vec![],
            revoked: vec![wire::token_hash(victim_route)],
        }
        .to_text(),
    ))
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        phone_status(&base, victim_route).await.unwrap_err(),
        502,
        "attacker spamming routes must not evict sleeping victim's lease or revoke it"
    );

    let mut v2 = register_v3(&base, victim, &[victim_route], &[], &[]).await;
    let _p = phone_status(&base, victim_route).await.unwrap();
    assert!(matches!(next_frame(&mut v2).await, Frame::Wopen { .. }));
}
