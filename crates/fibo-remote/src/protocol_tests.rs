//! Tests of `protocol.rs`, kept beside it to leave that file room.
use super::*;
use serde_json::json;

#[test]
fn requests_are_flat_objects_tagged_by_op() {
    let r = Request {
        id: 7,
        op: Op::Keys {
            terminal: "rt".into(),
            keys: vec!["up".into()],
            request: None,
        },
    };
    assert_eq!(
        serde_json::to_value(&r).unwrap(),
        json!({ "id": 7, "op": "keys", "terminal": "rt", "keys": ["up"] })
    );
    let r: Request = serde_json::from_value(json!({ "id": 1, "op": "list" })).unwrap();
    assert_eq!(r.op, Op::List);
    let r: Request =
        serde_json::from_value(json!({ "id": 2, "op": "send", "terminal": "t", "text": "hi" }))
            .unwrap();
    assert_eq!(r.op.name(), "send");
    assert!(OPS
        .iter()
        .all(|op| op.chars().all(|c| c.is_ascii_lowercase())));
}

#[test]
fn incoming_lines_sort_into_replies_failures_and_streams() {
    let line = |v: Value| serde_json::from_value::<Incoming>(v).unwrap();
    assert!(matches!(
        line(json!({ "id": 1, "ok": {} })),
        Incoming::Reply { id: 1, .. }
    ));
    assert!(matches!(
        line(json!({ "id": 1, "error": "x" })),
        Incoming::Failed { .. }
    ));
    assert!(matches!(
        line(json!({ "error": "x" })),
        Incoming::Error { .. }
    ));
    let Incoming::Stream(s) =
        line(json!({ "stream": 4, "type": "screen", "cols": 80, "rows": 24, "vt": "" }))
    else {
        panic!()
    };
    assert_eq!(
        s.body,
        StreamBody::Screen {
            cols: 80,
            rows: 24,
            vt: String::new()
        }
    );
    let Incoming::Stream(s) = line(
        json!({ "stream": 8, "type": "event", "event": { "event": "done", "terminal": "t", "at": 1 } }),
    ) else {
        panic!()
    };
    let StreamBody::Event { event } = s.body else {
        panic!()
    };
    assert_eq!(
        (event.event.as_str(), event.rest["at"].as_u64()),
        ("done", Some(1))
    );
}
