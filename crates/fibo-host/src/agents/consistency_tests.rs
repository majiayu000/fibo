//! Guards sibling consistency across all coded and declared Agent adapters:
//! temporary-directory hiding, unattended machine-prompt hiding, custom-name preservation,
//! stale-choices clearing, monotonic `updated`, and `Turn::Error` error text.
use super::*;
use crate::content::Parser;
use fibo_core::content::{Source, Turn, TEMPORARY_DIRECTORY};
use fibo_core::model::Agent;
use serde_json::json;

fn feed(p: &mut Parser, runtime: Agent, records: &[Value]) {
    for (i, r) in records.iter().enumerate() {
        p.add(
            runtime,
            &serde_json::to_vec(r).unwrap(),
            Source {
                offset: i as u64 + 1,
                ..Default::default()
            },
        );
    }
}

#[test]
fn temporary_directory_and_machine_prompt_hide_every_adapter() {
    let machine = "This is an unattended background refresh: update status";

    // Dsh
    let mut p = Parser::default();
    feed(
        &mut p,
        Agent::Dsh,
        &[json!({"type":"session","id":"s1","cwd":"/tmp/scratch"})],
    );
    assert_eq!(p.card.hidden_reason, TEMPORARY_DIRECTORY);
    let mut p = Parser::default();
    feed(
        &mut p,
        Agent::Dsh,
        &[
            json!({"type":"session","id":"s2","cwd":"/repo"}),
            json!({"type":"user/message","data":{"source":{"kind":"user"},"content":machine}}),
        ],
    );
    assert!(!p.card.hidden_reason.is_empty());

    // Hermes
    let mut p = Parser::default();
    feed(
        &mut p,
        Agent::Hermes,
        &[json!({"type":"session","session_id":"h1","cwd":"/private/tmp/work"})],
    );
    assert_eq!(p.card.hidden_reason, TEMPORARY_DIRECTORY);
    let mut p = Parser::default();
    feed(
        &mut p,
        Agent::Hermes,
        &[
            json!({"type":"session","session_id":"h2","cwd":"/repo"}),
            json!({"role":"user","content":machine}),
        ],
    );
    assert!(!p.card.hidden_reason.is_empty());

    // Droid
    let mut p = Parser::default();
    feed(
        &mut p,
        Agent::Droid,
        &[json!({"type":"session_start","id":"d1","lastCwd":"/var/tmp/scratch"})],
    );
    assert_eq!(p.card.hidden_reason, TEMPORARY_DIRECTORY);
    let mut p = Parser::default();
    feed(
        &mut p,
        Agent::Droid,
        &[
            json!({"type":"session_start","id":"d2","cwd":"/repo"}),
            json!({"type":"message","id":"u","message":{"role":"user","content":machine}}),
        ],
    );
    assert!(!p.card.hidden_reason.is_empty());

    // Pi and Omp
    for agent in [Agent::Pi, Agent::Omp] {
        let mut p = Parser::default();
        feed(
            &mut p,
            agent,
            &[json!({"type":"session","id":"p1","cwd":"/tmp/pi"})],
        );
        assert_eq!(p.card.hidden_reason, TEMPORARY_DIRECTORY, "{agent:?}");
        let mut p = Parser::default();
        feed(
            &mut p,
            agent,
            &[
                json!({"type":"session","id":"p2","cwd":"/repo"}),
                json!({"type":"message","id":"u","message":{"role":"user","content":machine}}),
            ],
        );
        assert!(!p.card.hidden_reason.is_empty(), "{agent:?}");
    }

    // Qoder workspace-directories header
    let mut p = Parser::default();
    feed(
        &mut p,
        Agent::Qoder,
        &[json!({"type":"workspace-directories","sessionId":"q1","directories":["/tmp/q"]})],
    );
    assert_eq!(p.card.hidden_reason, TEMPORARY_DIRECTORY);

    // Kimi (observe_file + machine prompt)
    let root = std::env::temp_dir().join(format!("kl-kimi-tmp-{}", uuid::Uuid::new_v4().simple()));
    let session = root.join("sessions/wd/session_4dafec87-5521-4d57-9414-b0efe57f26ff");
    let wire = session.join("agents/main/wire.jsonl");
    std::fs::create_dir_all(wire.parent().unwrap()).unwrap();
    std::fs::write(
        session.join("state.json"),
        r#"{"version":2,"cwd":"/tmp/k"}"#,
    )
    .unwrap();
    let mut p = Parser::default();
    adapter(Agent::Kimi).observe_file(&mut p, &wire);
    assert_eq!(p.card.hidden_reason, TEMPORARY_DIRECTORY);
    let _ = std::fs::remove_dir_all(&root);

    let mut p = Parser::default();
    feed(
        &mut p,
        Agent::Kimi,
        &[json!({"type":"turn.prompt","time":10000,"input":machine})],
    );
    assert!(!p.card.hidden_reason.is_empty());

    // Gemini (observe_file + machine prompt)
    let root = std::env::temp_dir().join(format!("kl-gem-tmp-{}", uuid::Uuid::new_v4().simple()));
    let chats = root.join("proj/chats");
    std::fs::create_dir_all(&chats).unwrap();
    std::fs::write(root.join("proj/.project_root"), "/tmp/gem\n").unwrap();
    let mut p = Parser::default();
    adapter(Agent::Gemini).observe_file(&mut p, &chats.join("session-1.jsonl"));
    assert_eq!(p.card.hidden_reason, TEMPORARY_DIRECTORY);
    let _ = std::fs::remove_dir_all(&root);

    let mut p = Parser::default();
    feed(
        &mut p,
        Agent::Gemini,
        &[json!({"type":"user","id":"u1","content":machine})],
    );
    assert!(!p.card.hidden_reason.is_empty());
}

#[test]
fn dsh_hermes_and_pi_do_not_overwrite_custom_name() {
    let mut p = Parser::default();
    p.card.name = "User Title".into();
    p.custom_name = true;
    feed(
        &mut p,
        Agent::Dsh,
        &[json!({"type":"session/title","data":{"title":"Auto Title"}})],
    );
    assert_eq!(p.card.name, "User Title");

    let mut p = Parser::default();
    p.card.name = "User Title".into();
    p.custom_name = true;
    feed(
        &mut p,
        Agent::Hermes,
        &[json!({"role":"assistant","content":"ok","title":"Auto Title","finish_reason":"stop"})],
    );
    assert_eq!(p.card.name, "User Title");

    let mut p = Parser::default();
    p.card.name = "User Title".into();
    p.custom_name = true;
    feed(
        &mut p,
        Agent::Pi,
        &[json!({"type":"title_change","title":"Auto Title"})],
    );
    assert_eq!(p.card.name, "User Title");
}

#[test]
fn dsh_kimi_gemini_and_declared_clear_choices_keep_monotonic_updated_and_record_errors() {
    // Dsh: approval clears stale choices; error turn populates card.error.
    let mut p = Parser::default();
    p.card.choices = vec!["A".into(), "B".into()];
    p.card.updated = 500;
    feed(
        &mut p,
        Agent::Dsh,
        &[
            json!({"type":"approval/asked","timestamp":100,"data":{"reason":"Run?"}}),
            json!({"type":"approval/decided","timestamp":200,"data":{"outcome":"allowed"}}),
        ],
    );
    assert!(p.card.choices.is_empty());
    assert_eq!(
        p.card.updated, 500,
        "older timestamp must not move updated backward"
    );
    p.card.choices = vec!["stale".into()];
    feed(
        &mut p,
        Agent::Dsh,
        &[
            json!({"type":"turn/end","timestamp":600,"data":{"reason":{"kind":"error","message":"boom"}}}),
        ],
    );
    assert_eq!(p.card.turn, Turn::Error);
    assert_eq!(p.card.error, "boom");
    assert!(p.card.choices.is_empty());

    // Kimi: out-of-order timestamps never regress updated, choices cleared, error recorded.
    let mut p = Parser::default();
    p.card.choices = vec!["stale".into()];
    p.card.updated = 900;
    feed(
        &mut p,
        Agent::Kimi,
        &[
            json!({"type":"interaction.request","time":100_000,"request":{"action":"Approve"}}),
            json!({"type":"interaction.resolved","time":200_000}),
            json!({"type":"context.append_loop_event","time":50_000,"event":{"type":"content.part","part":{"type":"text","text":"hi"}}}),
            json!({"type":"turn.ended","time":300_000,"reason":"failed","error":"quota exceeded"}),
        ],
    );
    assert_eq!(p.card.updated, 900);
    assert!(p.card.choices.is_empty());
    assert_eq!(p.card.turn, Turn::Error);
    assert_eq!(p.card.error, "quota exceeded");

    // Gemini: rewind clears choices and error.
    let mut p = Parser::default();
    p.card.choices = vec!["A".into()];
    p.card.error = "old".into();
    feed(&mut p, Agent::Gemini, &[json!({"$rewindTo": 1})]);
    assert!(p.card.choices.is_empty());
    assert!(p.card.error.is_empty());

    // Declared: apply_events clears choices and sets error on Turn::Error.
    let rules: Vec<fibo_core::agent::EventRule> = serde_json::from_value(json!([
        {"when": {"/type": "wait"}, "turn": "waiting", "waiting": "/msg"},
        {"when": {"/type": "fail"}, "turn": "error"}
    ]))
    .unwrap();
    let mut p = Parser::default();
    p.card.choices = vec!["old choice".into()];
    declared::apply_events(
        &rules,
        &mut p,
        &json!({"type":"wait","msg":"Need ok"}),
        10,
        &Source::default(),
    );
    assert_eq!(p.card.turn, Turn::Waiting);
    assert!(p.card.choices.is_empty());
    declared::apply_events(
        &rules,
        &mut p,
        &json!({"type":"fail","error":"network down"}),
        20,
        &Source::default(),
    );
    assert_eq!(p.card.turn, Turn::Error);
    assert!(p.card.waiting.is_empty());
    assert_eq!(p.card.error, "network down");
}

/// The window offers 「额度恢复后接着做」 by the declaration, the host asks through the hook.
#[test]
fn an_agent_offered_for_its_limits_is_one_the_host_can_ask() {
    for agent in Agent::all() {
        assert_eq!(
            agent.spec().unwrap().asks_limits,
            adapter(agent).limits().is_some(),
            "{agent:?}"
        );
    }
    let limits = adapter(Agent::Codex).limits().unwrap();
    let home = limits.home(Path::new("/else/where/sessions/2026/12/22/rollout-a.jsonl"));
    assert_eq!(home.as_deref(), Some(Path::new("/else/where")));
}
