//! Codex: `~/.codex/sessions` rollouts, one `session_meta` header per thread.
use super::{home_dir, temporary, Adapter, Hint, OfficialAnswer, Pending, UsageState};
use crate::content::{input, re, show_question, text, Parser};
use fibo_core::content::{short, Source, Turn};
use fibo_core::model::AgentSession;
use fibo_core::protocol::TerminalNote;
use fibo_core::quota::{pace::ThreadUsage, Quota, Window};
use regex::Regex;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

use super::codex_items;
pub(crate) use super::codex_script::script_patches;
pub struct Codex;
use super::codex_items::codex_state;

impl Adapter for Codex {
    fn resume_shutdown_reader(&self) -> Option<fn(&fibo_core::terminal::Vt) -> bool> {
        Some(resume_shutdown)
    }

    /// Enter goes into the running turn; Tab queues (「tab to queue message」), shown under
    /// 「Queued follow-up inputs」: real runs, 11-09.
    fn turn_keys(&self) -> Option<super::TurnKeys> {
        Some(super::TurnKeys {
            queue: b"\t",
            steer: b"\r",
            send_now: false,
        })
    }
    fn screen_rules(&self) -> &'static str {
        include_str!("screen/codex.json")
    }
    fn root(&self, home: &Path) -> PathBuf {
        home_dir(home, "CODEX_HOME", ".codex").join("sessions")
    }
    fn limits(&self) -> Option<&'static super::limits::Limits> {
        Some(&super::limits::CODEX)
    }
    fn conversation_env(&self) -> Option<&'static str> {
        Some("CODEX_THREAD_ID")
    }
    fn skills_dir(&self, home: &Path) -> Option<PathBuf> {
        Some(home_dir(home, "CODEX_HOME", ".codex").join("skills"))
    }
    fn trust_screen(&self, lines: &[&str]) -> Option<crate::screen_ask::TrustScreen> {
        super::trust::codex(lines)
    }
    fn update_screen(&self, lines: &[&str]) -> Option<crate::screen_ask::UpdateScreen> {
        super::trust::codex_update(lines)
    }
    fn hooks_screen(&self, lines: &[&str]) -> Option<crate::screen_ask::HooksScreen> {
        super::trust::codex_hooks(lines)
    }
    fn hooks_page(&self, lines: &[&str]) -> bool {
        super::trust::codex_hooks_page(lines)
    }
    /// Its footer says 「esc to interrupt」. Ctrl-C (0.166) opens 「Task is still running」
    /// over a running turn and, on an idle one, disconnects and quits: real runs, 11-05.
    fn interrupt_key(&self) -> &'static [u8] {
        b"\x1b"
    }
    fn interrupt_background(&self) -> Option<fn(&str) -> bool> {
        Some(super::codex_background::reports_running)
    }
    fn background_commands(&self) -> super::BackgroundCommands {
        super::BackgroundCommands::Screen(super::codex_background::left_running)
    }
    fn reads_tools(&self) -> bool {
        true
    }
    fn edit_marker(&self) -> Option<&'static [u8]> {
        Some(b"\"FileChange\"")
    }
    fn logged_edits(&self, line: &Value) -> Vec<(String, fibo_core::turn_diff::Edit)> {
        super::turn_edits::codex(line)
    }
    fn tool_call_line(&self, line: &Value, id: &str) -> Option<super::ToolCallLine> {
        super::tool_lines::codex_call(line, id)
    }
    fn tool_result_line(&self, line: &Value, _id: &str) -> Option<super::ToolOutput> {
        super::tool_lines::codex_result(line)
    }
    fn usage_marker(&self) -> Option<&'static [u8]> {
        Some(b"\"token_count\"")
    }
    fn usage_line(&self, line: &[u8], since: u64, state: &mut UsageState) -> Option<(u64, u64)> {
        super::usage_lines::codex_line(line, since, state.running)
    }
    fn runs(&self, executable: &str, script: Option<&str>) -> bool {
        executable == "codex" || script.is_some_and(|s| s.ends_with("/@openai/codex/bin/codex.js"))
    }
    fn process_session(&self, _pid: u32, args: &[String]) -> (Option<String>, bool) {
        codex_args(args)
    }
    /// Model, permissions and config. Never `--no-daemon` or `--remote`: a resume runs on
    /// whichever server the user's own `codex` picks. An `app-server` child carries the
    /// TUI's internal `-c` settings, not the user's, so it says nothing.
    fn launch_flags(&self, args: &[String]) -> Vec<String> {
        if args.iter().any(|a| a == "app-server") {
            return Vec::new();
        }
        super::carried(
            args,
            "codex",
            &[
                "--dangerously-bypass-approvals-and-sandbox",
                "--yolo",
                "--approve-for-me",
                "--dangerously-bypass-hook-trust",
                "--search",
                "--oss",
                "--no-alt-screen",
                "--strict-config",
            ],
            &[
                "-c",
                "--config",
                "--enable",
                "--disable",
                "-m",
                "--model",
                "--local-provider",
                "-p",
                "--profile",
                "-s",
                "--sandbox",
                "-a",
                "--ask-for-approval",
                "--add-dir",
            ],
            &[],
        )
    }
    // A session_meta line may exceed the 16 KiB head budget because of base_instructions.
    // Decode only complete top-level metadata values in its prefix, never scan its body.
    fn header_value(&self, bytes: &[u8]) -> Option<Value> {
        if let Ok(v) = serde_json::from_slice(bytes) {
            return Some(v);
        }
        // A budget can end inside a character; the prefix before it still names the thread.
        let s = std::str::from_utf8(bytes)
            .or_else(|e| std::str::from_utf8(&bytes[..e.valid_up_to()]))
            .ok()?;
        if !s.contains("\"session_meta\"") {
            return None;
        }
        static KEYS: LazyLock<Regex> = LazyLock::new(|| {
            re(
                r#"(?:^|[,{])\s*"(id|cwd|originator|source|thread_source|parent_thread_id|creator_account_id|is_exec)"\s*:\s*"#,
            )
        });
        let mut p = serde_json::Map::new();
        for m in KEYS.captures_iter(s) {
            let mut d = serde_json::Deserializer::from_str(&s[m.get(0)?.end()..]);
            if let Ok(v) = Value::deserialize(&mut d) {
                p.entry(m[1].to_owned()).or_insert(v);
            }
        }
        Some(json!({"type":"session_meta","payload":p}))
    }
    /// A rollout is named `rollout-<time>-<thread id>.jsonl`.
    fn name(&self, root: &Path, transcript: &Path) -> Option<String> {
        let stem = transcript.file_stem()?.to_str()?;
        let id = stem.get(stem.len().checked_sub(36)?..)?;
        state_name(root, id).or_else(|| thread_name(root, id))
    }
    fn identity(&self, _path: &Path, value: &Value) -> Option<(String, String)> {
        if value["type"] != "session_meta" {
            return None;
        }
        Some((
            value["payload"]["id"].as_str()?.into(),
            value["payload"]["cwd"].as_str()?.into(),
        ))
    }
    fn metadata(&self, parser: &mut Parser, v: &Value) {
        let m = &v["payload"];
        // Whatever hides it, a Codex subagent still belongs to its parent.
        if v["type"] == "session_meta" {
            // The first meta is this thread's own; a fork copies its source's after it.
            if let Some(from) = m["forked_from_id"]
                .as_str()
                .filter(|_| parser.card.forked_from.is_empty())
            {
                parser.card.forked_from = from.to_owned();
            }
            parser.card.recent_usage.get_or_insert_with(|| {
                Box::new(ThreadUsage::new(m["creator_account_id"].as_str()))
            });
            let spawn = &m["source"]["subagent"]["thread_spawn"];
            if let Some(parent) = spawn["parent_thread_id"]
                .as_str()
                .or(m["parent_thread_id"].as_str())
            {
                parser.card.parent = parent.to_owned();
                parser.card.agent_name = m["agent_nickname"]
                    .as_str()
                    .or(spawn["agent_path"].as_str())
                    .unwrap_or("")
                    .to_owned();
            }
        }
        if temporary(m["cwd"].as_str().unwrap_or("")) {
            parser.hide(fibo_core::content::TEMPORARY_DIRECTORY);
        } else if v["type"] == "session_meta" {
            let source = m["source"].as_str().unwrap_or("");
            let origin = m["originator"].as_str().unwrap_or("");
            if m["source"].get("subagent").is_some()
                || matches!(
                    m["thread_source"].as_str(),
                    Some("subagent" | "guardian_review")
                )
            {
                parser.hide("Codex 子代理");
            } else if source == "exec" || origin.contains("exec") || m["is_exec"] == true {
                parser.hide("Codex exec 非交互");
            } else if origin.contains("sdk") || matches!(source, "sdk" | "api") {
                parser.hide("Codex SDK 非交互");
            } else if matches!(source, "cli" | "vscode")
                && matches!(m["thread_source"].as_str(), None | Some("user"))
            {
                parser.card.interactive = true;
            }
        }
        if v["type"] == "queue-operation" {
            parser.machine_prompt(&text(&v["content"]));
        }
    }
    fn is_user(&self, v: &Value) -> bool {
        v["type"] == "event_msg" && v["payload"]["type"] == "user_message"
            || v["type"] == "response_item" && v["payload"]["role"] == "user"
    }
    fn add(&self, parser: &mut Parser, v: &Value, at: u64, source: &Source) {
        let ty = v["type"].as_str().unwrap_or("");
        let p = &v["payload"];
        if ty == "turn_context" {
            if let Some(model) = p["model"].as_str() {
                parser.card.model = model.to_owned();
            }
            if let Some(reading) = super::permission::codex(p) {
                parser.card.permission = reading.words;
                parser.card.permission_full = reading.full;
            }
            return;
        }
        if ty == "event_msg" && p["type"] != "item_completed" {
            match p["type"].as_str().unwrap_or("") {
                "task_started" | "turn_started" => parser.phase(
                    Turn::Running,
                    p["turn_id"].as_str().unwrap_or(""),
                    at,
                    source,
                ),
                "task_complete" | "task_completed" | "turn_completed" => {
                    if let Some(s) = p["last_agent_message"].as_str() {
                        codex_items::final_said(parser, s.into(), at, source);
                    }
                    // Codex ends a failed turn here too, its error beside it (a usage
                    // limit): read as completed, only the terminal's bare "error" was left.
                    let e = &p["error"];
                    let failed = text(e.get("message").unwrap_or(e));
                    if failed.trim().is_empty() {
                        parser.phase(Turn::Completed, "", at, source);
                    } else {
                        parser.card.error = short(&failed, 600);
                        parser.phase(Turn::Error, "", at, source);
                    }
                }
                "turn_aborted" => parser.phase(Turn::Interrupted, "", at, source),
                "user_message" => parser.message(true, text(&p["message"]), at, source, false),
                "agent_message" => {
                    codex_items::item_said(parser, text(&p["message"]), at, source, false)
                }
                "approval_request"
                | "permission_request"
                | "request_user_input"
                | "request_user_input_async" => {
                    parser.child_wait_from = None;
                    parser.async_question = p["type"] == "request_user_input_async";
                    show_question(&mut parser.card, p);
                    parser.phase(Turn::Waiting, "", at, source);
                }
                "error" | "turn_failed" => {
                    parser.card.error = short(
                        &text(p.get("message").or_else(|| p.get("error")).unwrap_or(p)),
                        600,
                    );
                    parser.phase(Turn::Error, "", at, source);
                }
                "token_count" => {
                    if let Some(fill) = fibo_core::context_fill::from_codex(&p["info"]) {
                        parser.card.context = Some(fill);
                    }
                    let reading = quota(&p["rate_limits"], at);
                    if p["info"].is_object() {
                        let usage = parser
                            .card
                            .recent_usage
                            .get_or_insert_with(|| Box::new(usage_header(source)));
                        // Even a request without limits advances the counter. An echo
                        // with an old weekly reading must not look like a new request.
                        let counts = super::usage_lines::codex_counts(&p["info"], &mut usage.total);
                        if let (Some((tokens, _)), Some(q), Some("codex")) = (
                            counts,
                            reading.as_ref(),
                            p["rate_limits"]["limit_id"].as_str(),
                        ) {
                            usage.record(q, tokens);
                        }
                    }
                    if let Some(q) = reading {
                        if parser.card.quota.as_ref().is_none_or(|old| q.at >= old.at) {
                            parser.card.quota = Some(q);
                        }
                    }
                }
                "agent_reasoning" | "context_compacted" => (),
                _ => parser.card.unknown_records += 1,
            }
            return;
        }
        let item = if ty == "response_item" {
            p
        } else {
            v.get("item").or_else(|| p.get("item")).unwrap_or(p)
        };
        match item["type"].as_str().unwrap_or("") {
            "message" => match item["role"].as_str() {
                Some("user") => parser.message(true, text(&item["content"]), at, source, false),
                Some("assistant") => codex_items::response_said(
                    parser,
                    text(&item["content"]),
                    at,
                    source,
                    item["phase"] == "final_answer" || item["channel"] == "final",
                ),
                _ => (),
            },
            "AgentMessage" => codex_items::item_said(
                parser,
                text(&item["content"]),
                at,
                source,
                item["phase"] == "final_answer",
            ),
            "function_call" | "custom_tool_call" => parser.tool(
                item["call_id"]
                    .as_str()
                    .or_else(|| item["id"].as_str())
                    .unwrap_or(""),
                match (item["namespace"].as_str(), item["name"].as_str()) {
                    (Some("clock"), Some("sleep")) => "clock.sleep",
                    (_, name) => name.unwrap_or(""),
                },
                input(item.get("arguments").unwrap_or(&item["input"])),
                at,
                source,
            ),
            "function_call_output" | "custom_tool_call_output" => parser.result(
                item["call_id"].as_str().unwrap_or(""),
                &item["output"],
                item["exit_code"].as_i64().map(|n| n as i32),
                false,
                at,
                source,
            ),
            "command_execution" | "CommandExecution" => {
                let id = item["id"]
                    .as_str()
                    .or_else(|| item["call_id"].as_str())
                    .unwrap_or("");
                if !parser.calls.contains_key(id) {
                    parser.tool(
                        id,
                        "exec_command",
                        json!({"cmd":item["command"]}),
                        at,
                        source,
                    );
                }
                parser.result(
                    id,
                    item.get("output").unwrap_or(&item["aggregated_output"]),
                    item["exit_code"].as_i64().map(|n| n as i32),
                    false,
                    at,
                    source,
                );
            }
            "reasoning" => (),
            _ if ty == "event_msg" && codex_items::add_item(parser, item, at, source) => (),
            _ if matches!(
                ty,
                "session_meta"
                    | "turn_context"
                    | "compacted"
                    | "token_usage_record"
                    | "world_state"
                    | "inter_agent_communication_metadata"
            ) => {}
            _ => parser.card.unknown_records += 1,
        }
    }
    fn links_children(&self) -> bool {
        true
    }
    /// The shared daemon runs the thread; the TUI process is a client of it. A node
    /// wrapper whose own child is Codex is not the one to watch.
    fn pending(
        &self,
        process: &crate::recognition::Process,
        processes: &[crate::recognition::Process],
    ) -> Pending {
        if processes
            .iter()
            .any(|p| p.parent == process.pid && p.runtime == process.runtime)
        {
            return Pending::Wait;
        }
        // `--no-daemon` opens its own log; before the first prompt there is nothing to say.
        if process.no_daemon {
            Pending::Quiet
        } else {
            Pending::Unbound { title_status: true }
        }
    }
    fn title_status(&self, title: &str) -> Option<Hint> {
        // The state stays the Chinese key inside (`title_busy` matches it); only the words
        // put on the terminal are said in the host's language.
        let state = codex_state(title).map(fibo_core::i18n::say);
        let why =
            t!("这个窗格还没关联到对话，Fibo 暂时只看得到它忙不忙。在这里发下一句话后会自动关联。");
        Some(Hint {
            text: match state {
                Some(state) => t!("仅显示状态：{state}；发下一句后自动关联对话", state),
                None => t!("未关联：发下一句后自动关联对话").into(),
            },
            note: TerminalNote {
                note: match state {
                    Some(state) => t!("codex · {state} · 未关联对话", state),
                    None => t!("codex · 未关联对话").into(),
                },
                why: why.into(),
            },
        })
    }
    fn title_busy(&self, title: &str) -> Option<bool> {
        match codex_state(title)? {
            "工作中" => Some(true),
            "空闲" => Some(false),
            _ => None,
        }
    }
    fn screen_busy(&self, tail: &str) -> Option<bool> {
        Some(super::bottom_lines(tail, 12).any(|l| {
            (l.starts_with("• Working (") || l.starts_with("◦ Working ("))
                && l.contains("esc to interrupt")
        }))
    }
    fn outside_pty(&self) -> bool {
        true
    }
    /// The shared daemon can hold a new log open before the filesystem watcher knows
    /// its path. Consult Codex's registry once on subscription startup.
    fn live_rollouts(
        &self,
        root: &Path,
        directories: &[(String, u64)],
        bound_ids: &[String],
    ) -> Vec<PathBuf> {
        let (Ok(directories), Ok(bound_ids)) = (
            serde_json::to_string(directories),
            serde_json::to_string(bound_ids),
        ) else {
            return vec![];
        };
        read_state(root, |db| {
            // Start from the pane directories so SQLite can seek by cwd.
            let mut query = db.prepare_cached(
                "SELECT rollout_path FROM json_each(?1) AS pane
                 CROSS JOIN threads ON cwd=json_extract(pane.value,'$[0]')
                 WHERE archived=0 AND source IN ('cli','vscode')
                   AND updated_at>=json_extract(pane.value,'$[1]')
                   AND threads.id NOT IN (SELECT value FROM json_each(?2))
                 GROUP BY rollout_path
                 ORDER BY MAX(updated_at) DESC LIMIT 16",
            )?;
            let rows = query.query_map([directories, bound_ids], |row| {
                row.get::<_, String>(0).map(PathBuf::from)
            })?;
            rows.collect()
        })
        .unwrap_or_default()
    }
    /// A Codex thread id is its session id; `--no-daemon` threads are not loaded there.
    fn official(&self, due: &[&(AgentSession, Option<u32>)]) -> Option<OfficialAnswer> {
        let threads: Vec<String> = due.iter().map(|(s, _)| s.cli_session_id.clone()).collect();
        let result = crate::codex_status::socket()
            .ok_or_else(|| std::io::Error::other("no HOME for the Codex control socket"))
            .and_then(|socket| crate::codex_status::query(&socket, &threads))
            .map(|statuses| {
                statuses
                    .into_iter()
                    .filter_map(|(thread, status)| {
                        Some((
                            due.iter().position(|(s, _)| s.cli_session_id == thread)?,
                            status,
                        ))
                    })
                    .collect()
            });
        Some(("Codex app-server thread/read", result))
    }
}

/// Codex's own title rules: "Action Required" while blocked,
/// a braille spinner while working, anything else once idle. Status only, never identity.
/// `token_count`'s `rate_limits`: the account's windows as Codex last heard them from the
/// server. Null windows (and API-key sign-ins, which have none) leave no reading.
fn quota(v: &Value, at: u64) -> Option<Quota> {
    let mut windows: Vec<Window> = ["primary", "secondary"]
        .iter()
        .filter_map(|key| {
            let w = &v[*key];
            Some(Window {
                minutes: u32::try_from(w["window_minutes"].as_u64()?).ok()?,
                used: w["used_percent"].as_f64()?.round().clamp(0., 999.) as u16,
                resets_at: w["resets_at"].as_u64().unwrap_or(0),
                name: String::new(),
            })
        })
        .collect();
    if windows.is_empty() {
        return None;
    }
    windows.sort_by_key(|w| w.minutes);
    Some(Quota {
        error: String::new(),
        at,
        plan: v["plan_type"].as_str().unwrap_or("").into(),
        windows,
    })
}

/// A thread already indexed when tracking starts can append without another header.
/// Recover just its account scope once, never the log body or a login credential.
fn usage_header(source: &Source) -> ThreadUsage {
    let mut head = Vec::new();
    let header = File::open(&source.path)
        .and_then(|file| file.take(16 * 1024).read_to_end(&mut head))
        .ok()
        .and_then(|_| Codex.header_value(head.split(|b| *b == b'\n').next()?));
    ThreadUsage::new(
        header
            .as_ref()
            .and_then(|v| v["payload"]["creator_account_id"].as_str()),
    )
}

/// The Codex app's own sidebar reads `threads.name` from `state_<n>.sqlite` beside
/// `sessions/`, which also names threads `session_index.jsonl` never got. One read-only
/// connection to the newest schema is kept; one that stops answering is dropped and found
/// again, and a schema without the column leaves naming to the index.
fn read_state<T>(root: &Path, read: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Option<T> {
    static STATE: Mutex<Option<(PathBuf, Connection)>> = Mutex::new(None);
    let dir = root.parent()?;
    let mut state = STATE.lock().ok()?;
    if state.as_ref().is_none_or(|(d, _)| d != dir) {
        let newest = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .filter_map(|e| {
                let name = e.file_name();
                let n = name
                    .to_str()?
                    .strip_prefix("state_")?
                    .strip_suffix(".sqlite")?;
                Some((n.parse::<u32>().ok()?, e.path()))
            })
            .max()?
            .1;
        let db = Connection::open_with_flags(
            newest,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ok()?;
        db.busy_timeout(std::time::Duration::from_millis(50)).ok()?;
        *state = Some((dir.to_owned(), db));
    }
    let (_, db) = state.as_ref()?;
    match read(db) {
        Ok(value) => Some(value),
        Err(_) => {
            *state = None;
            None
        }
    }
}

fn state_name(root: &Path, id: &str) -> Option<String> {
    read_state(root, |db| {
        db.prepare_cached("SELECT name FROM threads WHERE id=?1")?
            .query_row([id], |r| r.get::<_, Option<String>>(0))
            .optional()
    })?
    .flatten()
    .map(|name| name.trim().to_owned())
    .filter(|name| !name.is_empty())
}

/// Codex names each thread in `session_index.jsonl` beside `sessions/`, appending a line
/// whenever it is named or renamed, so the last line for a thread wins. The file is read
/// once, then only what was appended since.
fn thread_name(root: &Path, id: &str) -> Option<String> {
    struct Names {
        path: PathBuf,
        read: u64,
        names: HashMap<String, String>,
    }
    static NAMES: Mutex<Option<Names>> = Mutex::new(None);
    let path = root.parent()?.join("session_index.jsonl");
    let len = std::fs::metadata(&path).ok()?.len();
    let mut names = NAMES.lock().ok()?;
    if names
        .as_ref()
        .is_none_or(|n| n.path != path || len < n.read)
    {
        *names = Some(Names {
            path: path.clone(),
            read: 0,
            names: HashMap::new(),
        });
    }
    let n = names.as_mut()?;
    if len > n.read {
        let mut file = File::open(&path).ok()?;
        file.seek(SeekFrom::Start(n.read)).ok()?;
        let mut appended = Vec::new();
        file.take(len - n.read).read_to_end(&mut appended).ok()?;
        // A line still being written waits for its newline.
        let complete = appended
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |i| i + 1);
        for line in appended[..complete].split(|b| *b == b'\n') {
            let Ok(v) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            if let (Some(id), Some(name)) = (v["id"].as_str(), v["thread_name"].as_str()) {
                n.names.insert(id.to_owned(), name.trim().to_owned());
            }
        }
        n.read += complete as u64;
    }
    n.names.get(id).filter(|s| !s.is_empty()).cloned()
}

// Codex options that consume the next argv element; anything else positional ends option parsing.
const CODEX_VALUE_FLAGS: &[&str] = &[
    "-c",
    "--config",
    "-m",
    "--model",
    "-p",
    "--profile",
    "-s",
    "--sandbox",
    "-a",
    "--ask-for-approval",
    "-C",
    "--cd",
    "-i",
    "--image",
    "--add-dir",
    "--enable",
    "--disable",
    "--remote",
    "--remote-auth-token-env",
    "--local-provider",
];
fn first_positional<'a>(args: &mut impl Iterator<Item = &'a String>) -> Option<&'a str> {
    while let Some(arg) = args.next() {
        if CODEX_VALUE_FLAGS.contains(&arg.as_str()) {
            args.next()?;
        } else if arg == "--" || !arg.starts_with('-') {
            return Some(arg);
        }
    }
    None
}

/// A direct `fibo split -- codex [opts] PROMPT` can lose the entire prompt
/// to a small approval dialog before the first screen observation. Pass the
/// original argv word to the existing one-to-one launch matcher. Never parse
/// shell strings, subcommands with arguments or resume targets as prompts.
pub fn codex_split_start(command: &[String]) -> Option<fibo_core::model::AgentStart> {
    let (exe, rest) = command.split_first()?;
    if !matches!(Path::new(exe).file_name()?.to_str()?, "codex" | "codex.exe") {
        return None;
    }
    let mut args = rest.iter();
    let word = first_positional(&mut args)?;
    let prompt = if word == "--" {
        args.next()?.as_str()
    } else {
        word
    };
    if args.next().is_some() || crate::recognition::screen_key(prompt).is_none() {
        return None;
    }
    Some(fibo_core::model::AgentStart::new(
        fibo_core::model::Agent::Codex,
        Some(prompt.to_owned()),
    ))
}

/// `codex [opts] resume <uuid>` names its thread exactly, with or without the shared daemon.
/// `--last`, thread names, `fork` and prompts are not identity evidence.
pub(crate) fn codex_args(args: &[String]) -> (Option<String>, bool) {
    let no_daemon = args
        .iter()
        .skip(1)
        .take_while(|a| *a != "--")
        .any(|a| a == "--no-daemon");
    let mut args = args.iter().skip(1);
    if first_positional(&mut args) == Some("resume") {
        let mut found = None;
        while let Some(arg) = args.next() {
            if arg == "--last" {
                return (None, no_daemon);
            }
            if CODEX_VALUE_FLAGS.contains(&arg.as_str()) {
                args.next();
            } else if arg == "--" || !arg.starts_with('-') {
                let id = if arg == "--" { args.next() } else { Some(arg) };
                found = id
                    .and_then(|id| uuid::Uuid::parse_str(id).ok())
                    .map(|id| id.to_string());
                break;
            }
        }
        return (found, no_daemon);
    }
    (None, no_daemon)
}

/// Only Codex's final resume error counts. Unwrap its logical line even on a narrow
/// terminal, and keep all text (including the rollout path) on this computer.
fn resume_shutdown(vt: &fibo_core::terminal::Vt) -> bool {
    use fibo_core::terminal::libghostty_vt::{
        fmt::Format,
        selection::{FormatOptions, Selection},
        terminal::{Point, PointCoordinate},
    };
    let t = vt.terminal();
    let read = || {
        let rows = t.total_rows().ok()?;
        let cell = |x, y| t.grid_ref(Point::Screen(PointCoordinate { x, y })).ok();
        let first = cell(0, rows.saturating_sub(60) as u32)?;
        let last = cell(t.cols().ok()?.checked_sub(1)?, rows.checked_sub(1)? as u32)?;
        let range = Selection::new(first, last, false);
        let options = FormatOptions::new()
            .with_selection(&range)
            .with_emit_format(Format::Plain)
            .with_unwrap(true)
            .with_trim(true);
        t.format_selection_alloc(None, options).ok()?
    };
    let Some(bytes) = read() else { return false };
    std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| text.trim_end().lines().next_back())
        .and_then(|line| line.strip_prefix("Error: "))
        .and_then(|error| error.rsplit_once("thread/resume failed: "))
        .and_then(|(_, cause)| cause.split_once(", data: "))
        .and_then(|(_, data)| serde_json::from_str::<Value>(data).ok())
        .is_some_and(|data| data["reason"] == "serverShuttingDown")
}

#[cfg(test)]
#[path = "codex_tests.rs"]
mod tests;
