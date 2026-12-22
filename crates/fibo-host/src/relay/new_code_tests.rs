//! `--new-code` runs beside the connected worker, which must come back under the new code.
use super::*;

async fn registered(
    listener: &tokio::net::TcpListener,
) -> (
    tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    String,
    Vec<String>,
) {
    let (tcp, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
        .await
        .expect("the worker did not dial")
        .unwrap();
    let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
    let Message::Text(text) = from_machine(&mut ws).await else {
        panic!("expected Register")
    };
    let Frame::Register {
        token_hash, routes, ..
    } = serde_json::from_str(&text).unwrap()
    else {
        panic!("expected Register, got {text}")
    };
    let proto = Some(wire::PROTOCOL);
    ws.send(Message::text(Frame::Registered { proto }.to_text()))
        .await
        .unwrap();
    (ws, token_hash, routes)
}

#[tokio::test]
async fn a_new_code_moves_the_worker_before_its_routes_go_out() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("ws://{}", listener.local_addr().unwrap());
    let root = std::env::temp_dir().join(format!("fibo-relay-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("workbench.sock");
    let old = devices::machine_code(&socket, false).unwrap();
    let worker = {
        let (socket, old) = (socket.clone(), old.clone());
        tokio::spawn(async move {
            stay_connected(&base, &old, None, "test".into(), &socket, &Live::new(None)).await
        })
    };
    let (mut ws, token, _) = registered(&listener).await;
    assert_eq!(token, wire::token_hash(&old.token()));

    // What `--new-code --pair` does.
    let new = devices::machine_code(&socket, true).unwrap();
    devices::clear(&socket).unwrap();
    let relay = "https://relay.test";
    let (phone, _) = devices::pair_link(&socket, relay, &[], "phone", Role::Full).unwrap();
    let route = phone.route_hash().unwrap();

    let next = registered(&listener);
    let left = async {
        while let Some(Ok(m)) = ws.next().await {
            if let Message::Text(text) = m {
                assert!(
                    !text.contains(&route),
                    "published under the old code: {text}"
                );
            }
        }
    };
    let ((_ws, token, routes), ()) = tokio::join!(next, left);
    assert_eq!(token, wire::token_hash(&new.token()));
    assert_eq!(routes, [route]);
    worker.abort();
    let _ = std::fs::remove_dir_all(root);
}
