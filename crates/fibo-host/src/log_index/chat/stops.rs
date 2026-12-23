//! Where turns were stopped, beside a page of messages. What a stopped turn did after the
//! Agent last spoke leads to no message, so no message's `tools` counts it (2026-12-24 audit:
//! of 68 stops in one real index, 39 left calls nothing on the phone could show).
use super::{place, took, ChatMessage, LOG_INODE, SEQ};
use crate::log_index::{err, Index};
use fibo_core::protocol::ChatStop;
use rusqlite::{params, OptionalExtension};
use std::io;

impl Index {
    /// The stops that belong with the page `chat` gave for the same cursors: those after its
    /// first message (all from the start, when nothing is older) and before `before`; for
    /// `after`, up to the next message this page does not have. A client may go on from a
    /// stop's `seq` as from a message's, so none may come ahead of a message left out.
    pub fn chat_stops(
        &self,
        path: &str,
        floor: u64,
        after: Option<i64>,
        before: Option<i64>,
        more: bool,
        messages: &[ChatMessage],
    ) -> io::Result<Vec<ChatStop>> {
        let floor = (floor as i64, -1);
        let first = messages.first().filter(|_| more).map(|m| place(m.seq));
        let (from, until) = match after {
            Some(a) => {
                let last = place(messages.last().map_or(a, |m| m.seq));
                (place(a), self.next_message(path, last)?)
            }
            None => (first.unwrap_or(floor), before.unwrap_or(i64::MAX)),
        };
        let mut out = Vec::new();
        for (seq, at) in self.stopped_between(path, from.max(floor), place(until))? {
            let end = place(seq);
            if self.stopped_already(path, end)? {
                continue;
            }
            let from = self.stretch_start(path, end)?;
            let mut tools = self.stretch(path, from, seq)?;
            tools.took = took(self.stretch_began(path, place(from), end)?, at);
            out.push(ChatStop { seq, at, tools });
        }
        Ok(out)
    }

    /// When the stretch between two places began: your message or its first call. 0: neither.
    pub(super) fn stretch_began(
        &self,
        path: &str,
        from: (i64, i64),
        until: (i64, i64),
    ) -> io::Result<i64> {
        Ok(self
            .db
            .prepare_cached(&format!("SELECT at FROM session_records WHERE path=?1 AND inode={LOG_INODE} AND kind IN ('user','tool_call') AND (offset,ordinal)>(?2,?3) AND (offset,ordinal)<(?4,?5) ORDER BY offset,ordinal LIMIT 1"))
            .map_err(err)?
            .query_row(params![path, from.0, from.1, until.0, until.1], |r| r.get(0))
            .optional()
            .map_err(err)?
            .unwrap_or_default())
    }

    /// The first message past `at`, whoever's; `i64::MAX` when there is none.
    fn next_message(&self, path: &str, at: (i64, i64)) -> io::Result<i64> {
        Ok(self
            .db
            .prepare_cached(&format!("SELECT {SEQ} FROM session_records WHERE path=?1 AND inode={LOG_INODE} AND kind IN ('user','assistant') AND offset>=?2 AND (offset,ordinal)>(?2,?3) ORDER BY offset,ordinal LIMIT 1"))
            .map_err(err)?
            .query_row(params![path, at.0, at.1], |r| r.get(0))
            .optional()
            .map_err(err)?
            .unwrap_or(i64::MAX))
    }

    /// Every stop between two places, with when it was.
    fn stopped_between(
        &self,
        path: &str,
        from: (i64, i64),
        until: (i64, i64),
    ) -> io::Result<Vec<(i64, u64)>> {
        self.db
            .prepare_cached(&format!("SELECT {SEQ},at FROM session_records WHERE path=?1 AND inode={LOG_INODE} AND (offset,ordinal)>(?2,?3) AND (offset,ordinal)<(?4,?5) AND kind='turn' AND text='Interrupted' ORDER BY offset,ordinal"))
            .map_err(err)?
            .query_map(params![path, from.0, from.1, until.0, until.1], |r| {
                Ok((r.get(0)?, u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0)))
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)
    }

    /// Whether the stop at `at` only repeats the one before it, with no word and no call
    /// between: some logs say it twice (OpenCode: the refused tool, then the aborted message).
    fn stopped_already(&self, path: &str, at: (i64, i64)) -> io::Result<bool> {
        Ok(self
            .db
            .prepare_cached(&format!("SELECT kind='turn' FROM session_records WHERE path=?1 AND inode={LOG_INODE} AND offset<=?2 AND (offset,ordinal)<(?2,?3) AND (kind IN ('user','assistant','tool_call') OR kind='turn' AND text='Interrupted') ORDER BY offset DESC,ordinal DESC LIMIT 1"))
            .map_err(err)?
            .query_row(params![path, at.0, at.1], |r| r.get(0))
            .optional()
            .map_err(err)?
            .unwrap_or(false))
    }
}

#[cfg(test)]
mod tests {
    use crate::log_index::Index;
    use fibo_core::{model::Agent, protocol::ChatStop};

    const PING: &str = "Bash {\"command\":\"ping -c 30 127.0.0.1\"}";

    fn index(rows: &[(i64, &str, &str)]) -> (std::path::PathBuf, Index) {
        let dir = std::env::temp_dir().join(format!("fibo-stops-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let i = Index::open(&dir, vec![]).unwrap();
        for (n, (at, kind, text)) in rows.iter().enumerate() {
            i.db.execute(
                "INSERT INTO session_records VALUES('p',1,?1,0,?2,?3,?4,'',NULL)",
                rusqlite::params![n as i64, at, kind, text],
            )
            .unwrap();
        }
        (dir, i)
    }

    /// `chat` and `chat_stops` for the same cursors, as the host asks them.
    fn page(
        i: &Index,
        path: &str,
        after: Option<i64>,
        before: Option<i64>,
        limit: usize,
    ) -> (Vec<u64>, Vec<ChatStop>, i64) {
        let (m, more) = i.chat(path, 0, after, before, limit, true).unwrap();
        let stops = i.chat_stops(path, 0, after, before, more, &m).unwrap();
        let first = m.first().map_or(0, |m| m.seq);
        (m.iter().map(|m| m.at).collect(), stops, first)
    }
    fn done(dir: std::path::PathBuf, i: Index) {
        drop(i); // Windows 不删还开着的文件.
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The Agent spoke, went on working and was stopped, then you said something else: its
    /// two pings are on no message, in the newest turn or an old one.
    #[test]
    fn a_turn_stopped_after_the_agent_spoke_says_so_and_what_it_did() {
        let (dir, i) = index(&[
            (10, "user", "跑一下"),
            (12, "assistant", "好，开始"),
            (13, "tool_call", PING),
            (20, "tool_call", PING),
            (31, "turn", "Interrupted"),
            (100, "user", "换个做法"),
            (101, "tool_call", PING),
            (110, "assistant", "好了"),
            (120, "tool_call", PING),
            (125, "turn", "Interrupted"),
        ]);
        let (at, stops, _) = page(&i, "p", None, None, 50);
        assert_eq!(at, [10, 12, 100, 110]);
        let told = |s: &ChatStop| (s.at, s.tools.commands, s.tools.took);
        assert_eq!(
            stops.iter().map(told).collect::<Vec<_>>(),
            [(31, 2, 18), (125, 1, 5)]
        );
        // The stop's own seq opens those calls and no others.
        for s in &stops {
            let (tools, rows, _) = i.tool_calls("p", Some(s.seq), None, 50).unwrap();
            assert_eq!(rows.len() as u32, s.tools.calls);
            assert_eq!(tools.unwrap().commands, s.tools.commands);
        }
        done(dir, i);
    }

    /// Whatever cursors a phone pages with, each stop comes once: with the page it follows,
    /// or on the poll after it happened.
    #[test]
    fn every_page_brings_its_own_stops_and_no_others() {
        let (dir, i) = index(&[
            (1, "user", "a"),
            (2, "turn", "Interrupted"),
            (3, "user", "b"),
            (4, "turn", "Interrupted"),
            (5, "user", "c"),
            (6, "turn", "Interrupted"),
        ]);
        let ats = |s: &[ChatStop]| s.iter().map(|s| s.at).collect::<Vec<_>>();
        let (at, stops, first) = page(&i, "p", None, None, 1);
        assert_eq!((at, ats(&stops)), (vec![5], vec![6]));
        let (at, stops, first) = page(&i, "p", None, Some(first), 1);
        assert_eq!((at, ats(&stops)), (vec![3], vec![4]));
        let (at, stops, _) = page(&i, "p", None, Some(first), 1);
        assert_eq!((at, ats(&stops)), (vec![1], vec![2]));
        // Polling from a message, a page cut short does not tell a stop past what it left
        // out: the phone would go on from there and never ask for that message.
        let (at, stops, _) = page(&i, "p", Some(1), None, 1);
        assert_eq!((at, ats(&stops)), (vec![3], vec![2, 4]));
        // From the last message, the stop alone; from the stop, nothing.
        let (at, stops, _) = page(&i, "p", Some((4 << 12) + 1), None, 50);
        assert_eq!((at, ats(&stops)), (vec![], vec![6]));
        let (at, stops, _) = page(&i, "p", Some(stops[0].seq), None, 50);
        assert_eq!((at, ats(&stops)), (vec![], vec![]));
        done(dir, i);
    }

    #[test]
    fn a_stop_logged_twice_shows_once() {
        let (dir, i) = index(&[
            (10, "user", "跑"),
            (11, "tool_call", PING),
            (12, "turn", "Interrupted"),
            (13, "tool_result", "aborted"),
            (13, "turn", "Interrupted"),
        ]);
        let (_, stops, _) = page(&i, "p", None, None, 50);
        assert_eq!(stops.len(), 1);
        assert_eq!((stops[0].at, stops[0].tools.commands), (12, 1));
        // Asked on from the first, the second still says nothing new.
        assert!(page(&i, "p", Some(stops[0].seq), None, 50).1.is_empty());
        done(dir, i);
    }

    /// Real log lines, through each CLI's own reader. OpenCode's is in opencode_v2_mirror.
    #[test]
    fn claude_and_codex_logs_say_where_a_turn_was_stopped() {
        let claude = [
            r#"{"type":"user","uuid":"u1","sessionId":"s","cwd":"/repo","timestamp":"2026-12-24T10:00:00Z","message":{"role":"user","content":"go"}}"#,
            r#"{"type":"assistant","uuid":"a1","sessionId":"s","cwd":"/repo","timestamp":"2026-12-24T10:00:02Z","message":{"role":"assistant","content":[{"type":"text","text":"starting"}]}}"#,
            r#"{"type":"assistant","uuid":"a2","sessionId":"s","cwd":"/repo","timestamp":"2026-12-24T10:00:03Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"sleep 60"}}]}}"#,
            r#"{"type":"user","uuid":"u2","sessionId":"s","cwd":"/repo","timestamp":"2026-12-24T10:00:09Z","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#,
        ];
        let codex = [
            r#"{"type":"session_meta","timestamp":"2026-12-24T10:00:00Z","payload":{"id":"s","cwd":"/repo"}}"#,
            r#"{"type":"event_msg","timestamp":"2026-12-24T10:00:00Z","payload":{"type":"task_started","turn_id":"t"}}"#,
            r#"{"type":"event_msg","timestamp":"2026-12-24T10:00:00Z","payload":{"type":"user_message","message":"go"}}"#,
            r#"{"type":"event_msg","timestamp":"2026-12-24T10:00:02Z","payload":{"type":"agent_message","message":"starting"}}"#,
            r#"{"type":"response_item","timestamp":"2026-12-24T10:00:03Z","payload":{"type":"function_call","call_id":"c1","name":"exec_command","arguments":"{\"cmd\":\"sleep 60\"}"}}"#,
            r#"{"type":"event_msg","timestamp":"2026-12-24T10:00:09Z","payload":{"type":"turn_aborted","reason":"interrupted"}}"#,
        ];
        for (agent, lines) in [(Agent::Claude, &claude[..]), (Agent::Codex, &codex[..])] {
            let dir = std::env::temp_dir().join(format!("fibo-stops-{}", uuid::Uuid::new_v4()));
            let logs = dir.join("logs");
            std::fs::create_dir_all(&logs).unwrap();
            let (dir, logs) = (dir.canonicalize().unwrap(), logs.canonicalize().unwrap());
            let log = logs.join("s.jsonl");
            std::fs::write(&log, lines.join("\n") + "\n").unwrap();
            let mut i = Index::open(&dir, vec![(agent, logs)]).unwrap();
            i.update_many([log.clone()], 1).unwrap();
            let (at, stops, _) = page(&i, log.to_str().unwrap(), None, None, 50);
            assert_eq!(at.len(), 2, "{agent:?}");
            let [stop] = &stops[..] else {
                panic!("{agent:?}: {stops:?}")
            };
            assert_eq!((stop.tools.commands, stop.tools.took), (1, 6), "{agent:?}");
            done(dir, i);
        }
    }
}
