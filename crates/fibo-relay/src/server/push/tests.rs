use super::*;
use expo::Result::{Accepted, Failed, Invalid, Ticket};
use fibo_remote::ops::push::{Kind, Language};
use serde_json::json;

const PROJECT: &str = "00000000-0000-4000-8000-000000000001";
fn configured() -> Config {
    let mut config = Config {
        key: Some("fixture-key".into()),
        ..Default::default()
    };
    config
        .configure_push(Some(PROJECT.into()), Some("fixture-access".into()))
        .unwrap();
    config
}

fn delivery() -> Delivery {
    Delivery {
        route: "aa".repeat(32),
        token: serde_json::from_value(json!("ExpoPushToken[unit_test_only]")).unwrap(),
        project: PROJECT.into(),
        notice: "01".repeat(16),
        proof: "02".repeat(32),
        expires: 1300,
        kind: Kind::Approval,
        language: Language::Zh,
        allow_once: true,
    }
}

#[test]
fn setup_requires_an_authenticated_relay_and_a_v4_tunnel() {
    // A public relay, incomplete credentials, malformed headers or an old tunnel cannot advertise.
    for (key, project, access) in [
        (None, Some(PROJECT), Some("fixture-access")),
        (Some("key"), None, Some("fixture-access")),
        (Some("key"), Some("bad"), Some("fixture-access")),
        (Some("key"), Some(PROJECT), Some("fixture-access\r\nleak")),
        (Some("key"), Some(PROJECT), None),
    ] {
        let mut config = Config {
            key: key.map(Into::into),
            ..Default::default()
        };
        let error = config
            .configure_push(project.map(Into::into), access.map(Into::into))
            .unwrap_err();
        assert_eq!((error.kind(),error.to_string(),config.service(4).map(|s| s.ready())), (
            io::ErrorKind::InvalidInput,
            "Expo push needs a private relay registration key, project UUID and Expo access token".into(),
            None,
        ));
    }
    let mut config = configured();
    assert_eq!(
        [2, 3, 4, 5].map(|p| config.service(p).map(|s| s.ready())),
        [
            None,
            None,
            Some(Frame::PushReady {
                project: PROJECT.into()
            }),
            None
        ]
    );
    assert_eq!(format!("{:?}", config.push), "Some(PushService(..))");
    config.key = None;
    assert_eq!(config.service(4).map(|s| s.ready()), None);
    assert_eq!(Config::default().service(4).map(|s| s.ready()), None);
}

#[test]
fn expo_payload_is_a_fixed_template_without_conversation_or_route_data() {
    // Forwarding a route, client text, project ID, or action for a plain wait breaks full equality.
    let mut d = delivery();
    assert_eq!(
        expo::message(&d, 1000),
        json!({
            "to":"ExpoPushToken[unit_test_only]","title":"Fibo","body":"有一项审批在等你",
            "sound":"default","channelId":"fibo","ttl":300,"categoryId":"fiboApproval",
            "data":{"fibo":1,"notice":"01".repeat(16),"proof":"02".repeat(32)}
        })
    );
    d.language = Language::En;
    d.kind = Kind::Waiting;
    d.allow_once = false;
    assert_eq!(
        expo::message(&d, 1299),
        json!({
            "to":"ExpoPushToken[unit_test_only]","title":"Fibo","body":"A question needs your answer",
            "sound":"default","channelId":"fibo","ttl":1,
            "data":{"fibo":1,"notice":"01".repeat(16),"proof":"02".repeat(32)}
        })
    );
}

#[test]
fn malformed_destinations_expiry_replay_and_bursts_do_not_pass_admission() {
    // Removing validation, the short TTL, replay suppression or per-route budget changes this sequence.
    let config = configured();
    let service = config.service(4).unwrap();
    let d = delivery();
    let malformed = [
        Delivery {
            route: "wrong".into(),
            ..d.clone()
        },
        Delivery {
            project: "another".into(),
            ..d.clone()
        },
        Delivery {
            proof: "bad".into(),
            ..d.clone()
        },
        Delivery {
            notice: "a".into(),
            ..d.clone()
        },
        Delivery {
            expires: 1000,
            ..d.clone()
        },
        Delivery {
            expires: 1301,
            ..d.clone()
        },
        Delivery {
            kind: Kind::Error,
            ..d.clone()
        },
        Delivery {
            token: serde_json::from_value(json!("https://invalid.test")).unwrap(),
            ..d.clone()
        },
    ];
    assert_eq!(
        malformed.map(|d| service.admit("owner", &d, 1000)),
        [false; 8]
    );
    assert_eq!(
        [
            service.admit("owner", &d, 1000),
            service.admit("owner", &d, 1000)
        ],
        [true, false]
    );
    let admitted = (0..13)
        .map(|i| {
            let mut next = d.clone();
            next.notice = format!("{i:032x}");
            service.admit("owner", &next, 1000)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        admitted,
        [true, true, true, true, true, true, true, true, true, true, true, false, false]
    );
    let next = Delivery {
        notice: "03".repeat(16),
        ..d
    };
    assert_eq!(
        [
            service.admit("owner", &next, 1059),
            service.admit("owner", &next, 1060)
        ],
        [false, true]
    );
}

#[test]
fn tickets_are_not_receipts_and_only_a_matching_invalid_token_is_retired() {
    // Treating an ok ticket as delivered or retiring a token on any unrelated error fails.
    let ticket = json!({"data":{"status":"ok","id":"fixture-123"}});
    let invalid = json!({"status":"error","details":{"error":"DeviceNotRegistered"}});
    let receipts = json!({"data":{"one":invalid,"two":{"status":"ok"},
        "three":{"status":"error","details":{"error":"InvalidCredentials"}}}});
    assert_eq!(
        [
            expo::parse(&ticket, None),
            expo::parse(&json!({"data":invalid}), None),
            expo::parse(&json!({"data":{"status":"ok"}}), None),
            expo::parse(&json!({"errors":[{"code":"UNAUTHORIZED"}]}), None),
            expo::parse(&receipts, Some("one")),
            expo::parse(&receipts, Some("two")),
            expo::parse(&receipts, Some("three")),
            expo::parse(&receipts, Some("missing")),
        ],
        [
            Ticket("fixture-123".into()),
            Invalid,
            Failed,
            Failed,
            Invalid,
            Accepted,
            Failed,
            expo::Result::Pending
        ]
    );
}

#[test]
fn delivery_and_receipt_retries_have_different_failure_boundaries() {
    // Retrying an ambiguous 5xx send can duplicate a notification. A receipt query is safe to repeat.
    use expo::Result::{Pending, RefusedBusy};
    use hyper::StatusCode;
    let statuses = [
        StatusCode::OK,
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::BAD_GATEWAY,
        StatusCode::UNAUTHORIZED,
    ];
    assert_eq!(
        statuses.map(|status| expo::rejection(status, false)),
        [None, Some(RefusedBusy), Some(Failed), Some(Failed)]
    );
    assert_eq!(
        statuses.map(|status| expo::rejection(status, true)),
        [None, Some(RefusedBusy), Some(Pending), Some(Failed)]
    );
    assert_eq!(
        expo::parse(
            &json!({"data":{"status":"error","details":{"error":"MessageRateExceeded"}}}),
            None
        ),
        RefusedBusy
    );
}

#[tokio::test(start_paused = true)]
async fn temporary_refusal_recomputes_ttl_but_ambiguous_or_expired_sends_are_never_replayed() {
    // Skipping the TTL check or retrying Failed would emit a second request in the last two cases.
    use expo::Result::RefusedBusy;
    for (lifetime, first, expected, ttls) in [
        (300, RefusedBusy, Ticket("accepted".into()), vec![300, 298]),
        (2, RefusedBusy, Failed, vec![2]),
        (300, Failed, Failed, vec![300]),
    ] {
        let config = configured();
        let service = config.service(4).unwrap();
        let started = tokio::time::Instant::now();
        let mut submitted = vec![];
        let d = Delivery {
            expires: 1000 + lifetime,
            ..delivery()
        };
        let mut replies = VecDeque::from([first, Ticket("accepted".into())]);
        let outcome = service
            .send(
                &d,
                || true,
                || 1000 + started.elapsed().as_secs(),
                |body| {
                    submitted.push(body);
                    std::future::ready(replies.pop_front().unwrap())
                },
            )
            .await;
        let sent = ttls
            .into_iter()
            .map(|ttl| {
                json!({
                    "to":"ExpoPushToken[unit_test_only]","title":"Fibo","body":"有一项审批在等你",
                    "sound":"default","channelId":"fibo","ttl":ttl,"categoryId":"fiboApproval",
                    "data":{"fibo":1,"notice":"01".repeat(16),"proof":"02".repeat(32)}
                })
            })
            .collect::<Vec<_>>();
        assert_eq!((outcome, submitted), (expected, sent));
    }
}

#[tokio::test(start_paused = true)]
async fn pending_receipts_use_a_separate_budget_and_recheck_after_transient_failures() {
    // Holding a sender permit or treating the first missing receipt as failure changes this trace.
    let config = configured();
    let service = config.service(4).unwrap();
    let start = tokio::time::Instant::now();
    let mut calls = vec![];
    let mut results = VecDeque::from([expo::Result::Pending, expo::Result::RefusedBusy, Invalid]);
    let (outcome, permits) = {
        let task = service.check(|| {
            calls.push((
                start.elapsed().as_secs(),
                service.checking.available_permits(),
                service.sending.available_permits(),
            ));
            std::future::ready(results.pop_front().unwrap())
        });
        tokio::pin!(task);
        tokio::select! {
            biased;
            _= &mut task => panic!("receipt finished without its delay"),
            _=tokio::task::yield_now()=>(),
        }
        let permits = (
            service.pending.available_permits(),
            service.sending.available_permits(),
            service.receipts.available_permits(),
            service.checking.available_permits(),
        );
        (task.await, permits)
    };
    assert_eq!(
        (
            outcome,
            permits,
            calls,
            service.receipts.available_permits()
        ),
        (
            Invalid,
            (1024, 16, 8191, 4),
            vec![(900, 3, 16), (930, 3, 16), (1050, 3, 16)],
            8192
        )
    );
}

fn simulated(replies: VecDeque<expo::Result>) -> (Arc<Relay>, Arc<Service>, Arc<Agent>) {
    use crate::limit::{Limits, Rules};
    let mut config = configured();
    let service = Arc::get_mut(config.push.as_mut().unwrap()).unwrap();
    service.clock = || 1000;
    *service.client.simulated.lock().unwrap() = Some(expo::Simulation {
        calls: vec![],
        replies,
    });
    let service = config.push.clone().unwrap();
    let relay = Arc::new(Relay {
        config,
        limits: Limits::new(Rules::default()),
        agents: Mutex::default(),
        routes: Mutex::default(),
    });
    let (agent, _rx) = super::super::tests::dummy_agent(4);
    relay
        .register_agent(
            "owner".into(),
            agent.clone(),
            4,
            vec![],
            (vec![delivery().route], vec![]),
        )
        .unwrap();
    (relay, service, agent)
}

fn expected_payload() -> (String, serde_json::Value) {
    (
        "/--/api/v2/push/send".into(),
        json!({
            "to":"ExpoPushToken[unit_test_only]","title":"Fibo","body":"有一项审批在等你",
            "sound":"default","channelId":"fibo","ttl":300,"categoryId":"fiboApproval",
            "data":{"fibo":1,"notice":"01".repeat(16),"proof":"02".repeat(32)}
        }),
    )
}

#[tokio::test(start_paused = true)]
async fn dispatch_frees_send_capacity_before_its_receipt_and_reports_to_the_reconnected_owner() {
    // Moving drop(slot) past check() holds the send backlog for 15 minutes. A stale
    // Weak<Agent> recipient loses the invalidation after the authorized reconnect.
    use super::super::Out;
    use axum::extract::ws::Message;
    let (relay, service, first) = simulated(VecDeque::from([Ticket("accepted".into()), Invalid]));
    service.dispatch(&relay, &first, "owner", delivery());
    tokio::task::yield_now().await;
    let calls = || {
        service
            .client
            .simulated
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .calls
            .clone()
    };
    let budgets = || {
        (
            service.pending.available_permits(),
            service.sending.available_permits(),
            service.receipts.available_permits(),
            service.checking.available_permits(),
        )
    };
    assert_eq!(
        (calls(), budgets()),
        (vec![expected_payload()], (1024, 16, 8191, 4))
    );
    let (next, mut rx) = super::super::tests::dummy_agent(4);
    relay
        .register_agent(
            "owner".into(),
            next,
            4,
            vec![],
            (vec![delivery().route], vec![]),
        )
        .unwrap();
    drop(first);
    tokio::time::advance(RECEIPT_DELAY).await;
    tokio::task::yield_now().await;
    let Out::Msg(Message::Text(t), None) = rx.try_recv().unwrap() else {
        panic!("missing invalidation")
    };
    assert_eq!(
        (
            calls(),
            budgets(),
            serde_json::from_str::<Frame>(&t).unwrap(),
            rx.try_recv().err()
        ),
        (
            vec![
                expected_payload(),
                (
                    "/--/api/v2/push/getReceipts".into(),
                    json!({"ids":["accepted"]})
                )
            ],
            (1024, 16, 8192, 4),
            Frame::PushInvalid {
                notice: "01".repeat(16)
            },
            Some(tokio::sync::mpsc::error::TryRecvError::Empty)
        )
    );
}

#[tokio::test(start_paused = true)]
async fn only_the_current_owner_can_cancel_a_rejected_delivery_before_the_next_attempt() {
    // Skipping the cancellation check issues a second HTTP call after an acknowledged stop.
    let (relay, service, agent) = simulated(VecDeque::from([expo::Result::RefusedBusy, Accepted]));
    service.dispatch(&relay, &agent, "owner", delivery());
    tokio::task::yield_now().await;
    let notice = "01".repeat(16);
    service.cancel(&relay, &agent, "other", &notice);
    let untouched = service.active("owner", &notice);
    let (stale, _rx) = super::super::tests::dummy_agent(4);
    service.cancel(&relay, &stale, "owner", &notice);
    let still_active = service.active("owner", &notice);
    service.cancel(&relay, &agent, "owner", &notice);
    tokio::time::advance(Duration::from_secs(2)).await;
    tokio::task::yield_now().await;
    let trace = service.client.simulated.lock().unwrap();
    let trace = trace.as_ref().unwrap();
    assert_eq!(
        (
            untouched,
            still_active,
            service.active("owner", &notice),
            &trace.calls,
            &trace.replies,
            service.pending.available_permits()
        ),
        (
            true,
            true,
            false,
            &vec![expected_payload()],
            &VecDeque::from([Accepted]),
            1024
        )
    );
}
