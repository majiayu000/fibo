//! What saved-message search costs once every log is read back to its start, against the
//! first-read tail alone. Prints numbers only, writes only under a temporary directory, and
//! opens the logs only for reading.
//! `cargo run --release -p fibo-host --example search_bench -- <claude|codex> <root> [limit] [query...]`
use fibo_core::model::Agent;
use fibo_host::log_index::Index;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn logs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(t) if t.is_dir() => logs(&path, out),
            Ok(t) if t.is_file() && path.extension().is_some_and(|e| e == "jsonl") => {
                out.push(path)
            }
            _ => (),
        }
    }
}

fn messages(db: &Connection) -> (i64, i64) {
    db.query_row(
        "SELECT count(*), coalesce(sum(length(text)), 0) FROM session_records
         WHERE kind IN ('user','assistant')",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap()
}

fn timed(index: &Index, query: &str, sessions: &[String]) -> (f64, usize) {
    let mut times = Vec::new();
    let mut hits = 0;
    for _ in 0..5 {
        let began = Instant::now();
        hits = index
            .search_messages(query, sessions, None)
            .unwrap()
            .0
            .len();
        times.push(began.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    (times[2], hits)
}

fn report(stage: &str, dir: &Path, index: &Index, queries: &[String], sessions: &[String]) {
    let db = Connection::open(dir.join("workbench.sqlite")).unwrap();
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
    let (count, chars) = messages(&db);
    let size = std::fs::metadata(dir.join("workbench.sqlite"))
        .unwrap()
        .len();
    println!(
        "{stage}: {count} messages, {} M chars, database {} MB",
        chars >> 20,
        size >> 20
    );
    for query in queries {
        let (ms, hits) = timed(index, query, sessions);
        println!("  {query:?}: {ms:.0} ms median of 5, {hits} hits on the first page");
    }
}

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let agent = match args.next().as_deref() {
        Some("codex") => Agent::Codex,
        _ => Agent::Claude,
    };
    let root = PathBuf::from(args.next().expect("a log root"));
    let limit: usize = args
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(usize::MAX);
    let mut queries: Vec<String> = args.collect();
    if queries.is_empty() {
        queries = ["mcp-canvas", "画布", "zq9-no-such-text", "没有这句话的中文"]
            .map(String::from)
            .to_vec();
    }
    let dir = std::env::temp_dir().join(format!("fibo-search-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let mut index = Index::open(&dir, vec![(agent, root.clone())])?;
    let mut paths = Vec::new();
    logs(&root, &mut paths);
    paths.sort_by_key(|p| std::cmp::Reverse(std::fs::metadata(p).map_or(0, |m| m.len())));
    paths.truncate(limit);
    let bytes: u64 = paths
        .iter()
        .map(|p| std::fs::metadata(p).map_or(0, |m| m.len()))
        .sum();

    let began = Instant::now();
    let mut transcripts = Vec::new();
    for path in &paths {
        if let Ok(Some(t)) = index.update(agent, path, true) {
            transcripts.push(t);
        }
    }
    index.flush()?;
    println!(
        "{} logs, {} MB; first read took {:.1} s",
        transcripts.len(),
        bytes >> 20,
        began.elapsed().as_secs_f64()
    );
    let db = Connection::open(dir.join("workbench.sqlite")).map_err(std::io::Error::other)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS agent_sessions(id TEXT PRIMARY KEY, transcript TEXT NOT NULL,
                                                   runtime TEXT NOT NULL, cli_session_id TEXT NOT NULL)",
    )
    .map_err(std::io::Error::other)?;
    let mut sessions = Vec::new();
    for t in &transcripts {
        db.execute(
            "INSERT OR IGNORE INTO agent_sessions VALUES(?1,?2,?3,?4)",
            params![t.path, t.path, agent.key(), t.cli_id],
        )
        .map_err(std::io::Error::other)?;
        sessions.push(t.path.clone());
    }
    report("tail only", &dir, &index, &queries, &sessions);

    let began = Instant::now();
    let (mut calls, mut slowest) = (0u64, 0f64);
    for t in &transcripts {
        loop {
            let call = Instant::now();
            let got = match index.backfill(agent, &t.cli_id, &t.path) {
                Ok(got) => got,
                Err(_) => break,
            };
            calls += 1;
            slowest = slowest.max(call.elapsed().as_secs_f64() * 1000.0);
            if got.done {
                break;
            }
        }
    }
    println!(
        "read back to the start in {:.1} s: {calls} calls, slowest {slowest:.0} ms",
        began.elapsed().as_secs_f64()
    );
    report("whole logs", &dir, &index, &queries, &sessions);
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}
