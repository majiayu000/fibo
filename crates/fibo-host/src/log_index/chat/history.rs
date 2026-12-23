//! Reading every session's log back to its start in the background, so ⌘P finds what was
//! said before a log's first read (the last 128 KiB). Only logs the sessions list names:
//! saved-message search looks nowhere else.
use super::super::{err, Index};
use fibo_core::model::Agent;
use std::io;

impl Index {
    /// The sessions' logs, most recently written first: the ones searched for most.
    fn session_logs(&self) -> io::Result<Vec<(Agent, String, String)>> {
        let mut q = self
            .db
            .prepare(
                "SELECT l.cli_id, l.path, s.runtime, l.runtime FROM agent_sessions s
                 JOIN log_files l ON l.path = s.transcript AND l.cli_id = s.cli_session_id
                 JOIN session_content c ON c.path = l.path
                 WHERE CASE WHEN json_valid(c.projection)
                       THEN json_extract(c.projection, '$.partial_history') END
                   AND NOT EXISTS (
                     SELECT 1 FROM log_backfill b WHERE b.path = l.path AND b.inode = l.inode
                       AND b.origin = json_extract(c.projection, '$.from_offset') AND b.start = 0
                   )
                 ORDER BY l.updated DESC",
            )
            .map_err(err)?;
        let rows = q
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(err)?;
        let mut logs = Vec::new();
        for row in rows {
            let (cli_id, path, key, executable) = row.map_err(err)?;
            let Some(runtime) = self.runtime(std::path::Path::new(&path)) else {
                continue;
            };
            if runtime.key() == key && runtime.executable() == executable {
                logs.push((runtime, cli_id, path));
            }
        }
        Ok(logs)
    }

    /// One pass: each log read back a call at a time, `rest` between calls. A log that
    /// cannot be read back (gone, replaced) is left for the next pass. Stops when `go_on`
    /// says so. Returns the number of successful calls.
    pub(crate) fn read_back_sessions(
        &self,
        rest: std::time::Duration,
        go_on: impl Fn() -> bool,
    ) -> io::Result<usize> {
        let mut calls = 0;
        for (runtime, cli_id, path) in self.session_logs()? {
            loop {
                if !go_on() {
                    return Ok(calls);
                }
                let got = match self.backfill(runtime, &cli_id, &path) {
                    Ok(got) => got,
                    Err(e) => {
                        log::warn!("history: could not read a {} log: {e}", runtime.key());
                        break;
                    }
                };
                calls += 1;
                // Most logs take just one call. Pace those too.
                std::thread::sleep(rest);
                if got.done {
                    break;
                }
            }
        }
        Ok(calls)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_reads_a_long_session_back_to_words_before_its_tail() {
        let root = std::env::temp_dir().join(format!("fb-history-{}", uuid::Uuid::new_v4()));
        let logs = root.join("sessions");
        std::fs::create_dir_all(&logs).unwrap();
        // The log scanner uses the canonical root (on macOS /var points into /private).
        let logs = logs.canonicalize().unwrap();
        let mut index = Index::open(&root, vec![(Agent::Codex, logs.clone())]).unwrap();
        let log = logs.join("long.jsonl");
        let now = fibo_core::content::now();
        let line = |kind: &str, payload: serde_json::Value| {
            serde_json::json!({"timestamp": now, "type": kind, "payload": payload}).to_string()
        };
        let mut data = vec![
            line(
                "session_meta",
                serde_json::json!({"id":"long","cwd":"/project","source":"cli","originator":"codex-tui","thread_source":"user"}),
            ),
            line(
                "event_msg",
                serde_json::json!({"type":"user_message","message":"开始"}),
            ),
        ];
        // Past the identity header a first read also takes, then far more than its last
        // 128 KiB.
        for n in 0..400 {
            if n == 40 {
                let ask =
                    serde_json::json!({"type":"user_message","message":"后来说的 feat/mcp-canvas"});
                data.push(line("event_msg", ask));
            }
            // The latest ask is in the tail, so the first read looks back for none.
            if n == 390 {
                let ask = serde_json::json!({"type":"user_message","message":"继续"});
                data.push(line("event_msg", ask));
            }
            let text = format!("回复 {n} {}", "x".repeat(1024));
            data.push(line(
                "event_msg",
                serde_json::json!({"type":"agent_message","message":text}),
            ));
        }
        std::fs::write(&log, data.join("\n") + "\n").unwrap();
        let t = index.update(Agent::Codex, &log, true).unwrap().unwrap();
        index.flush().unwrap();
        index
            .db
            .execute_batch(
                "CREATE TABLE agent_sessions(id TEXT PRIMARY KEY, transcript TEXT NOT NULL,
                     runtime TEXT NOT NULL, cli_session_id TEXT NOT NULL);",
            )
            .unwrap();
        index
            .db
            .execute(
                "INSERT INTO agent_sessions VALUES('s', ?1, 'Codex', 'long')",
                [&t.path],
            )
            .unwrap();
        let worker = index.fork_current().unwrap();
        let found = |index: &Index| {
            index
                .search_messages("feat/mcp-canvas", &["s".to_owned()], None)
                .unwrap()
                .0
                .len()
        };
        assert_eq!(found(&index), 0, "a first read already had the first words");
        let calls = worker
            .read_back_sessions(std::time::Duration::ZERO, || true)
            .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(found(&index), 1, "the pass did not reach the first words");
        // Nothing left: the next pass reads nothing.
        let again = worker
            .read_back_sessions(std::time::Duration::ZERO, || true)
            .unwrap();
        assert_eq!(again, 0);
        drop(worker);
        drop(index);
        std::fs::remove_dir_all(root).unwrap();
    }
}
