//! End-to-end mirror + index tests for OpenCode v2 (`session_v2` / `session_message` / `session_part`)
//! and live v1 -> v2 schema cutover using the shipped `plugins/opencode/agent.json`.
use fibo_core::content::{Content, Turn};
use fibo_core::model::Agent;
use fibo_host::{log_index::Index, mirror::Mirror};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

struct Temp(PathBuf);
impl Temp {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "fibo-oc-v2-{name}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn card(index: &Index, path: &Path) -> Content {
    index
        .card(path.to_str().unwrap())
        .unwrap()
        .unwrap_or_else(|| panic!("missing card: {}", path.display()))
}

fn create_v2_tables(db: &Connection) {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_v2(
            id TEXT PRIMARY KEY,
            parent_id TEXT,
            directory TEXT NOT NULL,
            title TEXT,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            time_idle INTEGER,
            idle_outcome TEXT,
            time_busy INTEGER
        );
        CREATE TABLE IF NOT EXISTS session_message(
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            type TEXT NOT NULL,
            seq INTEGER NOT NULL,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            data TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS session_part(
            message_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            ordinal INTEGER NOT NULL,
            type TEXT NOT NULL,
            call_id TEXT,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            data TEXT NOT NULL,
            PRIMARY KEY(message_id, ordinal)
        );",
    )
    .unwrap();
}

#[test]
fn opencode_v2_sessions_upgrade_live_and_project_state_evidence_and_subagents() {
    let f = Temp::new("all");
    let now = fibo_core::content::now() as i64;
    let db_path = f.0.join("opencode.db");
    let db = Connection::open(&db_path).unwrap();

    // 1. Start with OpenCode 1.19.x shape: v1 tables + dormant session_v2/session_message (NO session_part).
    db.execute_batch(
        "CREATE TABLE session(id TEXT PRIMARY KEY, parent_id TEXT, directory TEXT, title TEXT, time_updated INTEGER);
         CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, time_updated INTEGER, data TEXT);
         CREATE TABLE part(id TEXT PRIMARY KEY, message_id TEXT, session_id TEXT, time_updated INTEGER, data TEXT);
         CREATE TABLE session_v2(id TEXT PRIMARY KEY, parent_id TEXT, directory TEXT NOT NULL, title TEXT, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL, time_idle INTEGER, idle_outcome TEXT, time_busy INTEGER);
         CREATE TABLE session_message(id TEXT PRIMARY KEY, session_id TEXT NOT NULL, type TEXT NOT NULL, seq INTEGER NOT NULL, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL, data TEXT NOT NULL);",
    )
    .unwrap();
    let t_v1 = (now - 300) * 1000;
    db.execute(
        "INSERT INTO session VALUES('ses_v1', NULL, '/repo', 'Legacy work', ?1)",
        params![t_v1],
    )
    .unwrap();
    db.execute(
        "INSERT INTO message VALUES('m_v1_u', 'ses_v1', ?1, '{\"role\":\"user\"}')",
        params![t_v1],
    )
    .unwrap();
    db.execute(
        "INSERT INTO part VALUES('p_v1_u', 'm_v1_u', 'ses_v1', ?1, '{\"type\":\"text\",\"text\":\"v1 ask\"}')",
        params![t_v1],
    )
    .unwrap();
    db.execute(
        "INSERT INTO message VALUES('m_v1_a', 'ses_v1', ?1, '{\"role\":\"assistant\"}')",
        params![t_v1 + 10],
    )
    .unwrap();
    db.execute(
        "INSERT INTO part VALUES('p_v1_done', 'm_v1_a', 'ses_v1', ?1, '{\"type\":\"step-finish\",\"reason\":\"stop\"}')",
        params![t_v1 + 10],
    )
    .unwrap();

    let mut spec: Value =
        serde_json::from_str(include_str!("../../../plugins/opencode/agent.json")).unwrap();
    spec["source"]["sqlite"] = db_path.to_string_lossy().into_owned().into();
    let agents = f.0.join("agents");
    fs::create_dir(&agents).unwrap();
    fs::write(agents.join("opencode.json"), spec.to_string()).unwrap();
    assert!(fibo_core::agent::install_from(&agents, &f.0));

    let oc = Agent::from_executable("opencode").unwrap();
    let source = oc.spec().unwrap().source.as_ref().unwrap();
    let out = fibo_host::mirror::dir(&f.0, oc);
    let mut mirror = Mirror::open(&out).unwrap();
    let mut reader = None;

    // Poll while still v1: dormant session_v2 must NOT divert mirroring away from v1 tables.
    mirror.poll(source, &mut reader).unwrap();
    let mut index = Index::open(&f.0, vec![(oc, out.clone())]).unwrap();
    let v1_path = out.join("ses_v1.jsonl");
    index.update_many([v1_path.clone()], 1).unwrap();
    assert_eq!(card(&index, &v1_path).title, "v1 ask");
    assert_eq!(card(&index, &v1_path).turn, Turn::Completed);

    // In 1.19.5 Esc updates the same question part. No message-aborted or
    // step-finish/stop follows it, so poll once while the question is live.
    db.execute(
        "INSERT INTO part VALUES('p_q', 'm_v1_a', 'ses_v1', ?1, ?2)",
        params![
            t_v1 + 20,
            json!({
                "type":"tool", "tool":"question", "callID":"call_q",
                "state":{"status":"running","input":{"questions":[{"question":"Which format?"}]}}
            })
            .to_string()
        ],
    )
    .unwrap();
    db.execute("UPDATE session SET time_updated = ?1", [t_v1 + 20])
        .unwrap();
    mirror.poll(source, &mut reader).unwrap();
    index.update_many([v1_path.clone()], 2).unwrap();
    let asking = card(&index, &v1_path);
    assert_eq!(asking.turn, Turn::Waiting);
    assert_eq!(asking.waiting, "Which format?");

    db.execute(
        "UPDATE part SET time_updated = ?1, data = json_set(data,
         '$.state.status', 'error', '$.state.error', 'The user dismissed this question')
         WHERE id = 'p_q'",
        [t_v1 + 30],
    )
    .unwrap();
    db.execute(
        r#"INSERT INTO part VALUES('p_end', 'm_v1_a', 'ses_v1', ?1, '{"type":"step-finish","reason":"tool-calls"}')"#,
        [t_v1 + 31],
    )
    .unwrap();
    db.execute("UPDATE session SET time_updated = ?1", [t_v1 + 31])
        .unwrap();
    mirror.poll(source, &mut reader).unwrap();
    index.update_many([v1_path.clone()], 3).unwrap();
    let dismissed = card(&index, &v1_path);
    assert_eq!(dismissed.turn, Turn::Interrupted);
    assert!(dismissed.waiting.is_empty() && dismissed.choices.is_empty());

    // 2. Live upgrade to OpenCode v2: session_part appears, old v1 rows stay frozen, new v2 sessions land in v2 tables.
    create_v2_tables(&db);
    let t0 = (now - 100) * 1000;

    // 2a. Main v2 session with user prompt, shell + edit tools, assistant text, and idle (time_idle > time_updated).
    db.execute(
        "INSERT INTO session_v2 VALUES('ses_main', NULL, '/repo', '代码库优化建议', ?1, ?2, NULL, NULL, ?1)",
        params![t0, t0 + 1000],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES('msg_u1', 'ses_main', 'user', 1, ?1, ?1, ?2)",
        params![
            t0,
            json!({"time":{"created":t0},"text":"帮我看看这个库"}).to_string()
        ],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES('msg_a1', 'ses_main', 'assistant', 2, ?1, ?2, ?3)",
        params![
            t0 + 10,
            t0 + 1000,
            json!({"time":{"created":t0 + 10,"completed":t0 + 1000},"content":[]}).to_string()
        ],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_part VALUES('msg_a1', 'ses_main', 1, 'tool', 'call_sh', ?1, ?2, ?3)",
        params![
            t0 + 20,
            t0 + 500,
            json!({
                "type":"tool","id":"call_sh","name":"shell",
                "state":{
                    "status":"completed",
                    "input":{"command":"cargo test -q"},
                    "metadata":{"exit":0},
                    "content":[{"type":"text","text":"test result: ok. 5 passed; 0 failed"}]
                }
            })
            .to_string()
        ],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_part VALUES('msg_a1', 'ses_main', 2, 'tool', 'call_ed', ?1, ?2, ?3)",
        params![
            t0 + 510,
            t0 + 600,
            json!({
                "type":"tool","id":"call_ed","name":"edit",
                "state":{
                    "status":"completed",
                    "input":{"path":"src/lib.rs"},
                    "content":[{"type":"text","text":"ok"}]
                }
            })
            .to_string()
        ],
    )
    .unwrap();
    // Note: p.time_updated (t0+400) intentionally earlier than tool at t0+600, matching real OpenCode v2 streaming;
    // the query uses m.time_updated (t0+1000) so the completed text part is never skipped.
    db.execute(
        "INSERT INTO session_part VALUES('msg_a1', 'ses_main', 3, 'text', NULL, ?1, ?2, ?3)",
        params![
            t0 + 300,
            t0 + 400,
            json!({"type":"text","text":"已经扫描完成"}).to_string()
        ],
    )
    .unwrap();

    // Subagent under ses_main.
    db.execute(
        "INSERT INTO session_v2 VALUES('ses_child', 'ses_main', '/repo', '扫描子任务', ?1, ?1, NULL, NULL, ?1)",
        params![t0 + 100],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES('msg_cu1', 'ses_child', 'user', 1, ?1, ?1, ?2)",
        params![
            t0 + 100,
            json!({"time":{"created":t0 + 100},"text":"扫描架构"}).to_string()
        ],
    )
    .unwrap();

    mirror.poll(source, &mut reader).unwrap();
    let main_path = out.join("ses_main.jsonl");
    let child_path = out.join("ses_child.jsonl");
    index
        .update_many([child_path.clone(), main_path.clone()], 2)
        .unwrap();
    let main_card = card(&index, &main_path);
    assert_eq!(main_card.name, "代码库优化建议");
    assert_eq!(main_card.title, "帮我看看这个库");
    assert_eq!(main_card.last_reply, "已经扫描完成");
    assert_eq!(main_card.turn, Turn::Running);
    assert_eq!(main_card.subagents.len(), 1);
    assert_eq!(main_card.subagents[0].name, "扫描子任务");
    let kinds: Vec<&str> = main_card.evidence.iter().map(|e| e.kind.as_str()).collect();
    assert!(kinds.contains(&"command"), "{kinds:?}");
    assert!(kinds.contains(&"test"), "{kinds:?}");
    assert!(kinds.contains(&"file"), "{kinds:?}");

    // 2b. Main finishes via `idle` WITHOUT bumping session_v2.time_updated (only time_idle advances, just like real OpenCode v2).
    let t_idle = t0 + 1005;
    db.execute(
        "INSERT INTO session_message VALUES('msg_idle1', 'ses_main', 'idle', 3, ?1, ?1, ?2)",
        params![
            t_idle,
            json!({"time":{"created":t_idle},"outcome":"succeeded"}).to_string()
        ],
    )
    .unwrap();
    db.execute(
        "UPDATE session_v2 SET time_idle = ?1, idle_outcome = 'succeeded' WHERE id = 'ses_main'",
        params![t_idle],
    )
    .unwrap();
    mirror.poll(source, &mut reader).unwrap();
    index.update_many([main_path.clone()], 3).unwrap();
    let main_card = card(&index, &main_path);
    assert_eq!(main_card.turn, Turn::Completed);
    assert_eq!(main_card.background.unwrap().agents, 1);

    // 2c. Child asks a question WITHOUT bumping session_v2.time_updated (caught because time_busy > time_idle).
    let t_q = t0 + 2000;
    db.execute(
        "INSERT INTO session_message VALUES('msg_ca1', 'ses_child', 'assistant', 2, ?1, ?1, ?2)",
        params![
            t_q,
            json!({"time":{"created":t_q},"content":[]}).to_string()
        ],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_part VALUES('msg_ca1', 'ses_child', 1, 'tool', 'call_q', ?1, ?1, ?2)",
        params![
            t_q,
            json!({
                "type":"tool","id":"call_q","name":"question",
                "state":{"status":"running","input":{"questions":[{"question":"要继续吗？"}]}}
            })
            .to_string()
        ],
    )
    .unwrap();
    mirror.poll(source, &mut reader).unwrap();
    index.update_many([child_path.clone()], 4).unwrap();
    assert_eq!(card(&index, &main_path).turn, Turn::Waiting);
    assert!(card(&index, &main_path).waiting.contains("要继续吗？"));

    // Child question answered & child goes idle -> parent returns to Completed.
    let t_q_done = t0 + 2500;
    db.execute(
        "UPDATE session_part SET time_updated = ?1, data = ?2 WHERE message_id = 'msg_ca1' AND ordinal = 1",
        params![
            t_q_done,
            json!({
                "type":"tool","id":"call_q","name":"question",
                "state":{"status":"completed","content":[{"type":"text","text":"继续"}]}
            })
            .to_string()
        ],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES('msg_cidle', 'ses_child', 'idle', 3, ?1, ?1, ?2)",
        params![
            t_q_done + 5,
            json!({"time":{"created":t_q_done + 5},"outcome":"succeeded"}).to_string()
        ],
    )
    .unwrap();
    db.execute(
        "UPDATE session_v2 SET time_idle = ?1, idle_outcome = 'succeeded' WHERE id = 'ses_child'",
        params![t_q_done + 5],
    )
    .unwrap();
    mirror.poll(source, &mut reader).unwrap();
    index.update_many([child_path.clone()], 5).unwrap();
    assert_eq!(card(&index, &main_path).turn, Turn::Completed);

    // 2d. Interrupted & failed v2 outcomes + migrated v1 inline-content session.
    let t2 = t0 + 3000;
    db.execute(
        "INSERT INTO session_v2 VALUES('ses_int', NULL, '/repo', '中断测试', ?1, ?1, ?2, 'interrupted', ?1)",
        params![t2, t2 + 10],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES('m_iu', 'ses_int', 'user', 1, ?1, ?1, ?2)",
        params![t2, json!({"text":"停一下"}).to_string()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES('m_ii', 'ses_int', 'idle', 2, ?1, ?1, ?2)",
        params![t2 + 10, json!({"outcome":"interrupted"}).to_string()],
    )
    .unwrap();

    db.execute(
        "INSERT INTO session_v2 VALUES('ses_err', NULL, '/repo', '报错测试', ?1, ?1, ?2, 'failed', ?1)",
        params![t2, t2 + 10],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES('m_eu', 'ses_err', 'user', 1, ?1, ?1, ?2)",
        params![t2, json!({"text":"报错"}).to_string()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES('m_ea', 'ses_err', 'assistant', 2, ?1, ?1, ?2)",
        params![
            t2 + 5,
            json!({"content":[],"error":{"type":"provider.error","message":"expired"}}).to_string()
        ],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES('m_ei', 'ses_err', 'idle', 3, ?1, ?1, ?2)",
        params![t2 + 10, json!({"outcome":"failed"}).to_string()],
    )
    .unwrap();

    // Migrated v1 session in session_v2 (inline content, 0 rows in session_part, no idle row).
    db.execute(
        "INSERT INTO session_v2 VALUES('ses_mig', NULL, '/repo', '迁移旧会话', ?1, ?2, NULL, NULL, NULL)",
        params![t2, t2 + 20],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES('m_mu', 'ses_mig', 'user', 1, ?1, ?1, ?2)",
        params![t2, json!({"text":"旧会话问题"}).to_string()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES('m_ma', 'ses_mig', 'assistant', 2, ?1, ?2, ?3)",
        params![
            t2 + 5,
            t2 + 20,
            json!({
                "time":{"created":t2 + 5,"completed":t2 + 20},
                "content":[{"type":"text","text":"旧会话回答"}]
            })
            .to_string()
        ],
    )
    .unwrap();

    mirror.poll(source, &mut reader).unwrap();
    let int_path = out.join("ses_int.jsonl");
    let err_path = out.join("ses_err.jsonl");
    let mig_path = out.join("ses_mig.jsonl");
    index
        .update_many([int_path.clone(), err_path.clone(), mig_path.clone()], 6)
        .unwrap();
    assert_eq!(card(&index, &int_path).turn, Turn::Interrupted);
    let log = int_path.to_str().unwrap();
    let (said, more) = index.chat(log, 0, None, None, 50, true).unwrap();
    let stops = index.chat_stops(log, 0, None, None, more, &said).unwrap();
    assert_eq!((said.len(), stops.len()), (1, 1), "{stops:?}");
    assert_eq!(card(&index, &err_path).turn, Turn::Error);
    assert_eq!(card(&index, &mig_path).turn, Turn::Completed);
    assert_eq!(card(&index, &mig_path).last_reply, "旧会话回答");
}

/// Read-only replay of a real OpenCode v2 database starting from a real v1 `.cursors.json`.
#[test]
#[ignore = "requires MOORING_REPLAY_OPENCODE_DB"]
fn replay_real_opencode_v2_db_from_existing_v1_cursors() {
    let f = Temp::new("real-v2");
    let database = PathBuf::from(std::env::var_os("MOORING_REPLAY_OPENCODE_DB").unwrap());
    let mut spec: Value =
        serde_json::from_str(include_str!("../../../plugins/opencode/agent.json")).unwrap();
    spec["source"]["sqlite"] = database.to_string_lossy().into_owned().into();
    let agents = f.0.join("agents");
    fs::create_dir(&agents).unwrap();
    fs::write(agents.join("opencode.json"), spec.to_string()).unwrap();
    assert!(fibo_core::agent::install_from(&agents, &f.0));

    let oc = Agent::from_executable("opencode").unwrap();
    let source = oc.spec().unwrap().source.as_ref().unwrap();
    let out = fibo_host::mirror::dir(&f.0, oc);
    fs::create_dir_all(&out).unwrap();
    if let Some(cursors) = std::env::var_os("MOORING_REPLAY_OPENCODE_CURSORS") {
        fs::copy(cursors, out.join(".cursors.json")).unwrap();
    }

    let mut mirror = Mirror::open(&out).unwrap();
    let mut reader = None;
    mirror.poll(source, &mut reader).unwrap();

    let paths: Vec<PathBuf> = fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .collect();
    assert!(
        !paths.is_empty(),
        "expected real v2 sessions to be mirrored"
    );

    let mut index = Index::open(&f.0, vec![(oc, out.clone())]).unwrap();
    index.update_many(paths.iter().cloned(), 1).unwrap();

    if let Ok(target) = std::env::var("MOORING_REPLAY_OPENCODE_SESSION") {
        let p = out.join(format!("{target}.jsonl"));
        let c = card(&index, &p);
        eprintln!(
            "real v2 session {target}: name={:?}, title={:?}, turn={:?}, subagents={}, evidence={}",
            c.name,
            c.title,
            c.turn,
            c.subagents.len(),
            c.evidence.len()
        );
        assert!(!c.title.is_empty(), "expected prompt title");
        assert!(!c.last_reply.is_empty(), "expected assistant reply");
        let before = fs::read(&p).unwrap().len();
        mirror.poll(source, &mut reader).unwrap();
        assert_eq!(
            fs::read(&p).unwrap().len(),
            before,
            "second poll on idle session must not duplicate rows"
        );
    }
}
