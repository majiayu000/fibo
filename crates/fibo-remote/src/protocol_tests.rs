//! Tests of `protocol.rs`, kept beside it to leave that file room.
use super::*;
use serde_json::json;

#[test]
fn requests_are_flat_objects_tagged_by_op() {
    let r = Request {
        id: 7,
        op: Op::Keys {
            terminal: "rt".into(),
            keys: crate::ops::KeyInput::Manual(vec!["up".into()]),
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
fn search_space_name_is_optional_and_travels_with_the_cursor() {
    let global = json!({ "id": 3, "op": "search", "query": "word", "before": "older" });
    let mut scoped = global.clone();
    scoped["space_name"] = json!("my project");
    for wire in [global, scoped] {
        let request: Request = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), wire);
    }
}

#[test]
fn worktree_selection_is_opt_in_on_open() {
    let original = json!({ "id": 3, "op": "open", "space": "sp", "request": "req" });
    let mut selected = original.clone();
    selected["worktree"] = json!(true);
    for wire in [original, selected] {
        let request: Request = serde_json::from_value(wire.clone()).unwrap();
        assert!(matches!(&request.op, Op::Open { .. }));
        assert_eq!(serde_json::to_value(request).unwrap(), wire);
    }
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

#[test]
fn every_non_capability_op_in_ops_round_trips_through_typed_op() {
    use std::collections::BTreeSet;
    let samples: Vec<Op> = vec![
        Op::Hello {
            version: Some(VERSION),
            client: Some("dev-1".into()),
        },
        Op::List,
        Op::Push {
            enabled: false,
            enrollment: None,
        },
        Op::PushOpen {
            notice: "01".repeat(16),
            action: crate::ops::push::Action::Open,
        },
        Op::PushAnswer {
            claim: "02".repeat(16),
            request: format!("push-{}", "01".repeat(16)),
            terminal: "t".into(),
            session: "s".into(),
            turn: "1".into(),
            question: "example".into(),
            subject: "example".into(),
            detail: String::new(),
            path: "/repo/example".into(),
        },
        Op::Cards { since: Some(3) },
        Op::Read {
            terminal: "t".into(),
            lines: Some(50),
        },
        Op::Send {
            session: Some("s".into()),
            terminal: "t".into(),
            text: "hi".into(),
            enter: true,
            how: Some("steer".into()),
            request: Some("r".into()),
            images: vec!["/tmp/a.png".into()],
            draft: Some("ask".into()),
            draft_instance: Some("draft-17".into()),
        },
        Op::Keys {
            terminal: "t".into(),
            keys: crate::ops::KeyInput::Manual(vec!["enter".into()]),
            request: None,
        },
        Op::Input {
            terminal: "t".into(),
            data: "YQ==".into(),
            request: None,
        },
        Op::Answer {
            terminal: "t".into(),
            session: Some("s".into()),
            turn: Some("turn-1".into()),
            question: crate::ops::ApprovalQuestion::Observed {
                text: "Allow?".into(),
                instance: "fixture".into(),
            },
            allow: true,
            always: false,
            subject: None,
            detail: None,
            always_label: None,
            request: None,
        },
        Op::Ask {
            terminal: "t".into(),
            session: None,
            turn: None,
        },
        Op::Trust {
            terminal: "t".into(),
            folder: "/tmp".into(),
            trust: crate::ops::FirstChoice::Observed {
                accept: true,
                instance: "trust-1".into(),
            },
            request: None,
        },
        Op::Update {
            terminal: "t".into(),
            update: crate::ops::FirstChoice::Direct(false),
            request: None,
        },
        Op::Hooks {
            terminal: "t".into(),
            hooks: crate::ops::FirstChoice::Direct(false),
            request: None,
        },
        Op::Chat {
            terminal: Some("t".into()),
            session: None,
            after: None,
            before: None,
            limit: Some(50),
            tools: true,
        },
        Op::Events,
        Op::Watch {
            terminal: "t".into(),
            take: false,
        },
        Op::Resize {
            stream: 1,
            cols: 80,
            rows: 24,
        },
        Op::Open {
            cwd: Some("/tmp".into()),
            space: Some("sp".into()),
            agent: Some("claude".into()),
            prompt: Some("go".into()),
            task: Some("task-1".into()),
            images: vec!["/tmp/img.png".into()],
            resume: None,
            worktree: true,
            model: None,
            effort: None,
            request: Some("req".into()),
        },
        Op::End {
            terminal: "t".into(),
            request: None,
        },
        Op::Outcome {
            session: "s".into(),
            outcome: json!("Completed"),
            seen: json!("Open"),
            version: "v1".into(),
            turn: "t1".into(),
            request: None,
        },
        Op::Close { stream: 1 },
        Op::Ping,
        Op::RelayLearned {
            migration: "m1".into(),
        },
        Op::Diff {
            terminal: Some("t".into()),
            cwd: None,
            turn: true,
        },
        Op::Dirs {
            path: Some("~".into()),
            query: None,
        },
        Op::Mkdir {
            path: "/tmp/x".into(),
            request: None,
        },
        Op::Stop {
            terminal: "t".into(),
            session: "s".into(),
            running_turn: "1".into(),
            run: "execution".into(),
            request: None,
        },
        Op::Quota,
        Op::LastSession {
            cwd: "/tmp".into(),
            agent: "claude".into(),
        },
        Op::AddSpace {
            path: "/tmp".into(),
            request: None,
        },
        Op::Usage { since: 0 },
        Op::ToolCalls {
            terminal: Some("t".into()),
            session: None,
            seq: None,
            after: None,
            limit: Some(10),
            last: Some(5),
            stopped: false,
        },
        Op::ToolCall {
            terminal: Some("t".into()),
            session: None,
            call: "c1".into(),
            part: Some("output".into()),
            offset: Some(0),
        },
        Op::Backfill {
            terminal: Some("t".into()),
            session: None,
        },
        Op::TodoAdd {
            title: "ship".into(),
            space: "sp".into(),
            said: Some("details".into()),
            request: Some("r".into()),
        },
        Op::TodoOutcome {
            task: "tk1".into(),
            outcome: json!("Completed"),
            seen: json!("Open"),
            version: "v1".into(),
            request: None,
        },
        Op::Suggestion {
            terminal: "t".into(),
        },
        Op::Modes {
            terminal: "t".into(),
            session: "s".into(),
            turn: "1".into(),
            kind: "model".into(),
        },
        Op::SetMode {
            terminal: "t".into(),
            session: "s".into(),
            turn: "1".into(),
            kind: "model".into(),
            choice: "opus".into(),
            allow_full: false,
            request: None,
        },
        Op::Image {
            data: "iVBORw0KGgo=".into(),
        },
        Op::SpaceQuiet {
            space: "sp".into(),
            quiet: true,
            request: None,
        },
        Op::SendNow {
            terminal: "t".into(),
            session: "s".into(),
            turn: "1".into(),
            request: None,
        },
        Op::File {
            terminal: "t".into(),
            session: Some("s".into()),
            path: "README.md".into(),
        },
        Op::Transcribe {
            audio: "AAAA".into(),
            lang: Some("en".into()),
        },
        Op::Agents,
        Op::ContinueAfter {
            session: "s".into(),
            turn: "1".into(),
            on: true,
            request: None,
        },
        Op::PassOn {
            session: "s".into(),
            turn: "1".into(),
        },
        Op::PassOnStart {
            session: "s".into(),
            turn: "1".into(),
            to: "codex".into(),
            text: "go on".into(),
            request: "r".into(),
        },
        Op::Search {
            query: "parser".into(),
            space_name: None,
            before: None,
            limit: Some(20),
        },
    ];
    let mut typed_names = BTreeSet::new();
    for sample in samples {
        let name = sample.name();
        assert!(typed_names.insert(name), "duplicate Op sample: {name}");
        assert!(
            is_rpc_op(name),
            "typed Op variant {name} must be listed in OPS and not in CAPABILITIES"
        );
        let req = Request {
            id: 42,
            op: sample.clone(),
        };
        let wire = serde_json::to_value(&req).unwrap();
        assert_eq!(wire["op"], name);
        let decoded: Request = serde_json::from_value(wire).unwrap();
        assert_eq!(decoded, req);
    }
    let expected_rpc: BTreeSet<&str> = OPS.iter().copied().filter(|op| is_rpc_op(op)).collect();
    assert_eq!(
        typed_names, expected_rpc,
        "every non-capability entry in OPS must have a typed Op variant"
    );
    for cap in CAPABILITIES {
        assert!(OPS.contains(cap), "capability {cap} missing from OPS");
        assert!(!is_rpc_op(cap), "capability {cap} must not be an RPC op");
    }
}

#[test]
fn wait_kind_serializes_as_stable_snake_case() {
    for (kind, wire) in [
        (WaitKind::Browser, "browser"),
        (WaitKind::Form, "form"),
        (WaitKind::FreeInput, "free_input"),
        (WaitKind::Choices, "choices"),
        (WaitKind::QueuedQuestion, "queued_question"),
        (WaitKind::Question, "question"),
        (WaitKind::Menu, "menu"),
        (WaitKind::Plan, "plan"),
        (WaitKind::PlanManual, "plan_manual"),
    ] {
        assert_eq!(serde_json::to_value(kind).unwrap(), json!(wire));
        assert_eq!(
            serde_json::from_value::<WaitKind>(json!(wire)).unwrap(),
            kind
        );
    }
}

#[test]
fn cards_keep_the_old_host_defaults_and_nested_workflow_shape() {
    let before_subagents = json!({
        "id":"t1", "space":"space", "tab":"tab", "cwd":"repo", "phase":"shell"
    });
    let mut card: Card = serde_json::from_value(before_subagents).unwrap();
    let mut expected = json!({
        "id":"t1", "space":"space", "tab":"tab", "cwd":"repo", "phase":"shell",
        "agent_name":"", "controls":null, "agent":null, "session":null, "title":null,
        "approval":null, "waiting":null, "status":null, "status_label":null,
        "needs_you":false, "permission_full":null
    });
    assert_eq!(serde_json::to_value(&card).unwrap(), expected);

    // A host may know a workflow while some child records still predate task ids.
    use crate::subagent::{Subagent, Workflow, WorkflowStep};
    let child: Subagent = serde_json::from_value(json!({"name":"check","started":12})).unwrap();
    card.phase = Phase::Working;
    card.subagents = vec![Subagent {
        id: "s1".into(),
        name: "review".into(),
        started: 11,
        workflow: Some(Workflow {
            run: "r".into(),
            phase: "tests".into(),
            phases: vec!["tests".into()],
            steps: vec![WorkflowStep {
                key: "first".into(),
                phase: "tests".into(),
                agent: child,
            }],
            detailed: true,
            journal: true,
            total: 1,
        }),
        ..Default::default()
    }];
    expected["phase"] = json!("working");
    expected["subagents"] = json!([{
        "id":"s1", "name":"review", "started":11, "ended":null, "foreground":false, "stopped":false,
        "workflow":{
            "run":"r", "phase":"tests", "phases":["tests"], "detailed":true,
            "journal":true, "total":1, "steps":[{
                "key":"first", "phase":"tests",
                "agent":{"id":"", "name":"check", "started":12, "ended":null, "foreground":false, "stopped":false}
            }]
        }
    }]);
    assert_eq!(serde_json::to_value(&card).unwrap(), expected);
    assert_eq!(serde_json::from_value::<Card>(expected).unwrap(), card);
}
