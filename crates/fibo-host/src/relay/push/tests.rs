use super::*;
use fibo_remote::role::Role;
use std::path::PathBuf;
use tokio::sync::mpsc;

const RELAY: &str = "wss://relay.invalid";
const PROJECT: &str = "00000000-0000-4000-8000-000000000001";
const TOKEN: &str = "ExpoPushToken[unit_test_only]";

struct Fixture {
    socket: PathBuf,
    access: Access,
    hub: Hub,
    phone: String,
    _tx: UnboundedSender<Message>,
    rx: mpsc::UnboundedReceiver<Message>,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("push-{}", random_id()));
        std::fs::create_dir(&root).unwrap();
        let socket = root.join("workbench.sock");
        let phone = devices::add(&socket, "fixture", Role::Answer).unwrap().0.id;
        devices::confirm_pairing(&socket, &phone).unwrap();
        let (tx, rx) = mpsc::unbounded_channel();
        let hub = Hub::default();
        hub.0.lock().unwrap().paths.insert(
            RELAY.into(),
            Tunnel {
                project: PROJECT.into(),
                sender: tx.downgrade(),
            },
        );
        let access = Access {
            push: Some(hub.session(&devices::load_for_update(&socket).unwrap()[0], true)),
            role: Role::Answer,
            device: Some((phone.clone(), "fixture".into())),
            relay: Some(RELAY.into()),
            log: None,
            observer: None,
        };
        Self {
            socket,
            access,
            hub,
            phone,
            _tx: tx,
            rx,
        }
    }

    fn send(&self, raw: Value) -> Result<Value, String> {
        request(&self.socket, &self.access, &raw).map_err(|e| e.to_string())
    }

    fn phone(&self) -> Device {
        devices::load_for_update(&self.socket)
            .unwrap()
            .into_iter()
            .find(|d| d.id == self.phone)
            .unwrap()
    }

    fn register(&self) -> Device {
        assert_eq!(self.send(register()), Ok(json!({"enabled":true})));
        self.phone()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(self.socket.parent().unwrap()).unwrap();
    }
}

fn register() -> Value {
    json!({"op":"push","id":7,"enabled":true,"project":PROJECT,"token":TOKEN,
        "notify":{"approval":true,"waiting":true,"error":false,"done":true,"quiet":false},
        "utc_offset":480,"language":"zh"})
}

fn alert(device: &Device, kind: Kind, eligible: bool) -> Pending {
    Pending {
        device: device.id.clone(),
        revision: device.push.as_ref().unwrap().revision.clone(),
        event: Event {
            terminal: "t".into(),
            target: ControlTarget {
                session: "s".into(),
                turn: "turn-1".into(),
            },
            episode: "wait-1".into(),
            kind,
            question: (kind == Kind::Approval).then(|| "src/lib.rs".into()),
            action: eligible.then(|| "provider-a".into()),
            reminder: None,
        },
        expires: 1300,
        offer: eligible.then(|| Offer {
            token: "local-only".into(),
            path: "/fixture/src/lib.rs".into(),
        }),
        opened: false,
        claim: None,
    }
}

#[test]
fn only_the_authenticated_phone_can_enroll_on_its_own_configured_project() {
    // Ignoring unknown fields, trusting caller device IDs or missing the project check
    // would mutate the otherwise byte-identical pairing file.
    let mut f = Fixture::new();
    let before = std::fs::read(f.socket.with_file_name("remote-devices.json")).unwrap();
    for (field, bad) in [
        ("project", json!("00000000-0000-4000-8000-000000000002")),
        ("device", json!("foreign")),
        ("relay", json!("https://arbitrary.invalid")),
        ("url", json!("https://arbitrary.invalid")),
        ("utc_offset", json!(2000)),
        ("enabled", json!(false)),
        ("token", json!("invalid")),
        ("notify", json!({})),
    ] {
        let mut raw = register();
        raw[field] = bad;
        assert_eq!(f.send(raw), Err("push notice unavailable".into()));
    }
    f.access.push = None;
    assert_eq!(f.send(register()), Err("push notice unavailable".into()));
    f.access.push = Some(f.hub.session(&f.phone(), true));
    f.access.device = None;
    assert_eq!(f.send(register()), Err("push notice unavailable".into()));
    assert_eq!(
        std::fs::read(f.socket.with_file_name("remote-devices.json")).unwrap(),
        before
    );
}

#[test]
fn a_repeat_is_idempotent_and_reenrollment_does_not_reactivate_old_offers_or_receipts() {
    // Rotating a revision on every refresh breaks cold-start actions. Keeping the
    // revision on opt-out would let a stale receipt cancel the new subscription.
    let f = Fixture::new();
    let first = f.register().push.unwrap();
    let again = f.register().push.unwrap();
    assert_eq!(again, first);
    assert_eq!(
        f.send(json!({"id":8,"op":"push","enabled":false})),
        Ok(json!({"enabled":false}))
    );
    assert_eq!(f.phone().push, None);
    let second = f.register().push.unwrap();
    let stale = subscriptions::lookup(&f.socket, &f.phone, &first.revision)
        .err()
        .map(|e| e.kind());
    assert_eq!(stale, Some(io::ErrorKind::PermissionDenied));
    subscriptions::invalidate(&f.socket, &f.phone, &first.revision).unwrap();
    assert_eq!(f.phone().push, Some(second.clone()));
    subscriptions::invalidate(&f.socket, &f.phone, &second.revision).unwrap();
    assert_eq!(f.phone().push, None);
}

#[test]
fn the_right_route_and_revision_are_required_to_consume_an_invalid_token_receipt() {
    // A forged notice ID or another configured relay must not be able to unsubscribe this phone.
    let f = Fixture::new();
    let expected = f.register().push.unwrap();
    let notice = random_id();
    f.hub.0.lock().unwrap().receipts.insert(
        notice.clone(),
        Receipt {
            relay: RELAY.into(),
            device: f.phone.clone(),
            revision: expected.revision.clone(),
            event: [0; 32],
            allow_once: false,
            expires: devices::now() + 600,
        },
    );
    f.hub.invalid(&f.socket, "wss://wrong.invalid", &notice);
    f.hub.invalid(&f.socket, RELAY, "unknown");
    assert_eq!(f.phone().push, Some(expected));
    f.hub.invalid(&f.socket, RELAY, &notice);
    assert_eq!(f.phone().push, None);
    assert_eq!(
        f.hub.0.lock().unwrap().receipts.keys().collect::<Vec<_>>(),
        Vec::<&String>::new()
    );
}

#[test]
fn old_device_files_and_role_revocation_start_without_any_subscription() {
    // Treating missing consent as true, or not clearing it on downgrade, would fail.
    let f = Fixture::new();
    assert_eq!(f.phone().push, None);
    f.register();
    devices::set_role(&f.socket, &f.phone, Role::View).unwrap();
    let changed = f.phone();
    assert_eq!((changed.role, changed.push), (Role::View, None));
    assert_eq!(f.send(register()), Err("push pairing unavailable".into()));
    devices::remove(&f.socket, &f.phone).unwrap();
    assert_eq!(
        serde_json::to_value(devices::load_for_update(&f.socket).unwrap()).unwrap(),
        json!([])
    );
}

#[test]
fn waiting_can_upgrade_once_to_an_authenticated_approval_without_disclosing_its_target() {
    // Combining by session alone would lose the later ready approval. Never coalescing
    // would dispatch four frames instead of two. Only the known active tunnel may receive them.
    let mut f = Fixture::new();
    let d = f.register();
    let mut state = f.hub.0.lock().unwrap();
    let wait = alert(&d, Kind::Waiting, false);
    let approve = alert(&d, Kind::Approval, true);
    assert_eq!(
        [
            state.send(&d, wait.clone(), 1000),
            state.send(&d, wait, 1000),
            state.send(&d, approve.clone(), 1000),
            state.send(&d, approve, 1000),
        ],
        [Some(()), None, Some(()), None]
    );
    for (kind, allow_once) in [(Kind::Waiting, false), (Kind::Approval, true)] {
        let text = f.rx.try_recv().unwrap().into_text().unwrap();
        let parsed: Value = serde_json::from_str(&text).unwrap();
        let notice = parsed["delivery"]["notice"].as_str().unwrap();
        let nonce = uuid::Uuid::parse_str(notice).unwrap();
        assert_eq!(
            (nonce.get_version_num(), nonce.simple().to_string()),
            (4, notice.to_owned())
        );
        assert_eq!(
            parsed,
            json!({"t":"push","delivery":{
                "route":d.route_hash().unwrap(),"token":TOKEN,"project":PROJECT,"language":"zh",
                "kind":kind,"allow_once":allow_once,"notice":notice,"expires":1300,
                "proof":proof(&d.key().unwrap().bytes(),notice),
            }})
        );
    }
    assert_eq!(
        f.rx.try_recv().unwrap_err(),
        mpsc::error::TryRecvError::Empty
    );
    assert_eq!(
        state
            .pending
            .values()
            .map(|p| p.event.kind)
            .collect::<Vec<_>>(),
        [Kind::Approval]
    );
    // Calculated independently by the mobile fixture using Node crypto.
    assert_eq!(
        proof(&[7; 32], &"01".repeat(16)),
        "53d6ff8c044691ce72bd40407f13290c8be09b0bda9bad92c4b72edc876098f6"
    );
}

#[test]
fn a_wait_has_one_delivery_until_a_verified_action_becomes_available() {
    let f = Fixture::new();
    let d = f.register();
    let mut state = f.hub.0.lock().unwrap();
    let mut waiting = alert(&d, Kind::Waiting, false);
    waiting.event.target.turn.clear();
    assert_eq!(state.send(&d, waiting, 1000), Some(()));
    // A delayed turn id and more informative text both belong to this same wait.
    let ready = alert(&d, Kind::Approval, true);
    assert_eq!(state.send(&d, alert(&d, Kind::Waiting, false), 1001), None);
    assert_eq!(state.send(&d, alert(&d, Kind::Approval, false), 1002), None);
    // A late provider reply cannot upgrade a snapshot that had no action.
    let mut early = ready.clone();
    early.event.action = None;
    assert_eq!(state.send(&d, early, 1002), None);
    assert_eq!(state.send(&d, ready.clone(), 1003), Some(()));
    let notice = state.pending.keys().next().unwrap().clone();
    let mut revised = ready.clone();
    revised.event.question = Some("src/main.rs".into());
    assert_ne!(revised.event, ready.event);
    assert_eq!(state.send(&d, revised.clone(), 1004), None);
    // approval_gone retires any claim before a refined approval can arrive.
    state.pending.clear();
    assert!(state
        .open(&f.phone, &notice, Action::AllowOnce, 1005)
        .is_err());
    assert_eq!(state.send(&d, revised.clone(), 1005), None);
    revised.event.episode = "wait-2".into();
    assert_eq!(state.send(&d, revised, 1006), Some(()));
    assert_eq!(state.send(&d, ready, 1007), None, "late previous approval");
    assert_eq!(
        state.pending.values().next().unwrap().event.episode,
        "wait-2"
    );
}

#[test]
fn a_reminder_rings_once_with_review_alerts_off_and_says_so_when_opened() {
    let mut f = Fixture::new();
    let mut quiet = register();
    quiet["notify"]["done"] = json!(false);
    assert_eq!(f.send(quiet), Ok(json!({"enabled":true})));
    let d = f.phone();
    let mut state = f.hub.0.lock().unwrap();
    let plain = alert(&d, Kind::Done, false);
    assert_eq!(state.send(&d, plain.clone(), 1000), None, "alerts off");
    let mut ring = plain;
    ring.event.reminder = Some(990);
    ring.event.episode = "reminder:990".into();
    assert_eq!(state.send(&d, ring.clone(), 1000), Some(()));
    let sent: Value = serde_json::from_str(&f.rx.try_recv().unwrap().into_text().unwrap()).unwrap();
    // Nothing a relay deployed before 12-24 would refuse to read.
    assert_eq!(sent["delivery"]["kind"], "done");
    assert!(sent["delivery"].get("reminder").is_none());
    let notice = state.pending.keys().next().unwrap().clone();
    let opened = state.open(&f.phone, &notice, Action::Open, 1001).unwrap();
    assert_eq!(opened.opened(&notice)["reminder"], json!(true));
    // Receipts are kept for an hour; the same reminder stays told after that.
    ring.expires = 9000;
    assert_eq!(state.send(&d, ring.clone(), 8800), None);
    ring.event.reminder = Some(8700);
    ring.event.episode = "reminder:8700".into();
    assert_eq!(state.send(&d, ring, 8800), Some(()), "put off again");
}

#[test]
fn a_late_approval_gone_cannot_revoke_the_successor_already_sent_from_a_snapshot() {
    use fibo_core::hook::Notice;
    let mut f = Fixture::new();
    let d = f.register();
    let now = devices::now();
    let mut a = alert(&d, Kind::Approval, true);
    a.expires = now + push::TTL;
    let mut b = a.clone();
    b.event.episode = "new-provider-request".into();
    b.event.action = Some("provider-b".into());
    let mut gone = Notice::named("approval_gone", now);
    gone.session = a.event.target.session.clone();
    gone.terminal = Some(a.event.terminal.clone());
    gone.detail = a.event.question.clone().unwrap();
    // While a waiting notice for A coalesces, its snapshot already shows B.
    let mut waiting = gone.clone();
    waiting.event = "waiting".into();
    watch::update(&f.socket, &f.hub.0, vec![waiting], |_| {
        Ok(vec![b.event.clone()])
    })
    .unwrap();
    let original = f
        .hub
        .0
        .lock()
        .unwrap()
        .pending
        .keys()
        .next()
        .unwrap()
        .clone();
    let mut shown = gone.clone();
    shown.event = "approval".into();
    // The next frame retires A and confirms B with the same text and terminal.
    watch::update(&f.socket, &f.hub.0, vec![gone.clone(), shown], |_| {
        Ok(vec![b.event.clone()])
    })
    .unwrap();
    assert!(f.rx.try_recv().is_ok());
    assert!(f.rx.try_recv().is_err(), "no duplicate delivery");
    // The ordinary card is still usable, and a verified upgrade must also
    // survive a removal delivered in its own frame.
    let notice = {
        let mut state = f.hub.0.lock().unwrap();
        let plain = state.open(&f.phone, &original, Action::Open, now).unwrap();
        assert_eq!(plain.event, b.event);
        assert_eq!(state.send(&d, b.clone(), now), Some(()));
        state.pending.keys().next().unwrap().clone()
    };
    watch::update(&f.socket, &f.hub.0, vec![gone.clone()], |_| {
        Ok(vec![b.event.clone()])
    })
    .unwrap();
    let opened = f
        .hub
        .0
        .lock()
        .unwrap()
        .open(&f.phone, &notice, Action::AllowOnce, now)
        .unwrap();
    assert_eq!(opened.event, b.event);
    let mut changed = b.event;
    changed.action = Some("new-scope".into());
    watch::update(&f.socket, &f.hub.0, vec![gone], |_| Ok(vec![changed])).unwrap();
    assert!(!f.hub.0.lock().unwrap().pending.contains_key(&notice));
}

#[test]
fn untrusted_replayed_expired_and_unscoped_opens_have_no_claim() {
    // A guessed ID cannot consume another pairing's notice. A plain wait cannot be upgraded by its caller.
    let f = Fixture::new();
    let d = f.register();
    let mut state = f.hub.0.lock().unwrap();
    let notice = random_id();
    state
        .pending
        .insert(notice.clone(), alert(&d, Kind::Waiting, false));
    let mut open = |device: &str, action, at| {
        state
            .open(device, &notice, action, at)
            .map(|p| p.opened(&notice))
            .map_err(|e| e.to_string())
    };
    let denied = || Err("push notice unavailable".to_owned());
    assert_eq!(
        [
            open("wrong", Action::Open, 1000),
            open(&f.phone, Action::AllowOnce, 1000),
            open(&f.phone, Action::Open, 1300),
            open(&f.phone, Action::Open, 1100),
            open(&f.phone, Action::Open, 1101),
        ],
        [
            denied(),
            denied(),
            denied(),
            Ok(json!({
                "device":f.phone,"notice":notice,"terminal":"t","session":"s","turn":"turn-1","kind":"waiting","expires":1300,
            })),
            denied()
        ]
    );
}

#[test]
fn a_phone_claim_converts_only_the_exact_same_read_into_a_local_named_approval() {
    // Changing device, display text, path, target, or claim must never create a local answer.
    let f = Fixture::new();
    let d = f.register();
    let notice = "01".repeat(16);
    let mut state = f.hub.0.lock().unwrap();
    state
        .pending
        .insert(notice.clone(), alert(&d, Kind::Approval, true));
    let p = state
        .open(&f.phone, &notice, Action::AllowOnce, 1000)
        .unwrap();
    let claim = p.claim.as_ref().unwrap();
    assert_eq!(
        p.opened(&notice),
        json!({
            "device":f.phone,"notice":notice,"terminal":"t","session":"s","turn":"turn-1","kind":"approval","expires":1300,
            "approval":{"claim":claim,"instance":"provider-a","kind":"read","question":"src/lib.rs","subject":"src/lib.rs","detail":"","path":"/fixture/src/lib.rs"}
        })
    );
    let raw = json!({"op":"pushanswer","claim":claim,"request":format!("push-{notice}"),"terminal":"t",
        "session":"s","turn":"turn-1","question":"src/lib.rs","subject":"src/lib.rs","detail":"","path":"/fixture/src/lib.rs"});
    let answer = |device: &str, wire: Value| {
        let op = serde_json::from_value(wire).unwrap();
        p.answer(device, &op)
            .map(|req| serde_json::to_value(req).unwrap())
            .map_err(|e| e.to_string())
    };
    for field in [
        "terminal", "session", "turn", "claim", "question", "subject", "detail", "path",
    ] {
        let mut altered = raw.clone();
        altered[field] = json!("different");
        assert_eq!(
            answer(&f.phone, altered),
            Err("push notice unavailable".into())
        );
    }
    assert_eq!(
        answer("another", raw.clone()),
        Err("push notice unavailable".into())
    );
    assert_eq!(
        answer(&f.phone, raw),
        Ok(json!({"Once":{
            "request":{"client":format!("push:{}",f.phone),"id":format!("push-{notice}")},
            "inner":{"PhoneApproval":{"id":"t","target":{"session":"s","turn":"turn-1"},"device":f.phone,
                "revision":p.revision,"question":"src/lib.rs","expires":1300,"token":"local-only"}}
        }}))
    );
}

#[test]
fn a_paired_alternate_route_can_only_disable_and_fences_old_enrollments() {
    // Advertising delivery here would disclose tokens. Removing the epoch check
    // would let an old socket register again after the off acknowledgement.
    let f = Fixture::new();
    let d = f.register();
    let mut alternate = f.access.clone();
    alternate.relay = Some("ws://alternate.invalid".into());
    alternate.push = Some(f.hub.session(&d, false));
    let ops = [
        "pushdisable",
        "push",
        "pushopen",
        "pushanswer",
        "pushreminder",
    ];
    assert_eq!(
        ops.map(|op| advertised(&alternate, op)),
        [true, false, false, false, false]
    );
    assert_eq!(
        ops.map(|op| advertised(&f.access, op)),
        [true, true, true, true, true]
    );
    let rpc = |v| request(&f.socket, &alternate, &v).map_err(|e| e.to_string());
    assert_eq!(rpc(register()), Err("push notice unavailable".into()));
    assert_eq!(
        rpc(json!({"op":"push","enabled":false,"id":1})),
        Ok(json!({"enabled":false}))
    );
    assert_eq!(f.send(register()), Err("push pairing unavailable".into()));
    let mut current = f.access.clone();
    let after = f.phone();
    assert_eq!(after.push, None);
    current.push = Some(f.hub.session(&after, true));
    assert_eq!(
        request(&f.socket, &current, &register()).map_err(|e| e.to_string()),
        Ok(json!({"enabled":true}))
    );
}

#[test]
fn changing_only_the_delivery_route_keeps_the_original_notice_revision() {
    // Rotating on a relay race would make an otherwise active cold-start tap stale.
    let mut f = Fixture::new();
    let d = f.register();
    let mut expected = d.push.unwrap();
    let route = "wss://other.invalid";
    f.hub.0.lock().unwrap().paths.insert(
        route.into(),
        Tunnel {
            project: PROJECT.into(),
            sender: f._tx.downgrade(),
        },
    );
    f.access.relay = Some(route.into());
    expected.relay = route.into();
    assert_eq!(f.register().push, Some(expected));
}

#[test]
fn an_older_disable_cannot_delete_a_reenabled_subscription() {
    // Checking only renewals would let the old relay clear the second explicit grant.
    let f = Fixture::new();
    let d = f.register();
    let mut earlier = f.access.clone();
    earlier.push = Some(f.hub.session(&d, false));
    let off = json!({"op":"push","enabled":false,"id":1});
    let stale_off = || request(&f.socket, &earlier, &off).map_err(|e| e.to_string());
    assert_eq!(f.send(off.clone()), Ok(json!({"enabled":false})));
    assert_eq!(stale_off(), Ok(json!({"enabled":false})));
    let mut interim = f.access.clone();
    interim.push = Some(f.hub.session(&f.phone(), false));
    let expected = f.register().push;
    assert_eq!(stale_off(), Err("push pairing unavailable".into()));
    assert_eq!(
        request(&f.socket, &interim, &off).map_err(|e| e.to_string()),
        Err("push pairing unavailable".into())
    );
    assert_eq!(f.phone().push, expected);
    assert_eq!(f.send(off.clone()), Ok(json!({"enabled":false})));
    assert_eq!(f.phone().push, None);
}

#[test]
fn opting_out_cancels_only_this_phones_queued_deliveries_on_the_original_path() {
    // Clearing local state without a cancel frame would leave the relay free to retry.
    let mut f = Fixture::new();
    let phone = f.register();
    let revision = phone.push.unwrap().revision;
    let notice = "ab".repeat(16);
    for (id, device) in [
        (notice.clone(), f.phone.clone()),
        ("cd".repeat(16), "other".into()),
    ] {
        f.hub.0.lock().unwrap().receipts.insert(
            id,
            Receipt {
                relay: RELAY.into(),
                device,
                revision: revision.clone(),
                event: [0; 32],
                allow_once: false,
                expires: devices::now() + 3600,
            },
        );
    }
    assert_eq!(
        f.send(json!({"id":2,"op":"push","enabled":false})),
        Ok(json!({"enabled":false}))
    );
    let cancel = f.rx.try_recv().unwrap().into_text().unwrap();
    assert_eq!(
        (
            serde_json::from_str::<Frame>(&cancel).unwrap(),
            f.rx.try_recv().err(),
            f.hub
                .0
                .lock()
                .unwrap()
                .receipts
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        ),
        (
            Frame::PushCancel { notice },
            Some(mpsc::error::TryRecvError::Empty),
            vec!["cd".repeat(16)]
        )
    );
}
