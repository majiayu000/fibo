//! A decision belongs to the turn actually seen by the user. Keep that evidence beside
//! the exact history entry, so a log checkpoint and a later workspace write can recover
//! independently, and an older host's new history entry cannot inherit an old marker.
use super::*;
use fibo_core::content::Content;
use rusqlite::OptionalExtension;

pub(super) const SCHEMA: &str =
    "CREATE INDEX IF NOT EXISTS outcome_history_latest ON outcome_history(session_id,sequence);
     CREATE TABLE IF NOT EXISTS outcome_turns (
       sequence INTEGER PRIMARY KEY REFERENCES outcome_history(sequence),
       seen_turn TEXT NOT NULL, indexed_turn TEXT
     );";

pub(super) fn record(db: &Connection, w: &Workspace, change: &OutcomeChange) -> io::Result<()> {
    if change.after == Outcome::Open {
        return Ok(());
    }
    let Some(turn) = w.current_turn(&change.session) else {
        return Ok(());
    };
    let Some(s) = w.agent_sessions.iter().find(|s| s.id == change.session) else {
        return Ok(());
    };
    let saved_before = checkpoint_predecessor(db, s, turn, w.content[&s.id].turn_started_at())?;
    db.prepare_cached("INSERT INTO outcome_turns VALUES(?1,?2,?3)")
        .map_err(db_error)?
        .execute(params![db.last_insert_rowid(), turn, saved_before])
        .map_err(db_error)?;
    Ok(())
}

/// The in-memory index may be ahead of its saved card, or indexing may already be
/// ahead of the workspace. Only the former leaves an older checkpoint at acceptance.
fn checkpoint_predecessor(
    db: &Connection,
    s: &AgentSession,
    seen: &str,
    started: u64,
) -> io::Result<Option<String>> {
    let checkpoint: Option<(String, i64)> = db
        .prepare_cached(
            "SELECT coalesce(json_extract(c.projection,'$.turn_key'),''),
                    coalesce(c.projection ->> 'turn_started',0)
             FROM session_content c JOIN log_files l USING(path)
             WHERE l.path=?1 AND l.runtime=?2 AND l.cli_id=?3 AND json_valid(c.projection)",
        )
        .map_err(db_error)?
        .query_row(
            params![s.transcript, s.runtime.executable(), s.cli_session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(db_error)?;
    let Some((indexed, at)) = checkpoint.filter(|(key, _)| !key.is_empty() && key != seen) else {
        return Ok(None);
    };
    // Several turns can start in one second. The exact running record keeps their
    // order when the two keys have file positions on the same incarnation of the log.
    let started = i64::try_from(started).map_err(db_error)?;
    let offset = |key: &str, at: i64| -> io::Result<Option<(i64, i64)>> {
        db.prepare_cached(
            "SELECT inode,offset FROM session_records
             WHERE path=?1 AND at=?2 AND kind='turn' AND text='Running'
               AND inode<>0 AND coalesce(nullif(call_id,''), printf('%d:%d',at,offset))=?3
             ORDER BY offset DESC LIMIT 1",
        )
        .map_err(db_error)?
        .query_row(params![s.transcript, at, key], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
        .map_err(db_error)
    };
    let is_predecessor = match (offset(&indexed, at)?, offset(seen, started)?) {
        (Some((old_inode, old)), Some((seen_inode, new))) if old_inode == seen_inode => old < new,
        // A hook or imported tail can lack positions. With no proof the existing
        // checkpoint advanced, give it the benefit of the doubt to protect the decision.
        _ => at <= started,
    };
    Ok(is_predecessor.then_some(indexed))
}

impl Store {
    pub(crate) fn reopen_for_turn(
        &self,
        w: &mut Workspace,
        position: usize,
        card: &Content,
    ) -> io::Result<()> {
        let session = &w.agent_sessions[position];
        if session.outcome == Outcome::Open || card.turn_key.is_empty() {
            return Ok(());
        }
        let marker = self
            .0
            .prepare_cached(
                "SELECT seen_turn,indexed_turn FROM outcome_turns WHERE sequence=(
                   SELECT MAX(sequence) FROM outcome_history WHERE session_id=?1
                 )",
            )
            .map_err(db_error)?
            .query_row([&session.id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .optional()
            .map_err(db_error)?;
        let same_turn = |key: &str| {
            key == card.turn_key || (!key.is_empty() && key == card.turn_key_before_recovery)
        };
        let newer = match marker {
            Some((seen, indexed)) => {
                !same_turn(&seen) && !indexed.as_deref().is_some_and(same_turn)
            }
            None => w
                .current_turn(&session.id)
                .is_some_and(|previous| !same_turn(previous)),
        };
        if newer {
            let id = session.id.clone();
            w.change_outcome(&id, Outcome::Open, card.turn_started_at(), "新回合")
                .map_err(io::Error::other)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_predecessor_in_the_same_second_is_not_a_new_turn() {
        let db = Connection::open_in_memory().unwrap();
        crate::log_index::Index::create_schema(&db).unwrap();
        let w = fibo_core::sample::every_state();
        let mut session = w.agent_sessions[0].clone();
        session.runtime = Agent::Codex;
        session.cli_session_id = "chat".into();
        session.transcript = "path".into();
        db.execute_batch(
            "INSERT INTO log_files VALUES('path','codex',1,1,0,x'',0,'chat','/tmp',0);
             INSERT INTO session_records VALUES('path',1,10,0,100,'turn','Running','one',NULL);
             INSERT INTO session_records VALUES('path',1,20,0,100,'turn','Running','two',NULL);
             INSERT INTO session_content VALUES('path','','',0,
               '{\"turn_key\":\"one\",\"turn_started\":100}','{}');",
        )
        .unwrap();
        assert_eq!(
            checkpoint_predecessor(&db, &session, "two", 100)
                .unwrap()
                .as_deref(),
            Some("one"),
        );
        db.execute(
            "UPDATE session_content SET projection=json_set(projection,'$.turn_key','two')",
            [],
        )
        .unwrap();
        assert_eq!(
            checkpoint_predecessor(&db, &session, "one", 100).unwrap(),
            None
        );
    }

    #[test]
    fn a_newer_history_entry_from_an_older_host_does_not_reuse_the_old_marker() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE outcome_history(sequence INTEGER PRIMARY KEY,session_id TEXT);",
        )
        .unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let store = Store(db);
        let mut w = fibo_core::sample::every_state();
        let id = w.agent_sessions[0].id.clone();
        w.agent_sessions[0].outcome = Outcome::Completed;
        let card = Content {
            turn_key: "new".into(),
            ..Content::default()
        };
        w.content
            .insert(id.clone(), std::sync::Arc::new(card.clone()));
        store
            .0
            .execute("INSERT INTO outcome_history VALUES(1,?1),(2,?1)", [&id])
            .unwrap();
        store
            .0
            .execute("INSERT INTO outcome_turns VALUES(1,'old',NULL)", [])
            .unwrap();
        store.reopen_for_turn(&mut w, 0, &card).unwrap();
        assert_eq!(w.agent_sessions[0].outcome, Outcome::Completed);
    }
}
