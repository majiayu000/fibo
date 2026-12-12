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
        [2, 3, 4].map(|p| config.service(p).map(|s| s.ready())),
        [
            None,
            None,
            Some(Frame::PushReady {
                project: PROJECT.into()
            })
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
            Failed
        ]
    );
}
