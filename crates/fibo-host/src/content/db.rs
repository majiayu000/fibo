//! Durable content: session cards, subagent links and saved parser state in SQLite.
use super::*;

pub(super) fn db_err(e: impl std::error::Error + Send + Sync + 'static) -> io::Error {
    io::Error::other(e)
}
pub fn schema(db: &Connection) -> io::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS session_content(path TEXT PRIMARY KEY,title TEXT NOT NULL,turn TEXT NOT NULL,updated INTEGER NOT NULL,projection TEXT NOT NULL,parser TEXT NOT NULL); CREATE TABLE IF NOT EXISTS subagent_links(path TEXT PRIMARY KEY,parent TEXT NOT NULL,name TEXT NOT NULL,turn TEXT NOT NULL,waiting TEXT NOT NULL,updated INTEGER NOT NULL); CREATE INDEX IF NOT EXISTS subagent_parent ON subagent_links(parent); CREATE TABLE IF NOT EXISTS session_records(path TEXT NOT NULL,inode INTEGER NOT NULL,offset INTEGER NOT NULL,ordinal INTEGER NOT NULL,at INTEGER NOT NULL,kind TEXT NOT NULL,text TEXT NOT NULL,call_id TEXT NOT NULL,exit_code INTEGER,PRIMARY KEY(path,inode,offset,ordinal)); CREATE TABLE IF NOT EXISTS log_backfill(path TEXT PRIMARY KEY,inode INTEGER NOT NULL,origin INTEGER NOT NULL,start INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS session_records_messages ON session_records(path,inode,offset,ordinal) WHERE kind IN ('user','assistant');
        CREATE INDEX IF NOT EXISTS session_records_search_time ON session_records(at DESC) WHERE kind IN ('user','assistant');
        CREATE INDEX IF NOT EXISTS session_records_call ON session_records(path,call_id,kind,offset,ordinal);
        CREATE INDEX IF NOT EXISTS session_records_turn_start ON session_records(path,at) WHERE kind='turn' AND text='Running';
        CREATE INDEX IF NOT EXISTS session_records_tools ON session_records(path,offset,ordinal) WHERE kind='tool_call';
        CREATE INDEX IF NOT EXISTS session_records_stops ON session_records(path,inode,offset,ordinal) WHERE kind='turn' AND text='Interrupted';").map_err(db_err)
}
/// A saved row that does not parse, unlike a database that cannot be read: `InvalidData`
/// says so. Its card comes back by reading the log again (`Index::damaged`).
fn row_err(e: rusqlite::Error) -> io::Error {
    match e {
        rusqlite::Error::FromSqlConversionFailure(..)
        | rusqlite::Error::InvalidColumnType(..)
        | rusqlite::Error::Utf8Error(..) => {
            io::Error::new(io::ErrorKind::InvalidData, e.to_string())
        }
        e => db_err(e),
    }
}
fn json_err(e: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e)
}
pub fn damaged(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::InvalidData
}
pub fn load(db: &Connection, path: &str) -> io::Result<Parser> {
    let row: Option<(String, String)> = db
        .prepare_cached("SELECT projection, parser FROM session_content WHERE path=?1")
        .map_err(db_err)?
        .query_row([path], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(row_err)?;
    match row {
        Some((projection, raw_parser)) => {
            let mut parsed: Value = serde_json::from_str(&raw_parser).map_err(json_err)?;
            if let Some(obj) = parsed.as_object_mut() {
                let complete = obj
                    .get("card")
                    .and_then(Value::as_object)
                    .is_some_and(|card| card.contains_key("title"));
                if !complete && !projection.is_empty() && projection != "{}" {
                    let mut merged: Value = serde_json::from_str(&projection).map_err(json_err)?;
                    if let (Some(base), Some(patch)) = (
                        merged.as_object_mut(),
                        obj.get("card").and_then(Value::as_object),
                    ) {
                        for (k, v) in patch {
                            base.insert(k.clone(), v.clone());
                        }
                    }
                    obj.insert("card".into(), merged);
                }
            }
            let mut parser: Parser = serde_json::from_value(parsed).map_err(json_err)?;
            end::restore(db, path, &mut parser.card)?;
            Ok(parser)
        }
        None => Ok(Parser::default()),
    }
}
pub fn card(
    db: &Connection,
    path: &str,
    owner: Option<(Agent, &str)>,
) -> io::Result<Option<Content>> {
    let value: Option<String> = db
        .prepare_cached(
            "SELECT c.projection FROM session_content c JOIN log_files l USING(path)
             WHERE l.path=?1 AND (?2 IS NULL OR (l.runtime=?2 AND l.cli_id=?3))",
        )
        .map_err(db_err)?
        .query_row(
            params![
                path,
                owner.map(|(runtime, _)| runtime.executable()),
                owner.map(|(_, id)| id)
            ],
            |r| r.get(0),
        )
        .optional()
        .map_err(row_err)?;
    value
        .map(|s| {
            let mut card = serde_json::from_str(&s).map_err(json_err)?;
            end::restore(db, path, &mut card)?;
            Ok(card)
        })
        .transpose()
}

/// With `MOORING_STATUS_TRACE=<file>`, appends one line per turn change for regression
/// checks against a transcript. Paths and states only; no prompt or reply text.
pub(super) fn trace(path: &str, parser: &Parser) {
    let Some(file) = std::env::var_os("MOORING_STATUS_TRACE") else {
        return;
    };
    if parser.transitions.is_empty() {
        return;
    }
    let lines: String = parser
        .transitions
        .iter()
        .map(|t| format!("{} {path} {t}\n", fibo_core::content::now()))
        .collect();
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .and_then(|mut f| std::io::Write::write_all(&mut f, lines.as_bytes()));
}
pub(super) fn current_rules<S: serde::Serializer>(_: &u32, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_u32(RULES)
}

/// Borrowed view of `Parser` without `card` so `save_state` serializes directly to JSON
/// instead of building and mutating an intermediate `serde_json::Value` tree of `card`.
#[derive(Serialize)]
struct ParserState<'a> {
    evicted_files: &'a std::collections::HashSet<u64>,
    turn_id: &'a str,
    last_user: &'a str,
    last_user_turn: &'a str,
    calls: &'a BTreeMap<String, Call>,
    reply: &'a str,
    executions: &'a BTreeMap<String, String>,
    completed_while_waiting: bool,
    child_wait_from: &'a Option<Turn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    child_wait: &'a Option<(String, u32)>,
    async_question: bool,
    custom_name: bool,
    #[serde(rename = "_rules", serialize_with = "current_rules")]
    rules: &'a u32,
}

impl<'a> From<&'a Parser> for ParserState<'a> {
    fn from(parser: &'a Parser) -> Self {
        let Parser {
            card: _,
            evicted_files,
            turn_id,
            last_user,
            last_user_turn,
            calls,
            reply,
            executions,
            completed_while_waiting,
            child_wait_from,
            child_wait,
            async_question,
            custom_name,
            inherited: _,
            file_mtime: _,
            records: _,
            transitions: _,
            rules,
        } = parser;
        Self {
            evicted_files,
            turn_id,
            last_user,
            last_user_turn,
            calls,
            reply,
            executions,
            completed_while_waiting: *completed_while_waiting,
            child_wait_from,
            child_wait,
            async_question: *async_question,
            custom_name: *custom_name,
            rules,
        }
    }
}

impl Parser {
    /// Marks throwaway-directory sessions hidden in one shared place across every adapter.
    pub(crate) fn observe_cwd(&mut self, cwd: &str) {
        if crate::agents::temporary(cwd) {
            self.hide(fibo_core::content::TEMPORARY_DIRECTORY);
        }
    }

    pub(super) fn observe_record_cwd(&mut self, v: &Value) {
        for cwd in [
            v["cwd"].as_str(),
            v["lastCwd"].as_str(),
            v["payload"]["cwd"].as_str(),
            v["directories"][0].as_str(),
        ]
        .into_iter()
        .flatten()
        {
            self.observe_cwd(cwd);
        }
    }

    /// Cached modification time (seconds since epoch) for `path`, avoiding per-line `stat`.
    pub(crate) fn file_mtime(&mut self, path: &str) -> Option<u64> {
        if let Some((cached_path, mtime)) = &self.file_mtime {
            if cached_path == path {
                return *mtime;
            }
        }
        let secs = std::fs::metadata(path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        self.file_mtime = Some((path.to_owned(), secs));
        secs
    }
}

pub fn save(db: &Connection, path: &str, parser: &Parser) -> io::Result<()> {
    save_state(db, path, parser)?;
    save_records(db, path, parser)
}
/// The card and the parser state, which the next line continues from.
/// Stores `card` only once (in `projection`) and omits the duplicate `card` copy from
/// `parser`, halving `session_content` row size while `load` stays compatible with older rows.
pub fn save_state(db: &Connection, path: &str, parser: &Parser) -> io::Result<()> {
    let projection = serde_json::to_string(&parser.card).map_err(db_err)?;
    let parser_text = serde_json::to_string(&ParserState::from(parser)).map_err(db_err)?;
    db.prepare_cached("INSERT INTO session_content VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(path) DO UPDATE SET title=excluded.title,turn=excluded.turn,updated=excluded.updated,projection=excluded.projection,parser=excluded.parser").map_err(db_err)?.execute(params![path,parser.card.title,format!("{:?}",parser.card.turn),i64::try_from(parser.card.updated).map_err(db_err)?,projection,parser_text]).map_err(db_err)?;
    Ok(())
}
/// The records and status transitions this read produced; keyed by where each was read,
/// so writing them again after a replay changes nothing.
pub fn save_records(db: &Connection, path: &str, parser: &Parser) -> io::Result<()> {
    trace(path, parser);
    let mut ordinals = BTreeMap::new();
    for r in &parser.records {
        let i = ordinals
            .entry((r.source.inode, r.source.offset))
            .or_insert(0u64);
        let ordinal = *i;
        *i += 1;
        db.prepare_cached(
            "INSERT OR IGNORE INTO session_records VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        )
        .map_err(db_err)?
        .execute(params![
            path,
            i64::try_from(r.source.inode).map_err(db_err)?,
            i64::try_from(r.source.offset).map_err(db_err)?,
            ordinal as i64,
            i64::try_from(r.at).map_err(db_err)?,
            r.kind,
            kept_text(r),
            r.call_id,
            r.code
        ])
        .map_err(db_err)?;
    }
    Ok(())
}
/// A tool's output stays in its log: whoever shows it reads that line by the row's place, and
/// a copy here made the database grow with every log read back (`store::trim`).
fn kept_text(r: &Record) -> &str {
    if r.kind == "tool_result" {
        ""
    } else {
        &r.text
    }
}
/// A tool call's arguments as its `tool_call` record keeps them: whole up to 8 KiB, else
/// only the fields read later (`kept_input`: paths, the command, line counts), so a long
/// Write still says which file it wrote and how many lines (the phone's `chat` `tools`).
/// A long Codex `exec` keeps the files its script patches, read while the script is whole.
pub(super) fn logged_args(name: &str, args: &Value) -> String {
    let whole = args.to_string();
    if whole.chars().count() <= 8192 {
        return whole;
    }
    let mut kept = kept_input(args);
    if let (true, Some(script)) = (name == "exec", args["input"].as_str()) {
        kept[PATCHED] = json!(crate::agents::codex::script_patches(script));
    }
    kept.to_string()
}

/// The log record that changed the turn: its type (with the payload type or subtype that
/// refines it) and a snippet of what it said, from the newest record it produced.
pub(super) fn log_detail(v: &Value, records: &[Record]) -> String {
    let ty = v["type"].as_str().unwrap_or("?");
    let kind = match v["payload"]["type"].as_str().or(v["subtype"].as_str()) {
        Some(sub) => format!("{ty}·{sub}"),
        None => ty.to_owned(),
    };
    let said = records
        .iter()
        .rev()
        .find(|r| r.kind != "turn" && !r.text.trim().is_empty());
    match said {
        Some(r) => format!(
            "记录：{kind}「{}」",
            short(&fibo_core::content::plain_line(&r.text), 60)
        ),
        None => format!("记录：{kind}"),
    }
}

#[cfg(test)]
mod db_tests {
    use super::*;

    #[test]
    fn save_state_omits_card_without_value_roundtrip_and_loads_every_field() {
        let db = Connection::open_in_memory().unwrap();
        schema(&db).unwrap();
        let mut p = Parser::default();
        p.card.title = "demo".into();
        p.card.turn = Turn::Waiting;
        p.card.updated = 42;
        p.turn_id = "t1".into();
        p.last_user = "hi".into();
        p.last_user_turn = "t1".into();
        p.reply = "partial".into();
        p.custom_name = true;
        p.completed_while_waiting = true;
        p.child_wait_from = Some(Turn::Running);
        p.async_question = true;
        p.evicted_files.insert(99);
        p.executions.insert("e1".into(), "c1".into());
        save_state(&db, "/p.jsonl", &p).unwrap();

        let raw_parser: String = db
            .query_row(
                "SELECT parser FROM session_content WHERE path=?1",
                ["/p.jsonl"],
                |r| r.get(0),
            )
            .unwrap();
        let v: Value = serde_json::from_str(&raw_parser).unwrap();
        assert!(v.get("card").is_none(), "parser column must omit card: {v}");
        assert_eq!(v["_rules"], RULES);

        let loaded = load(&db, "/p.jsonl").unwrap();
        assert_eq!(loaded.card, p.card);
        assert_eq!(loaded.turn_id, "t1");
        assert_eq!(loaded.last_user, "hi");
        assert_eq!(loaded.last_user_turn, "t1");
        assert_eq!(loaded.reply, "partial");
        assert!(loaded.custom_name);
        assert!(loaded.completed_while_waiting);
        assert_eq!(loaded.child_wait_from, Some(Turn::Running));
        assert!(loaded.async_question);
        assert!(loaded.evicted_files.contains(&99));
        assert_eq!(loaded.executions.get("e1").map(String::as_str), Some("c1"));
        assert_eq!(loaded.rules, RULES);
    }

    /// The output is read from the log when someone opens the call: the row says where it is
    /// and how it ended, and a copy of the text only makes the database grow.
    #[test]
    fn a_tool_result_is_stored_without_its_output() {
        let db = Connection::open_in_memory().unwrap();
        schema(&db).unwrap();
        let mut p = Parser::default();
        let source = Source {
            path: "/p.jsonl".into(),
            inode: 7,
            offset: 100,
        };
        p.tool("c1", "Bash", json!({"command":"cargo test"}), 1, &source);
        let output = json!("FAILED\nExit code: 101");
        p.result("c1", &output, None, true, 2, &source);
        save(&db, "/p.jsonl", &p).unwrap();

        let row = |kind: &str| {
            db.query_row(
                "SELECT text,call_id,exit_code,inode,offset FROM session_records WHERE kind=?1",
                [kind],
                |r| {
                    let place = (r.get::<_, i64>(3)?, r.get::<_, i64>(4)?);
                    let code: Option<i32> = r.get(2)?;
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, code, place))
                },
            )
            .unwrap()
        };
        assert_eq!(
            row("tool_result"),
            (String::new(), "c1".into(), Some(101), (7, 100))
        );
        assert!(row("tool_call").0.contains("cargo test"));
    }
}
