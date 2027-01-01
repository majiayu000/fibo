//! Cross-language RPC op and core DTO wire contract between `fibo-remote` (Rust) and
//! `mobile/` (TypeScript), pinned in `vectors/ops_v1.json`. Run with
//! `MOORING_WRITE_VECTORS=1` after a deliberate protocol change to refresh the vector file.
use fibo_remote::{
    asks::{HooksAsk, TrustAsk, UpdateAsk},
    cards::{AgentControls, ContinueAfter, Todo, TodoNote, WaitKind},
    ops::{is_capability, is_rpc_op, CAPABILITIES, OPS},
    pass_on::{Handover, HandoverAgent},
    protocol::{
        AgentChoice, AgentChoices, Card, Chat, Diff, DiffFile, FileLines, FileRead, Hello, Launch,
        LaunchState, List, Machine, Message, ModelChoice, Other, OtherKind, Phase, Sent, Space,
        Speaker, Stop, Tools, VERSION,
    },
    role::Role,
    search::{Found, Match},
    subagent::{Subagent, Workflow, WorkflowStep},
    usage::{AgentQuota, QuotaWindow, Quotas},
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn keys_of(value: &Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .expect("expected JSON object")
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

fn wait_kind_wire(kind: WaitKind) -> &'static str {
    match kind {
        WaitKind::Browser => "browser",
        WaitKind::Form => "form",
        WaitKind::FreeInput => "free_input",
        WaitKind::Choices => "choices",
        WaitKind::QueuedQuestion => "queued_question",
        WaitKind::Question => "question",
        WaitKind::Menu => "menu",
        WaitKind::Plan => "plan",
        WaitKind::PlanManual => "plan_manual",
    }
}

fn phase_wire(phase: Phase) -> &'static str {
    match phase {
        Phase::Working => "working",
        Phase::Waiting => "waiting",
        Phase::Idle => "idle",
        Phase::Shell => "shell",
    }
}

fn sample_machine() -> Machine {
    Machine {
        id: "mach-1".into(),
        name: "Studio Mac".into(),
        agent_names: BTreeMap::from([
            ("claude".into(), "Claude Code".into()),
            ("codex".into(), "Codex".into()),
        ]),
    }
}

fn sample_card() -> Card {
    let nested_agent = Subagent {
        id: "sub-2".into(),
        name: "tests".into(),
        started: 1_764_999_920,
        ended: None,
        foreground: false,
        stopped: false,
        workflow: None,
    };
    let workflow = Workflow {
        run: "run-1".into(),
        phase: "verify".into(),
        phases: vec!["plan".into(), "verify".into()],
        steps: vec![WorkflowStep {
            key: "step-1".into(),
            phase: "verify".into(),
            agent: nested_agent,
        }],
        detailed: true,
        journal: true,
        total: 2,
    };
    Card {
        agent_name: "Claude Code".into(),
        controls: Some(AgentControls {
            steer: true,
            send_now: true,
            effort: true,
            suggestion: true,
            busy_input: Some("steer".into()),
            tools: Some(true),
        }),
        id: "term-1".into(),
        space: "sp-1".into(),
        tab: "tab-1".into(),
        cwd: "/Users/dev/project".into(),
        phase: Phase::Waiting,
        agent: Some("claude".into()),
        session: Some("sess-1".into()),
        title: Some("Add contract tests".into()),
        approval: Some("Allow running cargo test?".into()),
        waiting: Some("Choose an option".into()),
        wait_kind: Some(WaitKind::Choices),
        run: Some("execution".into()),
        wait_instance: Some("wait-17".into()),
        status: Some("waiting".into()),
        status_label: Some("等你回答".into()),
        needs_you: true,
        trust: Some(TrustAsk {
            question: "Trust this folder?".into(),
            folder: "/Users/dev/project".into(),
        }),
        update: Some(UpdateAsk {
            question: "Update to 0.2.0?".into(),
        }),
        hooks: Some(HooksAsk {
            question: "4 hooks are new or changed.".into(),
        }),
        column: Some("needs".into()),
        note: Some("Shared daemon".into()),
        note_why: Some("Send the first message to link it".into()),
        turn: Some("turn-7".into()),
        outcome: Some("open".into()),
        reminder_due: true,
        outcome_seen: Some(json!("Open")),
        outcome_version: Some("ver-42".into()),
        updated: Some(1_765_000_000),
        branch: Some("feat/contract".into()),
        running_since: Some(1_764_999_900),
        doing: Some("cargo test".into()),
        error: Some("API Error: 529 Overloaded".into()),
        workflows: vec!["review 1/2".into()],
        model: Some("claude-opus-4".into()),
        permission: Some("default".into()),
        permission_full: Some(false),
        subagents: vec![Subagent {
            id: "sub-1".into(),
            name: "code-review".into(),
            started: 1_764_999_910,
            ended: Some(1_764_999_950),
            foreground: true,
            stopped: false,
            workflow: Some(workflow),
        }],
        subagents_line: Some("子代理 1 完成".into()),
        continue_after: Some(ContinueAfter {
            ticked: Some(true),
            line: Some("约 15:01 接着做".into()),
        }),
        home: Some("sp-2".into()),
        launch: Some(Launch {
            state: LaunchState::Failed,
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            label: "没启动起来".into(),
            line: "Claude Code 没启动起来 · 退出码 1".into(),
            prompt: Some("Add contract tests".into()),
            session: Some("sess-0".into()),
        }),
        pass_on: vec!["codex".into()],
        choice_notes: vec!["Straight into main".into(), String::new()],
        own_answer: true,
    }
}

fn sample_other() -> Other {
    Other {
        session: "sess-9".into(),
        kind: OtherKind::Background,
        title: "Nightly checks".into(),
        agent: "claude".into(),
        agent_name: "Claude Code".into(),
        space: "sp-1".into(),
        cwd: "/Users/dev/project".into(),
        phase: Phase::Idle,
        status: "review".into(),
        status_label: "等你验收".into(),
        needs_you: true,
        reminder_due: true,
        detail: "Nightly checks finished.".into(),
        updated: 1_765_000_000,
        resumable: true,
        turn: Some("turn-2".into()),
        outcome: Some("open".into()),
        outcome_seen: Some(json!("Open")),
        outcome_version: Some("ver-9".into()),
    }
}

fn sample_todo() -> Todo {
    Todo {
        agent_name: "Codex".into(),
        id: "todo-1".into(),
        space: "sp-1".into(),
        title: "Verify mobile contract".into(),
        agent: "codex".into(),
        state: Some("working".into()),
        state_label: Some("在跑".into()),
        outcome_seen: Some(json!("Open")),
        outcome_version: Some("todo-ver-1".into()),
        said: "Keep Rust and TS in sync".into(),
        acceptance: vec!["cargo test passes".into(), "bun test passes".into()],
        notes: vec![TodoNote {
            at: 1_765_000_010,
            text: "Added ops_v1.json".into(),
        }],
        created: Some(1_765_000_000),
        terminal: Some("term-1".into()),
        session: Some("sess-9".into()),
        due: Some("2025-12-04".into()),
        due_label: Some("已到期 2 天".into()),
        overdue: true,
        due_today: false,
        waiting: Some(1),
        waiting_label: Some("1 个要你处理".into()),
    }
}

fn sample_quota_report() -> Quotas {
    Quotas {
        agents: vec![AgentQuota {
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            plan: "max".into(),
            at: 1_765_000_020,
            fresh_until: Some(1_765_003_620),
            windows: vec![QuotaWindow {
                minutes: 300,
                level: "high".into(),
                used: 42,
                resets_at: 1_765_010_000,
            }],
        }],
    }
}

fn sample_list_reply() -> List {
    List {
        machine: sample_machine(),
        spaces: vec![Space {
            id: "sp-1".into(),
            name: "fibo".into(),
            cwd: "/Users/dev/project".into(),
            waiting: None,
        }],
        quiet: vec![Space {
            id: "sp-2".into(),
            name: "archive".into(),
            cwd: "/Users/dev/archive".into(),
            waiting: Some(2),
        }],
        terminals: vec![sample_card()],
        todos: vec![sample_todo()],
        others: vec![sample_other()],
        others_more: 3,
        warnings: vec!["工作区保存失败：disk full".into()],
    }
}

fn sample_agent_choices() -> AgentChoices {
    let choice = |id: &str, name: &str, installed, own: bool| AgentChoice {
        id: id.into(),
        name: name.into(),
        installed,
        message: id != "kimi",
        images: own,
        last: true,
        last_message: own,
        models: if own {
            vec![ModelChoice {
                key: "gpt-6.2-sol".into(),
                label: "GPT-6.2-Sol".into(),
                detail: "Fast, go-to model".into(),
                efforts: vec!["low".into(), "high".into()],
                older: false,
            }]
        } else {
            vec![]
        },
        default_model: own.then(|| "gpt-6.2-sol".into()),
    };
    AgentChoices {
        agents: vec![
            choice("codex", "Codex", Some(true), true),
            choice("grok", "Grok Build", Some(false), false),
            choice("kimi", "Kimi Code", None, false),
        ],
        default: "codex".into(),
    }
}

fn sample_chat() -> Chat {
    let tools = Tools {
        commands: 1,
        files: vec![FileLines {
            path: "src/lib.rs".into(),
            added: 3,
            removed: 1,
        }],
        took: 42,
        calls: 2,
    };
    Chat {
        session: "sess-1".into(),
        generation: "gen-1".into(),
        messages: vec![Message {
            seq: 4097,
            at: 1_765_000_000,
            role: Speaker::Agent,
            text: "Starting".into(),
            tools: Some(tools.clone()),
        }],
        more: true,
        partial: true,
        stops: vec![Stop {
            seq: 12_289,
            at: 1_765_000_060,
            label: "停下了".into(),
            tools,
        }],
    }
}

fn sample_handover() -> Handover {
    Handover {
        agents: vec![HandoverAgent {
            id: "codex".into(),
            name: "Codex".into(),
        }],
        text: "接手一段对话".into(),
    }
}

fn sample_found() -> Found {
    Found {
        matches: vec![Match {
            session: "sess-1".into(),
            title: "Add contract tests".into(),
            terminal: Some("term-1".into()),
            space: "sp-1".into(),
            cwd: "/Users/dev/project".into(),
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            at: 1_765_000_000,
            role: Speaker::Agent,
            text: "…the contract tests pass…".into(),
            highlights: vec![[5, 13]],
        }],
        next: Some("cursor".into()),
    }
}

fn sample_hello_reply() -> Hello {
    Hello {
        version: VERSION,
        machine: sample_machine(),
        ops: OPS.iter().map(|op| (*op).to_owned()).collect(),
        role: Role::Full,
        requests: true,
        os: Some("macos".into()),
        app_version: Some("0.1.6".into()),
        relays: vec!["https://relay.example.com".into()],
        relay_migration: Some("mig-1".into()),
    }
}

fn sample_diff() -> Diff {
    Diff {
        cwd: "/Users/dev/project".into(),
        branch: "main".into(),
        files: vec![DiffFile {
            path: "src/main.rs".into(),
            added: 1,
            removed: 1,
            status: "M".into(),
            patch: "@@ -1,1 +1,1 @@\n-old\n+new\n".into(),
            truncated: false,
            note: Some("Changed since".into()),
        }],
        added: 1,
        removed: 1,
        truncated: false,
        checks: vec![],
        summary: true,
        turn_began: Some(1_765_000_000),
    }
}

fn sample_file_read() -> FileRead {
    FileRead {
        path: "/Users/dev/project/shot.png".into(),
        image: Some("iVBORw0KGgo=".into()),
        mime: Some("image/png".into()),
        shrunk: true,
        ..Default::default()
    }
}

fn sample_held_reply() -> Sent {
    Sent {
        draft: Some("half a sentence".into()),
        draft_instance: Some("draft-17".into()),
    }
}

fn build_contract() -> Value {
    let rpc_ops: Vec<&str> = OPS.iter().copied().filter(|op| is_rpc_op(op)).collect();
    let card = sample_card();
    let card_val = serde_json::to_value(&card).unwrap();
    let card_minimal: Card = serde_json::from_value(json!({
        "id": "term-legacy",
        "space": "sp-1",
        "tab": "tab-legacy",
        "cwd": "/Users/dev/project",
        "phase": "shell"
    }))
    .unwrap();
    let card_minimal_val = serde_json::to_value(&card_minimal).unwrap();
    let todo = sample_todo();
    let todo_val = serde_json::to_value(&todo).unwrap();
    let quota = sample_quota_report();
    let quota_val = serde_json::to_value(&quota).unwrap();
    let list = sample_list_reply();
    let list_val = serde_json::to_value(&list).unwrap();
    let hello = sample_hello_reply();
    let hello_val = serde_json::to_value(&hello).unwrap();
    let chat_val = serde_json::to_value(sample_chat()).unwrap();
    let choices_val = serde_json::to_value(sample_agent_choices()).unwrap();
    let handover_val = serde_json::to_value(sample_handover()).unwrap();
    let found_val = serde_json::to_value(sample_found()).unwrap();
    let diff_val = serde_json::to_value(sample_diff()).unwrap();
    let file_val = serde_json::to_value(sample_file_read()).unwrap();
    let held_val = serde_json::to_value(sample_held_reply()).unwrap();

    let wait_kinds = [
        WaitKind::Browser,
        WaitKind::Form,
        WaitKind::FreeInput,
        WaitKind::Choices,
        WaitKind::QueuedQuestion,
        WaitKind::Question,
        WaitKind::Menu,
        WaitKind::Plan,
        WaitKind::PlanManual,
    ];
    let phases = [Phase::Working, Phase::Waiting, Phase::Idle, Phase::Shell];

    let fields = json!({
        "Card": keys_of(&card_val),
        "AgentControls": keys_of(&card_val["controls"]),
        "Subagent": keys_of(&card_val["subagents"][0]),
        "Workflow": keys_of(&card_val["subagents"][0]["workflow"]),
        "WorkflowStep": keys_of(&card_val["subagents"][0]["workflow"]["steps"][0]),
        "Todo": keys_of(&todo_val),
        "TodoNote": keys_of(&todo_val["notes"][0]),
        "QuotaReport": keys_of(&quota_val),
        "AgentQuota": keys_of(&quota_val["agents"][0]),
        "QuotaWindow": keys_of(&quota_val["agents"][0]["windows"][0]),
        "ListReply": keys_of(&list_val),
        "Other": keys_of(&list_val["others"][0]),
        "Launch": keys_of(&card_val["launch"]),
        "Space": keys_of(&list_val["quiet"][0]),
        "HelloReply": keys_of(&hello_val),
        "ContinueAfter": keys_of(&card_val["continue_after"]),
        "Chat": keys_of(&chat_val),
        "Message": keys_of(&chat_val["messages"][0]),
        "Stop": keys_of(&chat_val["stops"][0]),
        "Tools": keys_of(&chat_val["stops"][0]["tools"]),
        "AgentChoices": keys_of(&choices_val),
        "AgentChoice": keys_of(&choices_val["agents"][0]),
        "ModelChoice": keys_of(&choices_val["agents"][0]["models"][0]),
        "Handover": keys_of(&handover_val),
        "HandoverAgent": keys_of(&handover_val["agents"][0]),
        "Found": keys_of(&found_val),
        "Match": keys_of(&found_val["matches"][0]),
        "Diff": keys_of(&diff_val),
        "DiffFile": keys_of(&diff_val["files"][0]),
        "FileRead": keys_of(&file_val),
        "SendReply": keys_of(&held_val),
    });

    json!({
        "about": "Cross-language RPC op and core DTO wire contract between fibo-remote (Rust) and mobile (TypeScript).",
        "protocol_version": VERSION,
        "ops": OPS,
        "capabilities": CAPABILITIES,
        "rpc_ops": rpc_ops,
        "wait_kinds": wait_kinds.map(wait_kind_wire),
        "phases": phases.map(phase_wire),
        "fields": fields,
        "samples": {
            "card": card_val,
            "card_minimal": card_minimal_val,
            "todo": todo_val,
            "quota_report": quota_val,
            "list_reply": list_val,
            "hello_reply": hello_val,
            "agent_choices": choices_val,
            "chat": chat_val,
            "handover": handover_val,
            "found": found_val,
            "send_held": held_val,
        }
    })
}

fn read_vector_file() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("vectors/ops_v1.json");
    if std::env::var_os("MOORING_WRITE_VECTORS").is_some() {
        let now = build_contract();
        std::fs::write(&path, serde_json::to_string_pretty(&now).unwrap() + "\n").unwrap();
    }
    serde_json::from_str(&std::fs::read_to_string(&path).expect("missing vectors/ops_v1.json"))
        .expect("invalid JSON in vectors/ops_v1.json")
}

#[test]
fn ops_list_matches_fibo_remote_ops_exactly() {
    let vector = read_vector_file();
    let vector_ops: Vec<&str> = vector["ops"]
        .as_array()
        .expect("ops must be an array")
        .iter()
        .map(|v| v.as_str().expect("op must be string"))
        .collect();
    let vector_set: BTreeSet<&str> = vector_ops.iter().copied().collect();
    let rust_set: BTreeSet<&str> = OPS.iter().copied().collect();
    assert_eq!(
        vector_ops.len(),
        vector_set.len(),
        "duplicate op in ops_v1.json"
    );
    assert_eq!(
        OPS.len(),
        rust_set.len(),
        "duplicate op in fibo_remote::ops::OPS"
    );
    assert_eq!(
        vector_set, rust_set,
        "vectors/ops_v1.json ops drifted from fibo_remote::ops::OPS"
    );

    let vector_caps: BTreeSet<&str> = vector["capabilities"]
        .as_array()
        .expect("capabilities must be an array")
        .iter()
        .map(|v| v.as_str().expect("capability must be string"))
        .collect();
    let rust_caps: BTreeSet<&str> = CAPABILITIES.iter().copied().collect();
    assert_eq!(vector_caps, rust_caps);

    let vector_rpc: BTreeSet<&str> = vector["rpc_ops"]
        .as_array()
        .expect("rpc_ops must be an array")
        .iter()
        .map(|v| v.as_str().expect("rpc op must be string"))
        .collect();
    let rust_rpc: BTreeSet<&str> = OPS.iter().copied().filter(|op| is_rpc_op(op)).collect();
    assert_eq!(vector_rpc, rust_rpc);
    assert!(
        rust_rpc.len() >= 42,
        "expected at least 42 callable RPC ops, found {}",
        rust_rpc.len()
    );
    for cap in &rust_caps {
        assert!(is_capability(cap));
        assert!(!vector_rpc.contains(cap));
    }
}

#[test]
fn dto_top_level_fields_and_samples_match_contract() {
    let vector = read_vector_file();
    let generated = build_contract();
    assert_eq!(
        generated, vector,
        "vectors/ops_v1.json drifted from fibo-remote DTO serialization; update both Rust and TS"
    );

    let assert_field_set = |name: &str, value: &Value| {
        let expected: BTreeSet<String> = vector["fields"][name]
            .as_array()
            .unwrap_or_else(|| panic!("missing fields.{name} in ops_v1.json"))
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        let actual: BTreeSet<String> = keys_of(value).into_iter().collect();
        assert_eq!(actual, expected, "{name} serialized fields drifted");
    };

    let card_value = serde_json::to_value(sample_card()).unwrap();
    assert_field_set("Card", &card_value);
    assert_field_set("AgentControls", &card_value["controls"]);
    assert_field_set("Subagent", &card_value["subagents"][0]);
    assert_field_set("Workflow", &card_value["subagents"][0]["workflow"]);
    assert_field_set(
        "WorkflowStep",
        &card_value["subagents"][0]["workflow"]["steps"][0],
    );

    assert_field_set("Launch", &card_value["launch"]);
    assert_field_set("Other", &serde_json::to_value(sample_other()).unwrap());

    let todo_value = serde_json::to_value(sample_todo()).unwrap();
    assert_field_set("Todo", &todo_value);
    assert_field_set("TodoNote", &todo_value["notes"][0]);

    let quota_value = serde_json::to_value(sample_quota_report()).unwrap();
    assert_field_set("QuotaReport", &quota_value);
    assert_field_set("AgentQuota", &quota_value["agents"][0]);
    assert_field_set("QuotaWindow", &quota_value["agents"][0]["windows"][0]);

    let list_value = serde_json::to_value(sample_list_reply()).unwrap();
    assert_field_set("ListReply", &list_value);

    let hello_value = serde_json::to_value(sample_hello_reply()).unwrap();
    assert_field_set("HelloReply", &hello_value);

    // Every sample in ops_v1.json must deserialize cleanly back into Rust wire types.
    let parsed_card: Card = serde_json::from_value(vector["samples"]["card"].clone()).unwrap();
    assert_eq!(parsed_card, sample_card());
    let _parsed_minimal: Card =
        serde_json::from_value(vector["samples"]["card_minimal"].clone()).unwrap();
    let parsed_todo: Todo = serde_json::from_value(vector["samples"]["todo"].clone()).unwrap();
    assert_eq!(parsed_todo, sample_todo());
    let parsed_quota: Quotas =
        serde_json::from_value(vector["samples"]["quota_report"].clone()).unwrap();
    assert_eq!(parsed_quota, sample_quota_report());
    let parsed_list: List =
        serde_json::from_value(vector["samples"]["list_reply"].clone()).unwrap();
    assert_eq!(parsed_list, sample_list_reply());
    let parsed_hello: Hello =
        serde_json::from_value(vector["samples"]["hello_reply"].clone()).unwrap();
    assert_eq!(parsed_hello, sample_hello_reply());
    let parsed_choices: AgentChoices =
        serde_json::from_value(vector["samples"]["agent_choices"].clone()).unwrap();
    assert_eq!(parsed_choices, sample_agent_choices());
    let handover: Handover = serde_json::from_value(vector["samples"]["handover"].clone()).unwrap();
    assert_eq!(handover, sample_handover());
    let found: Found = serde_json::from_value(vector["samples"]["found"].clone()).unwrap();
    assert_eq!(found, sample_found());
    let mut old = vector["samples"]["found"].clone();
    old["matches"][0]
        .as_object_mut()
        .unwrap()
        .remove("highlights");
    let old: Found = serde_json::from_value(old).unwrap();
    assert!(old.matches[0].highlights.is_empty());

    for kind in vector["wait_kinds"].as_array().unwrap() {
        let decoded: WaitKind = serde_json::from_value(kind.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), *kind);
    }
    for phase in vector["phases"].as_array().unwrap() {
        let decoded: Phase = serde_json::from_value(phase.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), *phase);
    }
}
