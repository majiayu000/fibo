//! A session that ends on this machine's side: the relay sends nothing back for it.
use super::*;

#[tokio::test]
async fn a_session_that_ended_here_gives_its_place_back() {
    let (mut ws, connection, root, _, _) = fixture().await;
    // Another computer's session, to a native host that hangs up on each connection.
    let socket = root.join("workbench.sock");
    let native = fibo_platform::local::Listener::bind(&socket).unwrap();
    std::thread::spawn(move || while native.accept().is_ok() {});
    let (computer, _) =
        devices::pair_computer_link(&socket, "https://relay.test", &[], "mac1").unwrap();
    let path = format!("{}?d={}", wire::MOORING_PATH, computer.id);
    let key = computer.key().unwrap();
    // Told within a second of the pairing: out of the way of the answers below.
    assert!(matches!(text_frame(&mut ws).await, Frame::Routes { .. }));
    for n in 0..MAX_SESSIONS + 2 {
        let id = format!("s{n}");
        open(&mut ws, &id, &path).await;
        let mut channel = handshake(&mut ws, &id, &key).await;
        let proof = channel.ack(0).unwrap();
        ws.send(to_phone(wire::PROTOCOL, &id, &proof))
            .await
            .unwrap();
        loop {
            match from_machine(&mut ws).await {
                Message::Text(text) => match serde_json::from_str(&text).unwrap() {
                    Frame::Wclose {
                        id: closed, code, ..
                    } => {
                        assert_eq!((closed, code), (id, Some(close::NORMAL)));
                        break;
                    }
                    other => panic!("unexpected {other:?}"),
                },
                _ => continue,
            }
        }
    }
    connection.abort();
    let _ = std::fs::remove_dir_all(root);
}
