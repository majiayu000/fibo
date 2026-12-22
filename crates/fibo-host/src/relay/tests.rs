use super::*;

fn device(id: &str, role: Role, kicked: u64) -> Device {
    serde_json::from_value(json!({
        "id": id, "name": id, "key": "", "role": role, "paired": 0, "kicked": kicked,
    }))
    .unwrap()
}

#[test]
fn each_reason_a_session_ends_has_its_own_close_code() {
    let since = 1_000;
    let now = [device("a", Role::Full, 0), device("b", Role::View, 0)];
    assert_eq!(dropped(&now, "a", Role::Full, since), None);

    // Unpaired: the phone must pair again.
    assert_eq!(
        dropped(&now, "gone", Role::Full, since),
        Some(Dropped::Unpaired)
    );
    assert_eq!(Dropped::Unpaired.close().0, close::UNPAIRED);

    // "Disconnect" after the session opened ends it; one from before does not.
    let kicked = [device("a", Role::Full, since + 1)];
    assert_eq!(
        dropped(&kicked, "a", Role::Full, since),
        Some(Dropped::Kicked)
    );
    assert_eq!(Dropped::Kicked.close().0, close::KICKED);
    let earlier = [device("a", Role::Full, since - 1)];
    assert_eq!(dropped(&earlier, "a", Role::Full, since), None);

    // A new role: reconnect to get it.
    assert_eq!(
        dropped(&now, "b", Role::Full, since),
        Some(Dropped::RoleChanged)
    );
    assert_eq!(Dropped::RoleChanged.close().0, close::ROLE_CHANGED);

    // Three different codes; only unpairing is the "refused" one.
    let codes = [Dropped::Unpaired, Dropped::Kicked, Dropped::RoleChanged].map(|d| d.close().0);
    assert_eq!(codes, [4401, 4410, 4411]);
}

#[test]
fn ready_routes_exclude_staged_revocations_until_the_device_table_removes_them() {
    let root = std::env::temp_dir().join(format!("kl-relay-pairing-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("workbench.sock");
    let (device, _) = devices::add(&socket, "phone", Role::Full).unwrap();
    let route = device.route_hash().unwrap();
    let revoked = socket.with_file_name("remote-routes-revoked");
    let history: Vec<_> = (0..wire::MAX_ROUTES).map(|n| format!("{n:064x}")).collect();
    let mut prepared = history.clone();
    prepared.push(route.clone());
    std::fs::write(&revoked, prepared.join("\n")).unwrap();

    let mut cache = RouteCache::default();
    assert_eq!(cache.load_routes(&socket).unwrap(), (vec![route], history));
    devices::remove(&socket, &device.id).unwrap();
    assert_eq!(
        cache.load_routes(&socket).unwrap(),
        (vec![], prepared[1..].to_vec())
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn an_unreadable_pairing_table_does_not_replace_the_valid_snapshot() {
    let root = std::env::temp_dir().join(format!("kl-relay-pairing-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("workbench.sock");
    let (device, _) = devices::add(&socket, "phone", Role::Full).unwrap();
    let file = socket.with_file_name("remote-devices.json");
    let before = std::fs::read(&file).unwrap();
    let mut paired = Paired::default();
    assert_eq!(paired.load(&socket).unwrap()[0].id, device.id);
    let previous_stamp = paired.stamp;

    std::fs::write(&file, b"[{").unwrap();
    assert!(paired.load(&socket).is_err());
    assert_eq!(paired.stamp, previous_stamp);
    assert_eq!(paired.devices[0].id, device.id);

    std::fs::write(&file, before).unwrap();
    devices::remove(&socket, &device.id).unwrap();
    assert!(paired.load(&socket).unwrap().is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

/// Run the real connection loop against a relay which registers and then sends nothing.
/// Advancing the clock keeps the device recheck tick active without a 75-second test.
#[tokio::test]
async fn device_rechecks_do_not_extend_the_silence_deadline() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        let registration = ws.next().await.unwrap().unwrap();
        assert!(matches!(registration, Message::Text(_)));
        ws.send(Message::text(
            Frame::Registered {
                proto: Some(wire::PROTOCOL),
            }
            .to_text(),
        ))
        .await
        .unwrap();
        // Keep the TCP connection alive without reading or answering Ping frames.
        std::future::pending::<()>().await;
        drop(ws);
    });
    let root = std::env::temp_dir().join(format!("fibo-relay-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("workbench.sock");
    let live = Live::new(None);
    let state = live.clone();
    let connection = tokio::spawn(async move {
        connect(
            &format!("ws://{address}"),
            &Code::generate().unwrap(),
            None,
            "test",
            &socket,
            &live,
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while !state.connected() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::pause();
    for _ in 0..SILENCE.as_secs() + 2 {
        tokio::time::advance(RECHECK).await;
        tokio::task::yield_now().await;
    }
    assert!(
        connection.is_finished(),
        "device ticks kept the silent connection alive"
    );
    let (ended, was_up) = connection.await.unwrap();
    assert!(was_up);
    assert!(matches!(ended, Ended::Lost(ref why) if why == "中继很久没有消息"));
    server.abort();
    let _ = server.await;
    std::fs::remove_dir_all(root).unwrap();
}

/// The next frame from the machine; a machine that died ends the socket instead.
async fn from_machine<S>(ws: &mut S) -> Message
where
    S: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await {
            Ok(Some(Ok(Message::Ping(_)))) => (),
            Ok(Some(Ok(m))) => return m,
            other => panic!("the machine stopped answering: {other:?}"),
        }
    }
}

/// A relay is not trusted, and it picks the ids. Runs the real connection loop against a
/// relay that replays a paired phone's handshake under each id, as the issue describes.
#[tokio::test]
async fn a_frame_id_that_does_not_fit_is_refused_and_one_that_just_fits_works() {
    use base64::Engine;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let root = std::env::temp_dir().join(format!("fibo-relay-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("workbench.sock");
    let (phone, _) =
        devices::pair_link(&socket, "https://relay.test", &[], "phone", Role::Full).unwrap();
    let key = phone.key().unwrap();
    let path = format!("{}?d={}", wire::MOORING_PATH, phone.id);
    let connection = {
        let socket = socket.clone();
        tokio::spawn(async move {
            connect(
                &format!("ws://{address}"),
                &Code::generate().unwrap(),
                None,
                "test",
                &socket,
                &Live::new(None),
            )
            .await
        })
    };
    let (tcp, _) = listener.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
    assert!(matches!(from_machine(&mut ws).await, Message::Text(_)));
    let registered = Frame::Registered {
        proto: Some(wire::PROTOCOL),
    };
    ws.send(Message::text(registered.to_text())).await.unwrap();
    let wopen = |id: &str| {
        let frame = Frame::Wopen {
            id: id.into(),
            path: path.clone(),
        };
        Message::text(frame.to_text())
    };
    let json_first = |id: &str, first: &[u8]| {
        let frame = Frame::Wmsg {
            id: id.into(),
            s: None,
            b: Some(base64::engine::general_purpose::STANDARD.encode(first)),
        };
        Message::text(frame.to_text())
    };

    // Bytes count, not characters: the last two are well under 255 characters.
    for id in [
        "a".repeat(256),
        format!("{}a", "中".repeat(85)),
        "中".repeat(86),
    ] {
        assert!(id.len() > wire::MAX_ID_LEN);
        ws.send(wopen(&id)).await.unwrap();
        let reply = from_machine(&mut ws).await;
        let Message::Text(reply) = reply else {
            panic!("{reply:?}")
        };
        assert_eq!(
            serde_json::from_str::<Frame>(&reply).unwrap(),
            Frame::Werr {
                id: id.clone(),
                message: "id too long".into()
            }
        );
        // No session: this handshake gets no answer. Frames are handled in order, so the
        // reply to the next Wopen below would come after any answer to this one.
        let (_, first) = secure::initiate(&key).unwrap();
        ws.send(json_first(&id, &first)).await.unwrap();
    }

    // Exactly 255 bytes finish the handshake, with the first message in either form.
    for (id, binary) in [("a".repeat(255), false), ("中".repeat(85), true)] {
        assert_eq!(id.len(), wire::MAX_ID_LEN);
        ws.send(wopen(&id)).await.unwrap();
        let opened = from_machine(&mut ws).await;
        let Message::Text(opened) = opened else {
            panic!("{opened:?}")
        };
        assert_eq!(
            serde_json::from_str::<Frame>(&opened).unwrap(),
            Frame::Wopened { id: id.clone() }
        );
        let (handshake, first) = secure::initiate(&key).unwrap();
        let first = if binary {
            Message::binary(wire::encode(bin::WBIN, &id, &first))
        } else {
            json_first(&id, &first)
        };
        ws.send(first).await.unwrap();
        let answer = from_machine(&mut ws).await;
        let Message::Binary(answer) = answer else {
            panic!("{answer:?}")
        };
        let (kind, to, answer) = wire::decode(&answer).unwrap();
        assert_eq!((kind, to), (bin::WBIN, id.as_str()));
        handshake.finish(answer).unwrap();
    }

    assert!(!connection.is_finished(), "the connection loop ended");
    connection.abort();
    let _ = connection.await;
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn revoked_cache_skips_unchanged_rereads_and_preserves_snapshot_on_corruption() {
    let root = std::env::temp_dir().join(format!("kl-revoked-cache-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("workbench.sock");
    let revoked_path = socket.with_file_name("remote-routes-revoked");
    let h1 = format!("{:064x}", 1);
    let h2 = format!("{:064x}", 2);

    let mut cache = Revoked::default();
    // Missing file is cached without repeated disk reads.
    assert!(cache.load(&socket).unwrap().is_empty());
    assert_eq!(cache.reads(), 1);
    assert!(cache.load(&socket).unwrap().is_empty());
    assert_eq!(cache.reads(), 1);

    // Writing a valid revocation list invalidates the stamp and caches the parsed hashes.
    std::fs::write(&revoked_path, &h1).unwrap();
    assert_eq!(cache.load(&socket).unwrap(), std::slice::from_ref(&h1));
    assert_eq!(cache.reads(), 2);
    assert_eq!(cache.load(&socket).unwrap(), std::slice::from_ref(&h1));
    assert_eq!(cache.reads(), 2, "unchanged file must not be re-read");

    // Corrupting the file returns an error and preserves the last valid snapshot.
    std::fs::write(&revoked_path, "broken hash\n").unwrap();
    assert_eq!(
        cache.load(&socket).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(cache.cached(), std::slice::from_ref(&h1));

    // Recovery picks up the new valid list.
    std::fs::write(&revoked_path, format!("{h1}\n{h2}")).unwrap();
    assert_eq!(cache.load(&socket).unwrap(), [h1, h2]);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn claim_writes_pid_atomically_without_leaving_temporaries() {
    let root = std::env::temp_dir().join(format!("kl-claim-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("workbench.sock");
    claim(&socket);
    claim(&socket);
    let owner = std::fs::read_to_string(socket.with_file_name("remote-relay.owner")).unwrap();
    assert_eq!(owner, std::process::id().to_string());
    let entries: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, ["remote-relay.owner"]);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn corrupted_revoked_file_never_sends_empty_revoked_on_recheck_or_reconnect() {
    let root = std::env::temp_dir().join(format!("fibo-revoked-guard-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("workbench.sock");
    let (active, _) = devices::add(&socket, "active", Role::Full).unwrap();
    let (removed, _) = devices::add(&socket, "removed", Role::Full).unwrap();
    devices::remove(&socket, &removed.id).unwrap();
    let active_route = active.route_hash().unwrap();
    let revoked_route = removed.route_hash().unwrap();
    let revoked_path = socket.with_file_name("remote-routes-revoked");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let code = Code::generate().unwrap();
    let mut shared_cache = RouteCache::default();

    // First connection: initial Register sends active + revoked routes.
    let (tx_cache, rx_cache) = tokio::sync::oneshot::channel();
    let conn = {
        let (socket, code) = (socket.clone(), code.clone());
        tokio::spawn(async move {
            let res = connect_with_cache(
                &format!("ws://{address}"),
                &code,
                None,
                "test",
                &socket,
                &Live::new(None),
                &mut shared_cache,
            )
            .await;
            let _ = tx_cache.send(shared_cache);
            res
        })
    };
    let (tcp, _) = listener.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
    let Message::Text(reg_text) = from_machine(&mut ws).await else {
        panic!("expected Register")
    };
    let Frame::Register {
        routes, revoked, ..
    } = serde_json::from_str::<Frame>(&reg_text).unwrap()
    else {
        panic!("expected Register frame")
    };
    assert_eq!(routes, std::slice::from_ref(&active_route));
    assert_eq!(revoked, std::slice::from_ref(&revoked_route));
    ws.send(Message::text(
        Frame::Registered {
            proto: Some(wire::PROTOCOL),
        }
        .to_text(),
    ))
    .await
    .unwrap();

    // Corrupt `remote-routes-revoked`, trigger recheck ticks, then send an Hreq barrier.
    // The host MUST NOT send a `Frame::Routes` clearing `revoked` to `[]`.
    std::fs::write(&revoked_path, "corrupted-not-a-hash\n").unwrap();
    tokio::time::sleep(RECHECK + Duration::from_millis(250)).await;
    ws.send(Message::text(
        Frame::Hreq {
            id: "barrier".into(),
        }
        .to_text(),
    ))
    .await
    .unwrap();
    let first = from_machine(&mut ws).await;
    let Message::Text(first_text) = first else {
        panic!("expected Hres barrier, got {first:?}")
    };
    assert!(
        matches!(
            serde_json::from_str::<Frame>(&first_text).unwrap(),
            Frame::Hres { .. }
        ),
        "corrupted remote-routes-revoked triggered unexpected frame before barrier: {first_text}"
    );
    let _ = from_machine(&mut ws).await; // Hend

    // Close first connection and reconnect with the same persistent RouteCache while the file
    // is still corrupted: Register must carry the last valid revoked list, never `[]`.
    ws.close(None).await.unwrap();
    let _ = conn.await.unwrap();
    let mut shared_cache = rx_cache.await.unwrap();
    let conn2 = {
        let (socket, code) = (socket.clone(), code.clone());
        tokio::spawn(async move {
            connect_with_cache(
                &format!("ws://{address}"),
                &code,
                None,
                "test",
                &socket,
                &Live::new(None),
                &mut shared_cache,
            )
            .await
        })
    };
    let (tcp2, _) = listener.accept().await.unwrap();
    let mut ws2 = tokio_tungstenite::accept_async(tcp2).await.unwrap();
    let Message::Text(reg2_text) = from_machine(&mut ws2).await else {
        panic!("expected second Register")
    };
    let Frame::Register {
        routes: routes2,
        revoked: revoked2,
        ..
    } = serde_json::from_str::<Frame>(&reg2_text).unwrap()
    else {
        panic!("expected second Register frame")
    };
    assert_eq!(routes2, std::slice::from_ref(&active_route));
    assert_eq!(
        revoked2,
        std::slice::from_ref(&revoked_route),
        "reconnect during unreadable revoked file must preserve last valid revoked list"
    );
    conn2.abort();
    let _ = conn2.await;

    // After the revoked file recovers with a new valid entry, the next recheck publishes it.
    let extra_revoked = format!("{:064x}", 0xdead_beef_u64);
    std::fs::write(&revoked_path, format!("{revoked_route}\n{extra_revoked}")).unwrap();
    let mut recovery_cache = RouteCache::default();
    let (routes3, revoked3) = recovery_cache.load_routes(&socket).unwrap();
    assert_eq!(routes3, std::slice::from_ref(&active_route));
    assert_eq!(revoked3, [revoked_route, extra_revoked]);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn duplicate_wopen_id_clears_previous_open_session_from_live() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let root = std::env::temp_dir().join(format!("fibo-dup-wopen-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("workbench.sock");
    let (phone, _) =
        devices::pair_link(&socket, "https://relay.test", &[], "phone", Role::Full).unwrap();
    let key = phone.key().unwrap();
    let path = format!("{}?d={}", wire::MOORING_PATH, phone.id);
    let live = Live::new(None);
    let state = live.clone();
    let conn = {
        let socket = socket.clone();
        tokio::spawn(async move {
            connect(
                &format!("ws://{address}"),
                &Code::generate().unwrap(),
                None,
                "test",
                &socket,
                &live,
            )
            .await
        })
    };
    let (tcp, _) = listener.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
    assert!(matches!(from_machine(&mut ws).await, Message::Text(_)));
    ws.send(Message::text(
        Frame::Registered {
            proto: Some(wire::PROTOCOL),
        }
        .to_text(),
    ))
    .await
    .unwrap();

    // Open and authenticate session "dup-1".
    ws.send(Message::text(
        Frame::Wopen {
            id: "dup-1".into(),
            path: path.clone(),
        }
        .to_text(),
    ))
    .await
    .unwrap();
    assert!(matches!(from_machine(&mut ws).await, Message::Text(_)));
    let (hs, first) = secure::initiate(&key).unwrap();
    ws.send(to_phone(wire::PROTOCOL, "dup-1", &first))
        .await
        .unwrap();
    let Message::Binary(answer) = from_machine(&mut ws).await else {
        panic!("expected handshake answer")
    };
    let (_, _, answer) = wire::decode(&answer).unwrap();
    let mut ch = hs.finish(answer).unwrap();
    ws.send(to_phone(wire::PROTOCOL, "dup-1", &ch.ack(0).unwrap()))
        .await
        .unwrap();
    ws.send(Message::text(Frame::Hreq { id: "b1".into() }.to_text()))
        .await
        .unwrap();
    let _ = from_machine(&mut ws).await;
    let _ = from_machine(&mut ws).await;
    assert_eq!(state.online_count(), 1);

    // Duplicate Wopen with the same id overwrites the old open session and must call live.left.
    ws.send(Message::text(
        Frame::Wopen {
            id: "dup-1".into(),
            path,
        }
        .to_text(),
    ))
    .await
    .unwrap();
    assert!(matches!(from_machine(&mut ws).await, Message::Text(_)));
    assert_eq!(
        state.online_count(),
        0,
        "overwritten open session must not leak online state in Live"
    );

    conn.abort();
    let _ = conn.await;
    std::fs::remove_dir_all(root).unwrap();
}

#[path = "new_code_tests.rs"]
mod new_code;
#[path = "regressions.rs"]
mod regressions;

#[path = "computer_tests.rs"]
mod computer_tests;
#[path = "replaced_tests.rs"]
mod replaced_tests;
