//! The desktop palette searches saved messages independently of the session cards.
use super::*;
use fibo_core::{
    protocol::{MessageMatch, MessagePosition},
    text_search::SearchQuery,
};
use rusqlite::functions::FunctionFlags;

const LIMIT: usize = 100;

/// An ASCII byte match is sufficient when no query letter can also match
/// a non-ASCII character after lowercasing.
fn ascii_only_match(query: &str) -> bool {
    if !query.is_ascii() || !query.bytes().any(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    static UNICODE_TO_ASCII: std::sync::OnceLock<[bool; 128]> = std::sync::OnceLock::new();
    let from_unicode = UNICODE_TO_ASCII.get_or_init(|| {
        let mut target = [false; 128];
        for c in (128..=u32::from(char::MAX)).filter_map(char::from_u32) {
            let mut lower = c.to_lowercase();
            if let (Some(ch), None) = (lower.next().filter(char::is_ascii), lower.next()) {
                target[ch as usize] = true;
            }
        }
        target
    });
    query
        .bytes()
        .all(|b| !from_unicode[b.to_ascii_lowercase() as usize])
}

impl Index {
    pub fn search_messages(
        &self,
        query: &str,
        sessions: &[String],
        before: Option<&MessagePosition>,
    ) -> io::Result<(Vec<MessageMatch>, Option<MessagePosition>)> {
        search(&self.db, query, sessions, before)
    }

    /// The same matches with secrets hidden, each passage cut again from the whole message: a
    /// key crossing the edge of a passage is no longer known for one. The caller keeps its
    /// place in the list, so leaving one out ends no page early.
    pub fn hide_secrets(
        &self,
        query: &str,
        matches: Vec<MessageMatch>,
    ) -> io::Result<Vec<MessageMatch>> {
        hide_secrets(&self.db, query, matches)
    }

    pub fn read_search_message(
        &self,
        position: &MessagePosition,
        generation: &str,
    ) -> io::Result<String> {
        read_message(&self.db, position, generation)?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "saved message no longer exists")
        })
    }
}

// Sessions store the registered key ("Codex"); log cursors store the executable ("codex").
fn register_log_runtime(db: &Connection) -> io::Result<()> {
    let runtimes: std::collections::HashMap<_, _> = Agent::all()
        .into_iter()
        .map(|agent| (agent.key(), agent.executable()))
        .collect();
    db.create_scalar_function(
        "message_log_runtime",
        1,
        FunctionFlags::SQLITE_DETERMINISTIC,
        move |ctx| {
            let key = ctx.get_raw(0).as_str()?;
            Ok(runtimes.get(key).copied().unwrap_or(key).to_owned())
        },
    )
    .map_err(err)
}

fn search(
    db: &Connection,
    query: &str,
    sessions: &[String],
    before: Option<&MessagePosition>,
) -> io::Result<(Vec<MessageMatch>, Option<MessagePosition>)> {
    let query = query.trim();
    if query.is_empty() || sessions.is_empty() {
        return Ok((Vec::new(), None));
    }
    let sessions = serde_json::to_string(sessions).map_err(err)?;
    register_log_runtime(db)?;
    let literal = ascii_only_match(query)
        .then(|| {
            // Compile a literal matcher once instead of lowercasing and allocating
            // a new copy of every ASCII or mixed-language message SQLite checks.
            regex::bytes::RegexBuilder::new(&regex::escape(query))
                .case_insensitive(true)
                .unicode(false)
                .build()
                .ok()
        })
        .flatten();
    let needle = SearchQuery::new(query);
    let excerpt_match_width = needle.excerpt_match_width();
    db.create_scalar_function(
        "message_search_position",
        1,
        FunctionFlags::SQLITE_DETERMINISTIC,
        move |ctx| {
            let text = ctx.get_raw(0).as_str()?;
            let position = match &literal {
                Some(literal) => literal
                    .find(text.as_bytes())
                    .map(|found| text[..found.start()].chars().count()),
                None => needle.position(text),
            };
            Ok(position.map_or(0, |position| position as i64 + 1))
        },
    )
    .map_err(err)?;
    // If the recent probe fills a page and its sentinel, no older record can be
    // part of that page. An incomplete probe always runs the complete query.
    let mut messages = search_page(db, &sessions, excerpt_match_width, before, true)?;
    if messages.len() <= LIMIT {
        messages = search_page(db, &sessions, excerpt_match_width, before, false)?;
    }
    let next = if messages.len() > LIMIT {
        messages.truncate(LIMIT);
        messages.last().map(|hit| hit.position.clone())
    } else {
        None
    };
    Ok((messages, next))
}

fn hide_secrets(
    db: &Connection,
    query: &str,
    matches: Vec<MessageMatch>,
) -> io::Result<Vec<MessageMatch>> {
    let needle = SearchQuery::new(query.trim());
    let width = (needle.excerpt_match_width() + 120).max(280);
    let mut out = Vec::with_capacity(matches.len());
    for mut hit in matches {
        // Gone since the search: a log written anew.
        let Some(text) = read_message(db, &hit.position, &hit.generation)? else {
            continue;
        };
        let text = fibo_core::redact::redact(&text);
        let Some(at) = needle.position(&text) else {
            continue;
        };
        let from = at.saturating_sub(60);
        let mut rest = text.chars().skip(from);
        let passage: String = rest.by_ref().take(width).collect();
        let (head, tail) = (from > 0, rest.next().is_some());
        hit.text = format!(
            "{}{passage}{}",
            if head { "…" } else { "" },
            if tail { "…" } else { "" }
        );
        out.push(hit);
    }
    Ok(out)
}

fn search_page(
    db: &Connection,
    sessions: &str,
    excerpt_match_width: usize,
    before: Option<&MessagePosition>,
    recent_only: bool,
) -> io::Result<Vec<MessageMatch>> {
    let (recent, materialized, source) = if recent_only {
        (
            "recent AS MATERIALIZED (
                SELECT rowid, at FROM session_records INDEXED BY session_records_search_time
                WHERE kind IN ('user','assistant') AND at <= coalesce(?4, 9223372036854775807)
                ORDER BY at DESC LIMIT 512
             ),",
            "MATERIALIZED",
            // A time tie could straddle the probe's limit. Leave that whole time
            // out of the probe so a result from it cannot precede a returned hit.
            // Enter through the bounded rows, including on databases without statistics.
            "FROM recent
             CROSS JOIN session_records r ON r.rowid = recent.rowid
             CROSS JOIN visible s ON s.path = r.path
             WHERE recent.at > (SELECT min(at) FROM recent)",
        )
    } else {
        (
            "",
            "NOT MATERIALIZED",
            "FROM visible s JOIN session_records r ON r.path = s.path
             WHERE r.kind IN ('user','assistant')",
        )
    };
    // Match the whole saved message, then only send the passage around the match.
    // A strict bound on the full sort key keeps equal timestamps and new arrivals
    // from repeating or skipping rows on the following page.
    let sql = format!(
        "WITH {recent}
             visible AS {materialized} (
                SELECT s.id, l.path
                FROM agent_sessions s
                JOIN log_files l ON l.path = s.transcript AND l.cli_id = s.cli_session_id
                                AND l.runtime = message_log_runtime(s.runtime)
                WHERE s.id IN (SELECT value FROM json_each(?1))
             ),
             matches AS (
                SELECT s.id, r.path, r.at, r.kind, r.text, r.inode, r.offset, r.ordinal,
                       message_search_position(r.text) AS position
                {source}
                  AND (?4 IS NULL OR (r.at, s.id, r.inode, r.offset, r.ordinal) < (?4, ?5, ?6, ?7, ?8))
                  AND position > 0
                ORDER BY r.at DESC, s.id DESC, r.inode DESC, r.offset DESC, r.ordinal DESC
                LIMIT ?3
            )
            SELECT id, at, inode, offset, ordinal, kind = 'user', coalesce(g.generation, ''),
                   CASE WHEN position > 61 THEN '…' ELSE '' END ||
                       substr(text, max(1, position - 60), max(280, ?2 + 120)) ||
                       CASE WHEN length(text) >= max(1, position - 60) + max(280, ?2 + 120)
                            THEN '…' ELSE '' END
            FROM matches LEFT JOIN log_generations g ON g.path = matches.path
            ORDER BY at DESC, id DESC, inode DESC, offset DESC, ordinal DESC"
    );
    let mut statement = db.prepare_cached(&sql).map_err(err)?;
    let rows = statement
        .query_map(
            params![
                sessions,
                excerpt_match_width as i64,
                LIMIT as i64 + 1,
                before.map(|p| p.at),
                before.map(|p| p.session.as_str()),
                before.map(|p| p.inode),
                before.map(|p| p.offset),
                before.map(|p| p.ordinal)
            ],
            |row| {
                Ok(MessageMatch {
                    position: MessagePosition {
                        session: row.get(0)?,
                        at: row.get(1)?,
                        inode: row.get(2)?,
                        offset: row.get(3)?,
                        ordinal: row.get(4)?,
                    },
                    user: row.get(5)?,
                    generation: row.get(6)?,
                    text: row.get(7)?,
                })
            },
        )
        .map_err(err)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
}

fn read_message(
    db: &Connection,
    position: &MessagePosition,
    generation: &str,
) -> io::Result<Option<String>> {
    register_log_runtime(db)?;
    db.prepare_cached(
        "SELECT r.text
         FROM agent_sessions s
         JOIN log_files l ON l.path = s.transcript AND l.cli_id = s.cli_session_id
                         AND l.runtime = message_log_runtime(s.runtime)
         JOIN session_records r ON r.path = l.path
         LEFT JOIN log_generations g ON g.path = r.path
         WHERE s.id = ?1 AND r.inode = ?2 AND r.offset = ?3 AND r.ordinal = ?4 AND r.at = ?5
           AND r.kind IN ('user','assistant') AND coalesce(g.generation, '') = ?6",
    )
    .map_err(err)?
    .query_row(
        params![
            position.session,
            position.inode,
            position.offset,
            position.ordinal,
            position.at,
            generation
        ],
        |row| row.get(0),
    )
    .optional()
    .map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        crate::content::schema(&db).unwrap();
        db.execute_batch(
            "CREATE TABLE agent_sessions(id TEXT PRIMARY KEY, transcript TEXT NOT NULL,
                                         runtime TEXT NOT NULL, cli_session_id TEXT NOT NULL);
             CREATE TABLE log_files(path TEXT PRIMARY KEY, runtime TEXT NOT NULL, cli_id TEXT);
             CREATE TABLE log_generations(path TEXT PRIMARY KEY, generation TEXT NOT NULL);
             INSERT INTO agent_sessions VALUES ('s', 'log', 'Codex', 'old'),
                                               ('hidden', 'other', 'Claude', 'separate');
             INSERT INTO log_files VALUES ('log', 'codex', 'old'), ('other', 'claude', 'separate');
             INSERT INTO log_generations VALUES ('log', 'original');",
        )
        .unwrap();
        db
    }

    #[test]
    fn search_reads_old_prompts_and_replies_in_visible_sessions() {
        let db = fixture();
        db.execute_batch(
            "INSERT INTO session_records VALUES ('log',1,10,0,10,'user','昨天 #636 是什么意思','',NULL);
             INSERT INTO session_records VALUES ('log',1,20,0,20,'assistant','海鹏，有两个画布的 PR #636','',NULL);
             INSERT INTO session_records VALUES ('log',1,30,0,30,'tool_result','#636','',NULL);
             INSERT INTO session_records VALUES ('other',1,30,0,30,'user','#636','',NULL);
             INSERT INTO session_records VALUES ('log',1,40,0,40,'user','今天 #636 有评论了','',NULL);",
        )
        .unwrap();

        let (hits, next) = search(&db, "#636", &["s".into()], None).unwrap();
        assert!(next.is_none());
        assert_eq!(
            hits.iter()
                .map(|hit| (hit.position.at, hit.user))
                .collect::<Vec<_>>(),
            [(40, true), (20, false), (10, true)]
        );
        let (hits, _) = search(&db, "画布的 pr", &["s".into()], None).unwrap();
        assert_eq!(hits[0].text, "海鹏，有两个画布的 PR #636");
        let (hits, _) = search(&db, "是什么意思", &["s".into()], None).unwrap();
        assert_eq!(hits[0].text, "昨天 #636 是什么意思");
    }

    #[test]
    fn a_secret_across_the_edge_of_a_passage_stays_hidden() {
        let db = fixture();
        let key = format!("sk-ant-{}", "a1B2".repeat(20));
        let texts = [
            format!("{} token={key} needle here", "x ".repeat(50)),
            format!("needle {} token={key} end", "y ".repeat(120)),
            format!("only inside token=sk-ant-needle{}", "a1B2".repeat(8)),
        ];
        for (n, text) in texts.iter().enumerate() {
            let sql = "INSERT INTO session_records VALUES ('log',1,?1,0,?1,'user',?2,'',NULL)";
            db.execute(sql, params![n as i64 + 1, text]).unwrap();
        }
        let (hits, _) = search(&db, "needle", &["s".into()], None).unwrap();
        assert_eq!(hits.len(), 3);
        let parts = |hits: &[MessageMatch]| {
            let all: String = hits
                .iter()
                .map(|h| fibo_core::redact::redact(&h.text))
                .collect();
            all.contains("a1B2a1B2")
        };
        assert!(parts(&hits), "cut first, part of a key is not recognized");
        let hidden = hide_secrets(&db, "needle", hits).unwrap();
        assert_eq!(hidden.len(), 2, "a match inside a secret is not told");
        assert!(!parts(&hidden) && hidden.iter().all(|h| h.text.contains("needle")));
    }

    #[test]
    fn saved_search_and_highlights_share_unicode_case_matching() {
        let db = fixture();
        let text = format!(
            "{} E\u{301}te\u{301} à 女友 et Kelvin, puis İSTANBUL.",
            "旧消息 ".repeat(90)
        );
        db.execute(
            "INSERT INTO session_records VALUES ('log',1,10,0,10,'user',?1,'',NULL)",
            [&text],
        )
        .unwrap();
        for query in [
            "été",
            "ÉTÉ À",
            "女友",
            "kelvin",
            "KELVIN",
            "İSTANBUL",
            "i\u{307}stanbul",
        ] {
            let (hits, _) = search(&db, query, &["s".into()], None).unwrap();
            assert_eq!(hits.len(), 1, "query: {query}");
            assert!(hits[0].text.starts_with('…'));
            assert_eq!(
                read_message(&db, &hits[0].position, &hits[0].generation).unwrap(),
                Some(text.clone())
            );
            assert!(
                !fibo_core::text_search::match_ranges(&hits[0].text, query).is_empty(),
                "query: {query}"
            );
        }
    }

    #[test]
    fn saved_unicode_excerpt_keeps_a_long_decomposed_match() {
        let db = fixture();
        let original = "E\u{301}".repeat(200);
        let text = format!("{}{}{}", "前".repeat(95), original, "后".repeat(160));
        db.execute(
            "INSERT INTO session_records VALUES ('log',1,10,0,10,'user',?1,'',NULL)",
            [&text],
        )
        .unwrap();
        let query = "É".repeat(200);
        let (hits, _) = search(&db, &query, &["s".into()], None).unwrap();
        assert_eq!(hits.len(), 1);
        let excerpt = &hits[0].text;
        let highlights = fibo_core::text_search::match_ranges(excerpt, &query);
        assert_eq!(highlights.len(), 1);
        assert_eq!(&excerpt[highlights[0].clone()], original);
    }

    #[test]
    fn ascii_search_keeps_literal_punctuation_and_character_offsets() {
        let db = fixture();
        let prefix = "前".repeat(60);
        let text = format!("{prefix}🙂[ID.7] then [idX7]");
        db.execute(
            "INSERT INTO session_records VALUES ('log',1,10,0,10,'user',?1,'',NULL)",
            [&text],
        )
        .unwrap();
        let (hits, cursor) = search(&db, "[id.7]", &["s".into()], None).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(cursor.is_none());
        assert_eq!(
            hits[0].text,
            format!("…{}🙂[ID.7] then [idX7]", "前".repeat(59))
        );
        assert!(search(&db, "id.8", &["s".into()], None)
            .unwrap()
            .0
            .is_empty());
    }

    #[test]
    fn pages_cross_equal_timestamps_with_no_gaps_or_duplicates() {
        let db = fixture();
        db.execute_batch(
            "WITH RECURSIVE numbers(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM numbers WHERE n<207)
             INSERT INTO session_records
             SELECT CASE WHEN n % 2 = 0 THEN 'log' ELSE 'other' END, 1, n/4, n%4, 100,
                    'user', 'match', '', NULL FROM numbers;",
        )
        .unwrap();
        let sessions = ["s".into(), "hidden".into()];
        let (first, cursor) = search(&db, "match", &sessions, None).unwrap();
        db.execute(
            "INSERT INTO session_records VALUES ('log',1,200,0,101,'user','match','',NULL)",
            [],
        )
        .unwrap();
        let (second, cursor) = search(&db, "match", &sessions, cursor.as_ref()).unwrap();
        let (last, cursor) = search(&db, "match", &sessions, cursor.as_ref()).unwrap();
        assert_eq!((first.len(), second.len(), last.len()), (100, 100, 7));
        assert!(cursor.is_none());
        let ids = first
            .iter()
            .chain(&second)
            .chain(&last)
            .map(|m| m.position.offset * 4 + m.position.ordinal)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            ids.into_iter().collect::<Vec<_>>(),
            (1..=207).collect::<Vec<_>>()
        );
    }

    #[test]
    fn recent_pages_and_full_scan_keep_the_same_messages() {
        let db = fixture();
        db.execute_batch(
            "DROP INDEX session_records_search_time;
             WITH RECURSIVE numbers(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM numbers WHERE n<720)
             INSERT INTO session_records
             SELECT CASE WHEN n % 8 = 0 THEN 'other' ELSE 'log' END, 1, n, 0,
                    CASE WHEN n <= 230 THEN 100 ELSE 100 + n / 3 END,
                    'user', CASE n WHEN 1 THEN '匹配 rare-only' ELSE '匹配' END, '', NULL
             FROM numbers;",
        )
        .unwrap();
        // Opening a saved database builds the index over the records it already has.
        crate::content::schema(&db).unwrap();
        let sessions = ["s".into(), "hidden".into()];
        let (first, cursor) = search(&db, "匹配", &sessions, None).unwrap();
        assert_eq!(first.len(), LIMIT);

        // search registers the matching function on this connection. Compare the
        // two scanning paths directly so falling back cannot hide a broken probe.
        let scope = serde_json::to_string(&sessions).unwrap();
        for before in [None, cursor.as_ref()] {
            let recent = search_page(&db, &scope, 2, before, true).unwrap();
            assert_eq!(recent.len(), LIMIT + 1);
            assert_eq!(recent, search_page(&db, &scope, 2, before, false).unwrap());
        }

        let (rare, next) = search(&db, "rare-only", &sessions, None).unwrap();
        assert!(next.is_none());
        assert_eq!(rare[0].position.offset, 1);
        let (hidden, next) = search(&db, "匹配", &sessions[1..], None).unwrap();
        assert!(next.is_none());
        assert_eq!(hidden.len(), 90);
        assert!(hidden.iter().all(|hit| hit.position.session == "hidden"));
    }

    #[test]
    fn removed_or_reused_logs_cannot_supply_results_to_the_old_session() {
        let db = fixture();
        db.execute(
            "INSERT INTO session_records VALUES ('log',1,10,0,10,'user','fixture old','',NULL)",
            [],
        )
        .unwrap();
        let old = ["s".into()];
        let (hits, _) = search(&db, "fixture", &old, None).unwrap();
        let previous = &hits[0];
        assert_eq!(
            read_message(&db, &previous.position, &previous.generation).unwrap(),
            Some("fixture old".into())
        );

        db.execute("DELETE FROM log_files WHERE path='log'", [])
            .unwrap();
        assert!(search(&db, "fixture", &old, None).unwrap().0.is_empty());
        assert!(read_message(&db, &previous.position, &previous.generation)
            .unwrap()
            .is_none());

        db.execute_batch(
            "INSERT INTO log_files VALUES ('log', 'claude', 'old');
             INSERT INTO agent_sessions VALUES ('replacement', 'log', 'Claude', 'old');
             UPDATE session_records SET text='fixture replacement' WHERE path='log';",
        )
        .unwrap();
        let visible = ["s".into(), "replacement".into()];
        let (hits, _) = search(&db, "fixture", &visible, None).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].position.session, "replacement");
        assert!(read_message(&db, &previous.position, &previous.generation)
            .unwrap()
            .is_none());

        db.execute_batch(
            "UPDATE log_files SET runtime='codex',cli_id='new' WHERE path='log';
             UPDATE agent_sessions SET runtime='Codex',cli_session_id='new' WHERE id='replacement';",
        )
        .unwrap();
        let (hits, _) = search(&db, "fixture", &visible, None).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].position.session, "replacement");
        assert_eq!(
            read_message(&db, &hits[0].position, &hits[0].generation).unwrap(),
            Some("fixture replacement".into())
        );
        assert!(read_message(&db, &previous.position, &previous.generation)
            .unwrap()
            .is_none());
    }

    #[test]
    fn opens_the_exact_message_instead_of_an_excerpt_or_nearby_match() {
        let db = fixture();
        let text = format!("{} #636 {}", "opening ".repeat(60), "closing ".repeat(60));
        db.execute(
            "INSERT INTO session_records VALUES ('log',1,10,0,10,'assistant',?1,'',NULL)",
            [&text],
        )
        .unwrap();
        db.execute("INSERT INTO session_records VALUES ('log',1,10,1,10,'user','#636 different message','',NULL)", []).unwrap();
        let (hits, _) = search(&db, "#636", &["s".into()], None).unwrap();
        let hit = &hits[1];
        assert_ne!(hit.text, text);
        assert_eq!(
            read_message(&db, &hit.position, &hit.generation).unwrap(),
            Some(text)
        );
        db.execute(
            "UPDATE log_generations SET generation='rewritten' WHERE path='log'",
            [],
        )
        .unwrap();
        assert!(read_message(&db, &hit.position, &hit.generation)
            .unwrap()
            .is_none());
    }
}
