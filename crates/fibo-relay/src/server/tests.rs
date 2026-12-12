use super::*;

pub(super) fn dummy_agent(proto: u32) -> (Arc<Agent>, mpsc::UnboundedReceiver<Out>) {
    let (out, rx) = mpsc::unbounded_channel();
    let (cut, _cut_rx) = watch::channel(None);
    let agent = Arc::new(Agent {
        out,
        cut,
        room: Arc::new(Semaphore::new(agent_room_limit(1024))),
        socket_slots: Arc::new(Semaphore::new(4)),
        sockets: Mutex::default(),
        next: AtomicU64::new(1),
        proto,
    });
    (agent, rx)
}

#[test]
fn replaced_agent_routes_frame_cannot_overwrite_new_agents_routes() {
    let relay = Relay {
        limits: Limits::new(Rules::default()),
        config: Config::default(),
        agents: Mutex::default(),
        routes: Mutex::default(),
    };
    let owner = wire::token_hash("machine-token-0123456789abcdef");
    let route_old = wire::token_hash("old-phone-route-0123456789abcd");
    let route_new = wire::token_hash("new-phone-route-0123456789abcd");
    let (old_agent, _old_rx) = dummy_agent(3);
    let (new_agent, _new_rx) = dummy_agent(3);

    relay
        .register_agent(
            owner.clone(),
            old_agent.clone(),
            3,
            vec![],
            (vec![route_old.clone()], vec![]),
        )
        .unwrap();
    relay
        .register_agent(
            owner.clone(),
            new_agent.clone(),
            3,
            vec![],
            (vec![route_new.clone()], vec![]),
        )
        .unwrap();

    // Trailing `Frame::Routes` from the superseded connection must be ignored.
    assert!(!relay.set_routes_if_current(
        &owner,
        &old_agent,
        vec![route_old.clone()],
        vec![route_new.clone()],
    ));
    assert!(matches!(
        relay.resolve_or_wait(&route_new),
        ResolveStep::Agent(ref a) if Arc::ptr_eq(a, &new_agent)
    ));
    assert!(matches!(
        relay.resolve_or_wait(&route_old),
        ResolveStep::Wait(..)
    ));

    // Disconnecting the old connection must not clear the replacement's registration/routes.
    relay.disconnect_agent(&owner, &old_agent);
    assert!(matches!(
        relay.resolve_or_wait(&route_new),
        ResolveStep::Agent(ref a) if Arc::ptr_eq(a, &new_agent)
    ));
}

#[test]
fn register_agent_enforces_max_agents_atomically_and_allows_replacement() {
    let relay = Relay {
        limits: Limits::new(Rules::default()),
        config: Config {
            max_agents: 1,
            ..Config::default()
        },
        agents: Mutex::default(),
        routes: Mutex::default(),
    };
    let a = wire::token_hash("agent-a-token-0123456789abcdef");
    let b = wire::token_hash("agent-b-token-0123456789abcdef");
    let (a1, _r1) = dummy_agent(3);
    let (a2, _r2) = dummy_agent(3);
    let (b1, _r3) = dummy_agent(3);

    relay
        .register_agent(a.clone(), a1, 3, vec![], (vec![], vec![]))
        .unwrap();
    // A different agent is rejected at capacity.
    assert_eq!(
        relay
            .register_agent(b, b1, 3, vec![], (vec![], vec![]))
            .unwrap_err()
            .0,
        1013
    );
    // Replacing the existing agent is still allowed at capacity.
    relay
        .register_agent(a, a2, 3, vec![], (vec![], vec![]))
        .unwrap();
}

#[test]
fn zero_byte_frames_trigger_slow_consumer_cutoff() {
    let (agent, mut agent_out) = dummy_agent(3);
    let (to_phone, _inbox) = mpsc::unbounded_channel();
    let (cut, cut_rx) = watch::channel(None);
    let (opened_tx, _opened_rx) = watch::channel(true);
    agent.sockets().insert(
        "w1".into(),
        Bridge {
            to_phone,
            behind: Arc::new(AtomicUsize::new(0)),
            cut,
            opened: true,
            opened_tx,
            open_timeout: None,
        },
    );
    let limit = QUEUED_FRAME_OVERHEAD * 4;
    for _ in 0..4 {
        agent.to_phone("w1", Message::Binary(Vec::new().into()), limit);
        assert!(cut_rx.borrow().is_none(), "still within phone_buffer");
    }
    // The 5th empty frame pushes behind past `limit` and cuts the slow phone.
    agent.to_phone("w1", Message::Text("".into()), limit);
    assert_eq!(
        *cut_rx.borrow(),
        Some((close::TOO_SLOW, "phone too far behind".into()))
    );
    assert!(agent.sockets().is_empty());
    let Out::Msg(Message::Text(frame), _) = agent_out.try_recv().unwrap() else {
        panic!("expected Wclose text frame")
    };
    assert_eq!(
        serde_json::from_str::<Frame>(&frame).unwrap(),
        Frame::Wclose {
            id: "w1".into(),
            code: Some(close::TOO_SLOW),
            reason: Some("phone too far behind".into()),
        }
    );
}

#[test]
fn push_only_accepts_an_active_route_owned_by_the_current_agent() {
    // A route hash alone or a superseded agent must not grant delivery authority.
    let relay = Relay {
        limits: Limits::new(Rules::default()),
        config: Config::default(),
        agents: Mutex::default(),
        routes: Mutex::default(),
    };
    let owner = "01".repeat(32);
    let route = "02".repeat(32);
    let (first, _rx) = dummy_agent(4);
    let (next, _new_rx) = dummy_agent(4);
    let check = || {
        [
            relay.owns(&owner, &first, &route),
            relay.owns(&owner, &next, &route),
            relay.owns(&owner, &next, &"03".repeat(32)),
            relay.owns(&"04".repeat(32), &next, &route),
        ]
    };
    relay
        .register_agent(
            owner.clone(),
            first.clone(),
            4,
            vec![],
            (vec![route.clone()], vec![]),
        )
        .unwrap();
    let before = check();
    relay
        .register_agent(
            owner.clone(),
            next.clone(),
            4,
            vec![],
            (vec![route.clone()], vec![]),
        )
        .unwrap();
    let replaced = check();
    let revoked = relay.set_routes_if_current(&owner, &next, vec![], vec![route.clone()]);
    assert_eq!(
        (before, replaced, revoked, check()),
        (
            [true, false, false, false],
            [false, true, false, false],
            true,
            [false; 4]
        )
    );
}

#[test]
fn invalid_push_receipts_cross_reconnect_only_for_the_same_registered_route_owner() {
    // Retaining a Weak to the first connection loses the receipt. Looking up a route
    // alone would send a previous owner's report to a replacement with a different identity.
    let mut config = Config {
        key: Some("fixture".into()),
        route_lease_ttl: Duration::ZERO,
        ..Config::default()
    };
    config
        .configure_push(
            Some("00000000-0000-4000-8000-000000000001".into()),
            Some("fixture-access".into()),
        )
        .unwrap();
    let relay = Relay {
        config,
        limits: Limits::new(Rules::default()),
        agents: Mutex::default(),
        routes: Mutex::default(),
    };
    let owner = "01".repeat(32);
    let route = "02".repeat(32);
    let (first, mut original) = dummy_agent(4);
    let (next, mut reconnected) = dummy_agent(4);
    let (other, mut foreign) = dummy_agent(4);
    relay
        .register_agent(
            owner.clone(),
            first.clone(),
            4,
            vec![],
            (vec![route.clone()], vec![]),
        )
        .unwrap();
    relay
        .register_agent(
            owner.clone(),
            next.clone(),
            4,
            vec![],
            (vec![route.clone()], vec![]),
        )
        .unwrap();
    relay.invalidate_destination(&owner, &route, "03".repeat(16));
    let Out::Msg(Message::Text(data), None) = reconnected.try_recv().unwrap() else {
        panic!("expected invalid receipt")
    };
    assert_eq!(
        serde_json::from_str::<Frame>(&data).unwrap(),
        Frame::PushInvalid {
            notice: "03".repeat(16)
        }
    );
    relay.disconnect_agent(&owner, &next);
    relay
        .register_agent(
            "04".repeat(32),
            other.clone(),
            4,
            vec![],
            (vec![route.clone()], vec![]),
        )
        .unwrap();
    relay.invalidate_destination(&owner, &route, "05".repeat(16));
    let pending = |out: &mut mpsc::UnboundedReceiver<Out>| out.try_recv().err();
    assert_eq!(
        [
            pending(&mut original),
            pending(&mut reconnected),
            pending(&mut foreign)
        ],
        [Some(mpsc::error::TryRecvError::Empty); 3]
    );
}
