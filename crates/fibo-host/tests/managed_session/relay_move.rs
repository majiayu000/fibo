use super::*;

fn cli(h: &Host, args: &[&str]) {
    let out = Command::new(env!("CARGO_BIN_EXE_fibo"))
        .arg("remote")
        .args(args)
        .args(["--runtime", &h.root.to_string_lossy()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn until(
    h: &Host,
    what: &str,
    ok: &dyn Fn(&fibo_core::protocol::RemoteStatus) -> bool,
) -> fibo_core::protocol::RemoteStatus {
    let start = Instant::now();
    loop {
        let status = recognition(h).remote;
        if ok(&status) {
            return status;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "{what}: {status:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn pair(h: &Host) -> fibo_remote::link::Link {
    let Reply::Text(text) = h
        .call(Request::RemotePair {
            name: "iPhone".into(),
            role: "full".into(),
        })
        .unwrap()
    else {
        panic!()
    };
    fibo_remote::link::Link::parse(&text).unwrap()
}

#[test]
fn named_opens_are_owned_by_the_authenticated_pairing_across_connections() {
    use fibo_core::protocol::RemoteState;
    use serde_json::json;

    let host = Host::start();
    host.setup();
    let (relay, _stop, _server) = local_relay("127.0.0.1:0", Default::default());
    cli(&host, &["--enable", "--relay", &relay]);
    until(&host, "relay registered", &|s| {
        s.live.state == RemoteState::Connected
    });
    let a = pair(&host);
    let b = pair(&host);
    assert_ne!(a.device, b.device);
    let open = |link: &fibo_remote::link::Link, declare_client: bool| {
        let mut phone = Phone::connect(link);
        let mut hello = json!({"id": 1, "op": "hello", "version": fibo_remote::protocol::VERSION});
        if declare_client {
            hello["client"] = json!(link.device);
        }
        phone.say(hello);
        let hello = phone.next(|reply| reply["id"] == 1);
        assert!(hello["ok"].is_object(), "{hello}");
        phone.say(json!({"id": 2, "op": "open", "space": "s", "request": "start"}));
        let response = phone.next(|reply| reply["id"] == 2);
        assert!(response["ok"].is_object(), "{response}");
        response["ok"].clone()
    };
    let first = open(&a, true);
    let second = open(&b, true);
    assert_ne!(first["terminal"], second["terminal"]);
    assert_eq!(open(&a, false), first);
    assert_eq!(open(&b, false), second);
    let current = host.workspace();
    assert_eq!(current.terminals.len(), 2);
    assert_eq!(current.tabs.len(), 2);
    let pids: Vec<_> = current.terminals.iter().map(|t| t.pid.unwrap()).collect();
    assert_ne!(pids[0], pids[1]);
    eprintln!("two real paired connections returned their own tabs and retained PIDs {pids:?}");
}

#[test]
fn a_handshake_without_hello_does_not_retire_the_only_known_relay() {
    use fibo_core::protocol::RemoteState;
    use serde_json::json;

    let h = Host::start();
    h.setup();
    let (a, _stop_a, _relay_a) = local_relay("127.0.0.1:0", Default::default());
    let (c, _stop_c, _relay_c) = local_relay("127.0.0.1:0", Default::default());
    cli(&h, &["--enable", "--relay", &a]);
    until(&h, "on A", &|s| s.live.state == RemoteState::Connected);
    let old = pair(&h);
    assert_eq!(old.relay, a);
    assert!(old.alts.is_empty());
    let mut normal = Phone::connect(&old);
    normal.say(json!({ "id": 1, "op": "hello", "version": fibo_remote::protocol::VERSION }));
    let initial = normal.next(|v| v["id"] == 1);
    assert_eq!(initial["ok"]["relays"], json!([a]));
    drop(normal);
    let first = fibo_host::devices::last_seen(&h.socket())[&old.device];
    let started = Instant::now();
    while fibo_host::devices::now() <= first {
        assert!(started.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(20));
    }

    cli(&h, &["--enable", "--relay", &c]);
    let pending = until(&h, "A and C up", &|s| {
        s.moving.as_deref() == Some(a.as_str())
            && s.live.relays.len() == 2
            && s.live
                .relays
                .iter()
                .all(|r| r.state == RemoteState::Connected)
    });
    let config = || {
        serde_json::from_str::<serde_json::Value>(
            &fs::read_to_string(h.root.join("remote-relay.json")).unwrap(),
        )
        .unwrap()
    };
    let since = config()["moving"]["since"].as_u64().unwrap();
    assert!(first < since, "the control handshake must predate the move");
    assert_eq!(pending.moving_left, 1);
    eprintln!(
        "D32 before: stored=[A] moving=A left=1 initial_connected_at={first} moving_since={since}"
    );

    let mut half = Phone::connect(&old);
    // Proves Noise transport key ownership without sending hello or any application data.
    half.prove();
    assert_eq!(
        half.received, 0,
        "exchange only Noise transport proof and no application data"
    );
    let premature = until(&h, "Noise handshake visible", &|s| {
        s.live.online.iter().any(|phone| phone.device == old.device)
    });
    assert_eq!(premature.moving.as_deref(), Some(a.as_str()));
    assert_eq!(
        premature.moving_left, 1,
        "Noise did not persist the new relay"
    );
    assert_eq!(half.received, 0);
    drop(half);
    let events = fs::read_to_string(fibo_host::devices::log_file(&h.socket())).unwrap();
    let connected: Vec<_> = events
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|v| v["device"] == old.device && v["event"] == "connected")
        .map(|v| v["at"].as_u64().unwrap())
        .collect();
    assert_eq!(connected.len(), 2);
    assert_eq!(connected[0], first);
    assert!(connected[1] >= since);
    assert_eq!(
        fibo_host::devices::last_seen(&h.socket())[&old.device],
        connected[1]
    );
    eprintln!(
        "a phone connected on A without a workspace hello; a new route still needs to be saved"
    );

    cli(&h, &["--enable", "--relay", &c]);
    let saved = until(&h, "A remains alongside C", &|s| {
        s.moving.as_deref() == Some(a.as_str())
            && s.moving_left == 1
            && s.live.relays.len() == 2
            && s.live
                .relays
                .iter()
                .all(|r| r.state == RemoteState::Connected)
    });
    assert_eq!(saved.relay, c);
    assert_eq!(config()["moving"]["relay"], a);
    Phone::connect(&old);
    eprintln!("after the save, the original pairing could still connect on A");
}

/// docs/decisions/2026-11-26-two-relays.md, 11-28: replacing the main relay keeps the old
/// one on until phones paired through it confirm the new routes, so they keep access
/// across the move.
#[test]
fn a_new_main_relay_keeps_the_old_one_until_paired_phones_have_moved() {
    use fibo_core::protocol::{RemoteState, RemoteStatus};
    use serde_json::json;
    let h = Host::start();
    h.setup();
    let cli = |args: &[&str]| cli(&h, args);
    let until = |what: &str, ok: &dyn Fn(&RemoteStatus) -> bool| until(&h, what, ok);
    let (a, _stop_a, _relay_a) = local_relay("127.0.0.1:0", Default::default());
    let (c, _stop_c, _relay_c) = local_relay("127.0.0.1:0", Default::default());
    cli(&["--enable", "--relay", &a]);
    until("on A", &|s| s.live.state == RemoteState::Connected);
    let old = pair(&h);
    assert!(old.alts.is_empty(), "paired knowing A only");

    // The main relay moves to C; A stays on, waiting for this one phone.
    cli(&["--enable", "--relay", &c]);
    let moving = until("A kept", &|s| {
        s.moving.as_deref() == Some(a.as_str())
            && s.live.relays.len() == 2
            && s.live
                .relays
                .iter()
                .all(|x| x.state == RemoteState::Connected)
    });
    assert_eq!(moving.moving_left, 1);

    // The phone that knows only A still gets through, and is told only C.
    let mut phone = Phone::connect(&old);
    phone.say(json!({ "id": 1, "op": "hello", "version": fibo_remote::protocol::VERSION }));
    let hello = phone.next(|v| v["id"] == 1);
    assert_eq!(hello["ok"]["relays"], json!([c]), "{hello}");
    assert_eq!(
        recognition(&h).remote.moving_left,
        1,
        "receiving hello alone leaves A available"
    );
    let learned = fibo_remote::link::Link {
        relay: c.clone(),
        alts: vec![],
        ..old.clone()
    };
    let saved_link = h.root.join("fixture-phone-link");
    fs::write(&saved_link, learned.text()).unwrap();
    let migration = hello["ok"]["relay_migration"].as_str().unwrap();
    phone.say(json!({ "id": 2, "op": "relaylearned", "migration": migration }));
    let from_old = phone.next(|v| v["id"] == 2);
    assert_eq!(
        from_old["error"],
        "relay migration requires a retained route"
    );
    phone.say(json!({ "id": 3, "op": "ping" }));
    assert!(phone.next(|v| v["id"] == 3).get("ok").is_some());
    assert_eq!(recognition(&h).remote.moving_left, 1);
    legacy_bridge_receipt(&h, &old.device, migration);
    assert_eq!(recognition(&h).remote.moving_left, 1);
    eprintln!("D32: A still answers ping and neither A nor a legacy worker may confirm");

    let mut new_path = Phone::connect(&learned);
    let ready = route_hello(&mut new_path);
    assert_eq!(ready["ok"]["relay_migration"], migration);
    confirm_relay_routes(&mut new_path, &ready);
    confirm_relay_routes(&mut new_path, &ready);
    until("no phone left to move", &|s| s.moving_left == 0);
    drop(new_path);
    drop(phone);

    // With every phone moved, the next save drops A.
    cli(&["--enable", "--relay", &c]);
    let done = until("A dropped", &|s| {
        s.moving.is_none() && s.live.state == RemoteState::Connected
    });
    assert!(done.live.relays.iter().all(|x| x.relay == c), "{done:?}");
    let read_back =
        fibo_remote::link::Link::parse(&fs::read_to_string(saved_link).unwrap()).unwrap();
    Phone::connect(&read_back);
}

/// PR 675 review: the main relay changed A→B, then B→C while a phone that knows only A was
/// off. A stays on beside B, and that phone still gets through.
#[test]
fn changing_the_relay_twice_while_a_phone_is_off_keeps_its_way_back() {
    use fibo_core::protocol::RemoteState;
    use serde_json::json;
    let h = Host::start();
    h.setup();
    let (a, _stop_a, _relay_a) = local_relay("127.0.0.1:0", Default::default());
    let (b, _stop_b, _relay_b) = local_relay("127.0.0.1:0", Default::default());
    let (c, _stop_c, _relay_c) = local_relay("127.0.0.1:0", Default::default());
    cli(&h, &["--enable", "--relay", &a]);
    until(&h, "on A", &|s| s.live.state == RemoteState::Connected);
    let old = pair(&h);
    cli(&h, &["--enable", "--relay", &b]);
    until(&h, "A kept", &|s| s.moving.as_deref() == Some(a.as_str()));
    let earlier = fibo_host::remote_config(&h.root).migration.unwrap();
    cli(&h, &["--enable", "--relay", &c]);
    let moving = until(&h, "A and B kept", &|s| {
        s.moving.as_deref() == Some(b.as_str())
            && s.moving_earlier == [a.clone()]
            && s.live.relays.len() == 3
            && (s.live.relays.iter()).all(|x| x.state == RemoteState::Connected)
    });
    assert_eq!(moving.moving_left, 1);

    let mut phone = Phone::connect(&old);
    phone.say(json!({ "id": 1, "op": "hello", "version": fibo_remote::protocol::VERSION }));
    let hello = phone.next(|v| v["id"] == 1);
    assert_eq!(hello["ok"]["relays"], json!([c]), "{hello}");
    assert_ne!(hello["ok"]["relay_migration"], earlier);
    let mut new_link = old.clone();
    new_link.relay = c.clone();
    let mut new_path = Phone::connect(&new_link);
    let hello = route_hello(&mut new_path);
    new_path.say(json!({ "id": 2, "op": "relaylearned", "migration": earlier }));
    assert!(new_path.next(|v| v["id"] == 2)["error"].is_string());
    assert!(h
        .call(fibo_core::protocol::Request::RemoteDevice {
            device: old.device.clone(),
            change: fibo_core::protocol::RemoteChange::RelayLearned {
                migration: earlier,
                relay: c.clone(),
            },
        })
        .is_err());
    assert_eq!(recognition(&h).remote.moving_left, 1);
    confirm_relay_routes(&mut new_path, &hello);
    until(&h, "no phone left to move", &|s| s.moving_left == 0);
    drop(new_path);
    drop(phone);
    cli(&h, &["--enable", "--relay", &c]);
    until(&h, "A and B dropped", &|s| {
        s.moving.is_none() && s.moving_earlier.is_empty() && s.live.relays.len() <= 1
    });
}

fn route_hello(phone: &mut Phone) -> serde_json::Value {
    phone.say(
        serde_json::json!({ "id": 1, "op": "hello", "version": fibo_remote::protocol::VERSION }),
    );
    phone.next(|v| v["id"] == 1)
}

fn legacy_bridge_receipt(h: &Host, device: &str, migration: &str) {
    use fibo_core::protocol::{receive, send, CONTROL, MAJOR};

    let mut socket = fibo_platform::local::Stream::connect(h.socket()).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    send(&mut socket, CONTROL, &Request::Hello { major: MAJOR }).unwrap();
    assert!(matches!(
        receive::<Reply>(&mut socket),
        Ok(Reply::Hello { .. })
    ));
    send(
        &mut socket,
        CONTROL,
        &serde_json::json!(
            { "RemoteDevice": { "device": device, "change": { "RelayLearned": migration } } }
        ),
    )
    .unwrap();
    assert!(!matches!(receive::<Reply>(&mut socket), Ok(Reply::Ok)));
}

fn confirm_relay_routes(phone: &mut Phone, hello: &serde_json::Value) {
    let migration = hello["ok"]["relay_migration"]
        .as_str()
        .expect("current route generation");
    phone.say(serde_json::json!({ "id": 3, "op": "relaylearned", "migration": migration }));
    let reply = phone.next(|v| v["id"] == 3);
    assert!(reply.get("ok").is_some(), "{reply}");
}

#[test]
fn a_receipt_can_retire_an_old_relay_only_after_the_current_settings_register() {
    use fibo_core::protocol::RemoteState;
    use serde_json::json;

    let h = Host::start();
    h.setup();
    let (a, _stop_a, _relay_a) = local_relay("127.0.0.1:0", Default::default());
    let (c, _stop_c, _relay_c) = local_relay(
        "127.0.0.1:0",
        fibo_relay::server::Config {
            key: Some("fixture-good".into()),
            ..Default::default()
        },
    );
    let configure = |relay: &str, key: Option<&str>| {
        assert!(matches!(
            h.call(Request::RemoteConfigure {
                enabled: true,
                relay: relay.into(),
                key: key.map(str::to_owned),
                also: None,
            }),
            Ok(Reply::Ok)
        ));
    };
    let with_old_a = |state| {
        until(
            &h,
            "A remains reachable while C is in the stated condition",
            &|s| {
                s.moving.as_deref() == Some(a.as_str())
                    && s.live
                        .relays
                        .iter()
                        .any(|r| r.relay == a && r.state == RemoteState::Connected)
                    && s.live
                        .relays
                        .iter()
                        .any(|r| r.relay == c && r.state == state)
            },
        )
    };
    configure(&a, None);
    until(&h, "initial A", &|s| s.live.state == RemoteState::Connected);
    let old = pair(&h);
    configure(&c, Some("fixture-wrong"));
    assert_eq!(with_old_a(RemoteState::Failed).moving_left, 1);
    let mut phone = Phone::connect(&old);
    phone.say(json!({ "id": 1, "op": "hello", "version": fibo_remote::protocol::VERSION }));
    let hello = phone.next(|v| v["id"] == 1);
    assert_eq!(hello["ok"]["relays"], json!([c]));
    let saved = h.root.join("phone-cached-link");
    let mut learned = old.clone();
    learned.alts = vec![c.clone()];
    fs::write(&saved, learned.text()).unwrap();
    let migration = hello["ok"]["relay_migration"].as_str().unwrap();
    phone.say(json!({ "id": 2, "op": "relaylearned", "migration": migration }));
    assert!(phone.next(|v| v["id"] == 2)["error"].is_string());
    assert_eq!(with_old_a(RemoteState::Failed).moving_left, 1);
    drop(phone);

    configure(&c, None);
    with_old_a(RemoteState::Failed);
    Phone::connect(&old);

    configure(&c, Some("fixture-good"));
    with_old_a(RemoteState::Connected);
    let mut known_c = learned;
    known_c.relay = c.clone();
    let mut phone = Phone::connect(&known_c);
    let hello = route_hello(&mut phone);
    confirm_relay_routes(&mut phone, &hello);
    drop(phone);
    assert_eq!(with_old_a(RemoteState::Connected).moving_left, 0);
    configure(&c, Some("fixture-wrong"));
    with_old_a(RemoteState::Failed);
    Phone::connect(&old);

    configure(&c, Some("fixture-good"));
    with_old_a(RemoteState::Connected);
    configure(&c, None);
    until(&h, "current settings registered and A retired", &|s| {
        s.moving.is_none()
            && s.live.relays.len() == 1
            && s.live.relays[0].relay == c
            && s.live.relays[0].state == RemoteState::Connected
    });
    let mut restored = fibo_remote::link::Link::parse(&fs::read_to_string(saved).unwrap()).unwrap();
    restored.relay = c;
    Phone::connect(&restored);
}

#[test]
fn startup_migration_retries_after_paired_devices_are_readable() {
    use fibo_core::protocol::RemoteState;

    let mut h = Host::start();
    let (a, _stop_a, _relay_a) = local_relay("127.0.0.1:0", Default::default());
    let (c, _stop_c, _relay_c) = local_relay("127.0.0.1:0", Default::default());
    let both_connected = |status: &fibo_core::protocol::RemoteStatus| {
        status.live.relays.len() == 2
            && status
                .live
                .relays
                .iter()
                .all(|r| r.state == RemoteState::Connected)
    };
    cli(&h, &["--enable", "--relay", &a]);
    until(&h, "A connected", &|s| {
        s.live.state == RemoteState::Connected
    });
    let old = pair(&h);
    drop(Phone::connect(&old));
    cli(&h, &["--enable", "--relay", &c]);
    until(&h, "A and C connected", &both_connected);
    let mut current = old.clone();
    current.relay = c.clone();
    let mut phone = Phone::connect(&current);
    let hello = route_hello(&mut phone);
    assert_eq!(hello["ok"]["relays"], serde_json::json!([c]));
    confirm_relay_routes(&mut phone, &hello);
    drop(phone);
    assert_eq!(recognition(&h).remote.moving_left, 0);

    let config = h.root.join("remote-relay.json");
    let old_config = fs::read(&config).unwrap();
    let devices = h.root.join("remote-devices.json");
    let paired = fs::read(&devices).unwrap();
    fs::write(&devices, b"{temporarily unreadable").unwrap();
    let _next = super::restart_binding::take_over(&mut h);
    until(
        &h,
        "temporary read error keeps both routes",
        &both_connected,
    );
    assert_eq!(fs::read(&config).unwrap(), old_config);

    fs::write(devices, paired).unwrap();
    // Keeping a real phone connected on A changes the active worker's status. This is
    // the same process and generation that reported while the device table was unreadable.
    let mut phone = Phone::connect(&old);
    phone.prove();
    let _phone = phone;
    until(
        &h,
        "a later worker report completes the startup move",
        &|s| {
            s.moving.is_none()
                && s.live.relays.len() == 1
                && s.live.relays[0].relay == c
                && s.live.relays[0].state == RemoteState::Connected
        },
    );
    assert!(fibo_host::remote_config(&h.root).moving.is_empty());
    let mut updated = old;
    updated.relay = c;
    Phone::connect(&updated);
}

#[test]
fn an_old_save_only_receipt_cannot_retire_a_relay_on_save_or_restart() {
    use fibo_core::protocol::RemoteState;

    let mut h = Host::start();
    let (a, _stop_a, _relay_a) = local_relay("127.0.0.1:0", Default::default());
    let (c, _stop_c, _relay_c) = local_relay("127.0.0.1:0", Default::default());
    cli(&h, &["--enable", "--relay", &a]);
    until(&h, "A connected", &|s| {
        s.live.state == RemoteState::Connected
    });
    let old = pair(&h);
    cli(&h, &["--enable", "--relay", &c]);
    let proof_needed = |s: &fibo_core::protocol::RemoteStatus| {
        s.moving.as_deref() == Some(a.as_str())
            && s.moving_left == 1
            && s.live.relays.len() == 2
            && s.live
                .relays
                .iter()
                .all(|r| r.state == RemoteState::Connected)
    };
    until(&h, "waiting for a first receipt", &proof_needed);

    let devices = h.root.join("remote-devices.json");
    let mut legacy: serde_json::Value =
        serde_json::from_slice(&fs::read(&devices).unwrap()).unwrap();
    let migration = fibo_host::remote_config(&h.root).migration.unwrap();
    for old_receipt in [migration.clone(), format!("verified:{migration}")] {
        legacy[0]["relay_migration"] = serde_json::json!(old_receipt);
        fs::write(&devices, serde_json::to_vec(&legacy).unwrap()).unwrap();
        cli(&h, &["--enable", "--relay", &c]);
        until(&h, "save did not count the legacy receipt", &proof_needed);
    }
    let _next = super::restart_binding::take_over(&mut h);
    until(
        &h,
        "restart did not count the legacy receipt",
        &proof_needed,
    );
    drop(Phone::connect(&old));

    let mut updated = old;
    updated.relay = c.clone();
    let mut phone = Phone::connect(&updated);
    let hello = route_hello(&mut phone);
    confirm_relay_routes(&mut phone, &hello);
    assert_eq!(recognition(&h).remote.moving_left, 0);
    drop(phone);
    cli(&h, &["--enable", "--relay", &c]);
    until(&h, "only the freshly proven route remains", &|s| {
        s.moving.is_none()
            && s.live
                .relays
                .iter()
                .any(|r| r.relay == c && r.state == RemoteState::Connected)
    });
}

#[test]
fn a_retained_backup_can_confirm_while_the_new_main_is_unavailable() {
    use fibo_core::protocol::RemoteState;

    let h = Host::start();
    let (a, _stop_a, _relay_a) = local_relay("127.0.0.1:0", Default::default());
    let (b, _stop_b, _relay_b) = local_relay("127.0.0.1:0", Default::default());
    let (c, _stop_c, _relay_c) = local_relay(
        "127.0.0.1:0",
        fibo_relay::server::Config {
            key: Some("test-required-key".into()),
            ..Default::default()
        },
    );
    cli(&h, &["--enable", "--relay", &a]);
    until(&h, "A connected", &|s| {
        s.live.state == RemoteState::Connected
    });
    let mut backup = pair(&h);
    cli(&h, &["--enable", "--relay", &c, "--also", &b]);
    until(&h, "backup and old route up, main refused", &|s| {
        s.moving.as_deref() == Some(a.as_str())
            && s.live
                .relays
                .iter()
                .any(|r| r.relay == b && r.state == RemoteState::Connected)
            && s.live
                .relays
                .iter()
                .any(|r| r.relay == c && r.state == RemoteState::Failed)
    });
    backup.relay = b.clone();
    let mut phone = Phone::connect(&backup);
    let hello = route_hello(&mut phone);
    assert_eq!(hello["ok"]["relays"], serde_json::json!([c, b]));
    confirm_relay_routes(&mut phone, &hello);
    assert_eq!(recognition(&h).remote.moving_left, 0);
    drop(phone);
    cli(&h, &["--enable", "--relay", &c, "--also", &b]);
    until(&h, "the backup proves the pairing can leave old A", &|s| {
        s.moving.is_none()
            && s.live
                .relays
                .iter()
                .any(|r| r.relay == b && r.state == RemoteState::Connected)
            && s.live.relays.iter().all(|r| r.relay != a)
    });
}

#[test]
fn a_proven_route_that_stops_registering_cannot_be_replaced_by_an_unproven_one() {
    use fibo_core::protocol::{RemoteState, RemoteStatus};
    use serde_json::json;

    let h = Host::start();
    let (a, _stop_a, _relay_a) = local_relay("127.0.0.1:0", Default::default());
    let (b, _stop_b, _relay_b) = local_relay("127.0.0.1:0", Default::default());
    let (c, stop_c, relay_c) = local_relay("127.0.0.1:0", Default::default());
    cli(&h, &["--enable", "--relay", &a]);
    until(&h, "initial A", &|s| s.live.state == RemoteState::Connected);
    let original = pair(&h);
    cli(&h, &["--enable", "--relay", &c, "--also", &b]);
    until(&h, "A, B and C up", &|s| {
        s.moving.as_deref() == Some(a.as_str())
            && s.live.relays.len() == 3
            && s.live
                .relays
                .iter()
                .all(|r| r.state == RemoteState::Connected)
    });

    let mut c_link = original.clone();
    c_link.relay = c.clone();
    let mut phone = Phone::connect(&c_link);
    let hello = route_hello(&mut phone);
    confirm_relay_routes(&mut phone, &hello);
    assert_eq!(recognition(&h).remote.moving_left, 0);
    drop(phone);
    stop_c.send(()).unwrap();
    relay_c.join().unwrap();

    let only_a_and_b_up = |s: &RemoteStatus| {
        let connected: Vec<_> = s
            .live
            .relays
            .iter()
            .filter(|r| r.state == RemoteState::Connected)
            .map(|r| r.relay.as_str())
            .collect();
        connected.len() == 2 && connected.contains(&a.as_str()) && connected.contains(&b.as_str())
    };
    let not_ready = until(&h, "Lost the proven C route", &only_a_and_b_up);
    assert_eq!(not_ready.moving_left, 1);
    cli(&h, &["--enable", "--relay", &c, "--also", &b]);
    let still_waits = until(
        &h,
        "An unrelated B registration did not retire A",
        &only_a_and_b_up,
    );
    assert_eq!(still_waits.moving.as_deref(), Some(a.as_str()));
    assert_eq!(still_waits.moving_left, 1);
    drop(Phone::connect(&original));

    let mut b_link = original;
    b_link.relay = b.clone();
    let mut phone = Phone::connect(&b_link);
    let ready = route_hello(&mut phone);
    assert_eq!(
        ready["ok"]["relay_migration"],
        hello["ok"]["relay_migration"]
    );
    confirm_relay_routes(&mut phone, &ready);
    confirm_relay_routes(&mut phone, &ready);
    assert_eq!(recognition(&h).remote.moving_left, 0);
    drop(phone);
    let receipts = || -> serde_json::Value {
        let table: serde_json::Value =
            serde_json::from_slice(&fs::read(h.root.join("remote-devices.json")).unwrap()).unwrap();
        table[0]["relay_migration_routes"].clone()
    };
    assert_eq!(receipts(), json!([c, b]));

    cli(&h, &["--enable", "--relay", &b, "--also", &c]);
    until(
        &h,
        "Switching configured routes starts a new generation",
        &|s| {
            s.relay == b
                && s.moving.as_deref() == Some(a.as_str())
                && s.live
                    .relays
                    .iter()
                    .any(|r| r.relay == b && r.state == RemoteState::Connected)
                && s.moving_left == 1
        },
    );
    let mut phone = Phone::connect(&b_link);
    let next = route_hello(&mut phone);
    assert_ne!(
        next["ok"]["relay_migration"],
        hello["ok"]["relay_migration"]
    );
    confirm_relay_routes(&mut phone, &next);
    assert_eq!(receipts(), json!([b]));
    drop(phone);
    cli(&h, &["--enable", "--relay", &b, "--also", &c]);
    until(&h, "B alone has been proven and is registered", &|s| {
        s.moving.is_none()
            && s.live
                .relays
                .iter()
                .any(|r| r.relay == b && r.state == RemoteState::Connected)
            && s.live.relays.iter().all(|r| r.relay != a)
    });
}
