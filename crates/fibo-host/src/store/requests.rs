//! What became of each named write (`RequestId`), so a resend takes effect once. An
//! applied write is recorded in the transaction that saves its change, so the change and
//! its record land together or not at all; a refused one is recorded on its own.
use super::{db_error, Store};
use fibo_core::{
    model::Workspace,
    protocol::{HandedClose, RequestId, REQUEST_KEPT_SECS},
};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::io;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const TABLE: &str = "CREATE TABLE IF NOT EXISTS requests (client TEXT NOT NULL, id TEXT NOT NULL, at INTEGER NOT NULL, error TEXT, PRIMARY KEY(client,id));
    CREATE INDEX IF NOT EXISTS requests_at ON requests(at);
    CREATE TABLE IF NOT EXISTS request_intents (
        client TEXT NOT NULL, id TEXT NOT NULL, digest BLOB NOT NULL,
        PRIMARY KEY(client,id), FOREIGN KEY(client,id) REFERENCES requests(client,id) ON DELETE CASCADE
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS addspace_requests (
        client TEXT NOT NULL, id TEXT NOT NULL, space_id TEXT NOT NULL,
        PRIMARY KEY(client,id), FOREIGN KEY(client,id) REFERENCES requests(client,id) ON DELETE CASCADE
    );
    CREATE TABLE IF NOT EXISTS outcome_requests (
        client TEXT NOT NULL, id TEXT NOT NULL, version TEXT NOT NULL,
        PRIMARY KEY(client,id), FOREIGN KEY(client,id) REFERENCES requests(client,id) ON DELETE CASCADE
    );
    CREATE TABLE IF NOT EXISTS open_requests (
        client TEXT NOT NULL, id TEXT NOT NULL, fingerprint TEXT NOT NULL, terminal TEXT NOT NULL,
        PRIMARY KEY(client,id), FOREIGN KEY(client,id) REFERENCES requests(client,id) ON DELETE CASCADE
    );
    CREATE TABLE IF NOT EXISTS close_requests (
        client TEXT NOT NULL, id TEXT NOT NULL, targets TEXT NOT NULL,
        PRIMARY KEY(client,id), FOREIGN KEY(client,id) REFERENCES requests(client,id) ON DELETE CASCADE
    );";

/// The particular shell owned by the PTY when its layout was removed.
#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct StopTarget {
    pub terminal: String,
    pub pid: u32,
    pub started: Option<u64>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct PendingClose {
    pub host_instance: String,
    pub targets: Vec<StopTarget>,
    /// Original closure plans protected by the layout commit, until their grace ends.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plans: Vec<HandedClose>,
}

/// The operation tag and the caller's explicit inputs, before the host fills
/// in any defaults. No input text or attachment paths go into the receipt.
#[derive(Clone, Copy)]
pub(crate) struct NamedWrite<'a> {
    pub id: &'a RequestId,
    digest: [u8; 32],
}

impl<'a> NamedWrite<'a> {
    pub fn new(id: &'a RequestId, intent: impl serde::Serialize) -> io::Result<Self> {
        let mut hash = Sha256::new();
        serde_json::to_writer(&mut hash, &intent)?;
        Ok(Self {
            id,
            digest: hash.finalize().into(),
        })
    }
}

pub(crate) struct AppliedRequest<'a> {
    pub write: NamedWrite<'a>,
    pub space: Option<&'a str>,
    pub outcome_version: Option<&'a str>,
    /// Fingerprint, terminal, and whether checkout already reserved the receipt.
    pub opening: Option<(&'a str, &'a str, bool)>,
    pub closing: Option<&'a PendingClose>,
}

/// Stands in the error column while a named act runs: found later, the host stopped in
/// the middle and cannot tell whether the act happened.
pub(super) const STARTED: &str = "\u{0}started";
const WORKTREE_RETAINED: &str = "\u{0}worktree retained:";
pub const UNSURE: &str =
    "电脑上的 Fibo 在执行这一步时停了，不确定执行了没有；看一眼屏幕再决定要不要重发";

impl Store {
    /// The outcome recorded for `request`: applied (`Ok`) or refused with its error; one
    /// that started and never finished is reported as [`UNSURE`], never run again.
    pub fn settled(&self, request: &RequestId) -> io::Result<Option<Result<(), String>>> {
        self.read_receipt(request, None)
    }

    pub(crate) fn replay(&self, write: NamedWrite<'_>) -> io::Result<Option<Result<(), String>>> {
        self.read_receipt(write.id, Some(&write.digest))
    }

    fn read_receipt(
        &self,
        request: &RequestId,
        expected: Option<&[u8]>,
    ) -> io::Result<Option<Result<(), String>>> {
        let mut stmt = self
            .0
            .prepare_cached(
                "SELECT error,digest FROM requests LEFT JOIN request_intents USING(client,id)
             WHERE client=?1 AND id=?2",
            )
            .map_err(db_error)?;
        let mut rows = stmt
            .query(params![request.client, request.id])
            .map_err(db_error)?;
        let Some(row) = rows.next().map_err(db_error)? else {
            return Ok(None);
        };
        if let Some(expected) = expected {
            let digest: Option<Vec<u8>> = row.get(1).map_err(db_error)?;
            let Some(original) = digest else {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    t!("旧回执无法核对原请求，未重新执行，请先检查原结果"),
                ));
            };
            if original != expected {
                return Err(io::Error::other(t!(
                    "这个请求号已用于不同的操作，未重新执行，请核对原结果"
                )));
            }
        }
        let error: Option<String> = row.get(0).map_err(db_error)?;
        Ok(Some(match error {
            None => Ok(()),
            Some(e) if e == STARTED => Err(UNSURE.to_owned()),
            Some(e) => Err(e),
        }))
    }
    /// The original result for `addspace`, even if the directory was moved or reused.
    pub fn addspace_target(&self, request: &RequestId) -> io::Result<Option<String>> {
        self.0
            .query_row(
                "SELECT space_id FROM addspace_requests WHERE client=?1 AND id=?2",
                params![request.client, request.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_error)
    }

    /// The exact version delivered by the first execution, if it changed the outcome.
    pub fn outcome_version(&self, request: &RequestId) -> io::Result<Option<String>> {
        self.0
            .query_row(
                "SELECT version FROM outcome_requests WHERE client=?1 AND id=?2",
                params![request.client, request.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_error)
    }

    pub(crate) fn open_receipt(&self, request: &RequestId) -> io::Result<Option<(String, String)>> {
        self.0
            .query_row(
                "SELECT fingerprint,terminal FROM open_requests WHERE client=?1 AND id=?2",
                params![request.client, request.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(db_error)
    }

    pub(crate) fn pending_close(&self, request: &RequestId) -> io::Result<Option<PendingClose>> {
        let targets: Option<String> = self
            .0
            .query_row(
                "SELECT targets FROM close_requests WHERE client=?1 AND id=?2",
                params![request.client, request.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_error)?;
        targets
            .map(|targets| serde_json::from_str(&targets).map_err(db_error))
            .transpose()
    }

    pub(crate) fn close_progress(
        &mut self,
        request: &RequestId,
        closing: &PendingClose,
    ) -> io::Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_error)?;
        update_close(&tx, request, closing)?;
        tx.commit().map_err(db_error)
    }

    pub(crate) fn close_plans(&self) -> io::Result<Vec<(RequestId, HandedClose)>> {
        Ok(close_records(&self.0)?
            .into_iter()
            .flat_map(|(request, close)| {
                close
                    .plans
                    .into_iter()
                    .map(move |plan| (request.clone(), plan))
            })
            .collect())
    }

    pub(crate) fn forget_close_plan(
        &mut self,
        request: &RequestId,
        plan: &HandedClose,
    ) -> io::Result<()> {
        if let Some(mut closing) = self.pending_close(request)? {
            let before = closing.plans.len();
            closing.plans.retain(|stored| stored != plan);
            if closing.plans.len() != before {
                self.close_progress(request, &closing)?;
            }
        }
        Ok(())
    }

    pub fn record_existing_space(&mut self, write: NamedWrite<'_>, space: &str) -> io::Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_error)?;
        record_applied(
            &tx,
            AppliedRequest {
                write,
                space: Some(space),
                outcome_version: None,
                opening: None,
                closing: None,
            },
        )?;
        tx.commit().map_err(db_error)
    }

    /// Marks a named act as begun, before it touches anything (typing into a terminal).
    pub fn started(&mut self, write: NamedWrite<'_>) -> io::Result<()> {
        self.record_result(write, STARTED)
    }

    /// A start or a refusal has no workspace change to carry the transaction.
    pub fn record_result(&mut self, write: NamedWrite<'_>, error: &str) -> io::Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(db_error)?;
        record(&tx, write, Some(error))?;
        tx.commit().map_err(db_error)
    }

    pub fn finished(&mut self, request: &RequestId, error: Option<&str>) -> io::Result<()> {
        finish(&self.0, request, error)
    }
    /// The launch failed, but Git already made a worktree. Keep the reason and its
    /// path in the original receipt so another bridge can still report it.
    pub(crate) fn retain_worktree(&mut self, request: &RequestId, reason: &str) -> io::Result<()> {
        self.finished(request, Some(&format!("{WORKTREE_RETAINED}{reason}")))
    }

    pub(crate) fn retained_worktree_reason(error: &str) -> Option<&str> {
        error.strip_prefix(WORKTREE_RETAINED)
    }
    /// Drops a named act turned away before it touched anything, so the same request
    /// sent again is tried again instead of answered with that refusal.
    pub fn forgotten(&mut self, request: &RequestId) -> io::Result<()> {
        self.0
            .execute(
                "DELETE FROM requests WHERE client=?1 AND id=?2",
                params![request.client, request.id],
            )
            .map_err(db_error)?;
        Ok(())
    }
}

fn close_records(db: &Connection) -> io::Result<Vec<(RequestId, PendingClose)>> {
    let mut statement = db
        .prepare_cached("SELECT client,id,targets FROM close_requests")
        .map_err(db_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                RequestId {
                    client: row.get(0)?,
                    id: row.get(1)?,
                },
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(db_error)?;
    let mut records = Vec::new();
    for row in rows {
        let (request, payload) = row.map_err(db_error)?;
        match serde_json::from_str(&payload) {
            Ok(closing) => records.push((request, closing)),
            Err(error) => log::warn!("read pending close: {error}"),
        }
    }
    Ok(records)
}

fn update_close(db: &Connection, request: &RequestId, closing: &PendingClose) -> io::Result<()> {
    if closing.plans.is_empty() && closing.targets.is_empty() {
        db.execute(
            "DELETE FROM close_requests WHERE client=?1 AND id=?2",
            params![request.client, request.id],
        )
        .map_err(db_error)?;
    } else {
        db.execute(
            "UPDATE close_requests SET targets=?3 WHERE client=?1 AND id=?2",
            params![
                request.client,
                request.id,
                serde_json::to_string(closing).map_err(db_error)?
            ],
        )
        .map_err(db_error)?;
    }
    let error = (!closing.targets.is_empty()).then_some(STARTED);
    db.execute(
        "UPDATE requests SET error=?3 WHERE client=?1 AND id=?2",
        params![request.client, request.id, error],
    )
    .map_err(db_error)?;
    Ok(())
}

/// A restored pane supersedes its old stop in the same transaction as placement.
pub(super) fn cancel_reopened(db: &Connection, workspace: &Workspace) -> io::Result<()> {
    for (request, mut closing) in close_records(db)? {
        let before = closing.targets.len() + closing.plans.len();
        closing
            .targets
            .retain(|target| workspace.terminal_tab(&target.terminal).is_none());
        closing
            .plans
            .retain(|plan| workspace.terminal_tab(&plan.terminal).is_none());
        if closing.targets.len() + closing.plans.len() != before {
            update_close(db, &request, &closing)?;
        }
    }
    Ok(())
}

pub(super) fn record_applied(db: &Connection, request: AppliedRequest<'_>) -> io::Result<()> {
    let closing = request
        .closing
        .filter(|closing| !closing.targets.is_empty());
    let id = request.write.id;
    if matches!(request.opening, Some((_, _, true))) {
        finish(db, id, None)?;
    } else {
        record(db, request.write, closing.map(|_| STARTED))?;
    }
    if let Some(closing) = closing {
        db.execute(
            "INSERT INTO close_requests VALUES(?1,?2,?3)",
            params![
                id.client,
                id.id,
                serde_json::to_string(closing).map_err(db_error)?
            ],
        )
        .map_err(db_error)?;
    }
    if let Some(space) = request.space {
        db.execute(
            "INSERT INTO addspace_requests VALUES(?1,?2,?3)",
            params![id.client, id.id, space],
        )
        .map_err(db_error)?;
    }
    if let Some(version) = request.outcome_version {
        db.execute(
            "INSERT INTO outcome_requests VALUES(?1,?2,?3)",
            params![id.client, id.id, version],
        )
        .map_err(db_error)?;
    }
    if let Some((fingerprint, terminal, _)) = request.opening {
        db.execute(
            "INSERT INTO open_requests VALUES(?1,?2,?3,?4)",
            params![id.client, id.id, fingerprint, terminal],
        )
        .map_err(db_error)?;
    }
    Ok(())
}

/// Records an outcome and forgets those older than a day.
fn record(db: &Connection, write: NamedWrite<'_>, error: Option<&str>) -> io::Result<()> {
    let request = write.id;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let now = i64::try_from(now).map_err(db_error)?;
    let kept = i64::try_from(REQUEST_KEPT_SECS).map_err(db_error)?;
    db.execute("DELETE FROM requests WHERE at < ?1", [now - kept])
        .map_err(db_error)?;
    db.execute(
        "INSERT INTO requests VALUES(?1,?2,?3,?4)",
        params![request.client, request.id, now, error],
    )
    .map_err(db_error)?;
    db.execute(
        "INSERT INTO request_intents VALUES(?1,?2,?3)",
        params![request.client, request.id, write.digest],
    )
    .map_err(db_error)?;
    Ok(())
}

/// Settlement must keep the original intent, timestamp and linked targets.
/// REPLACE deletes those rows by cascade.
fn finish(db: &Connection, request: &RequestId, error: Option<&str>) -> io::Result<()> {
    let changed = db
        .execute(
            "UPDATE requests SET error=?3 WHERE client=?1 AND id=?2 AND error=?4",
            params![request.client, request.id, error, STARTED],
        )
        .map_err(db_error)?;
    if changed != 1 {
        return Err(io::Error::other(t!(
            "没有找到进行中的写入，结果未确认，请检查原操作"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_accepted_close_retains_its_timer_but_never_replays_the_edit() {
        use fibo_core::protocol::HandedStopGroup;
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        db.execute_batch(TABLE).unwrap();
        let mut store = Store(db);
        let request = RequestId {
            client: "fixture".into(),
            id: "closed".into(),
        };
        // The former payload did not include timers.
        let old_payload =
            r#"{"host_instance":"previous","targets":[{"terminal":"pty","pid":19,"started":42}]}"#;
        let mut close: PendingClose = serde_json::from_str(old_payload).unwrap();
        assert!(close.plans.is_empty());
        let plan = HandedClose {
            terminal: "pty".into(),
            deadline_ms: 5000,
            groups: vec![HandedStopGroup {
                id: 19,
                members: vec![(19, 42), (20, 43)],
            }],
        };
        let conservative = HandedClose {
            deadline_ms: 4990,
            ..plan.clone()
        };
        close.plans.push(conservative.clone());
        record_applied(
            &store.0,
            AppliedRequest {
                write: NamedWrite::new(&request, "closing").unwrap(),
                space: None,
                outcome_version: None,
                opening: None,
                closing: Some(&close),
            },
        )
        .unwrap();
        close.targets.clear();
        close.plans[0] = plan.clone();
        store
            .0
            .execute_batch(
                "CREATE TEMP TRIGGER refuse_close_ack BEFORE UPDATE ON requests
            BEGIN SELECT RAISE(ABORT,'close ack write failed'); END;",
            )
            .unwrap();
        assert!(store.close_progress(&request, &close).is_err());
        assert_eq!(store.settled(&request).unwrap(), Some(Err(UNSURE.into())));
        assert_eq!(
            store.close_plans().unwrap(),
            [(request.clone(), conservative)]
        );
        store
            .0
            .execute_batch("DROP TRIGGER refuse_close_ack;")
            .unwrap();
        store.close_progress(&request, &close).unwrap();
        assert_eq!(store.settled(&request).unwrap(), Some(Ok(())));
        assert_eq!(
            store.close_plans().unwrap(),
            [(request.clone(), plan.clone())]
        );
        store
            .forget_close_plan(
                &request,
                &HandedClose {
                    deadline_ms: 5010,
                    ..plan.clone()
                },
            )
            .unwrap();
        assert_eq!(store.close_plans().unwrap().len(), 1);
        store.forget_close_plan(&request, &plan).unwrap();
        assert!(store.pending_close(&request).unwrap().is_none());
        assert_eq!(store.settled(&request).unwrap(), Some(Ok(())));
    }

    #[test]
    fn close_layout_and_pending_receipt_commit_together_and_survive_reopen() {
        use fibo_core::model::{Edit, Space};
        let root = std::env::temp_dir().join(format!("fibo-close-rq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let (mut store, initial) = Store::open(&root).unwrap();
        let space = Space {
            id: "s".into(),
            name: "Fixture".into(),
            cwd: root.display().to_string(),
        };
        let mut before = initial.clone();
        before.edit(Edit::AddSpace(space.clone())).unwrap();
        before
            .edit(Edit::AddSpace(Space {
                id: "other".into(),
                ..space
            }))
            .unwrap();
        store.save(&initial, &before).unwrap();
        let mut next = before.clone();
        next.edit(Edit::DeleteSpace(before.space_removal("s")))
            .unwrap();
        let id = RequestId {
            client: "fixture".into(),
            id: "close".into(),
        };
        let mut pending = PendingClose {
            host_instance: "previous host".into(),
            plans: vec![],
            targets: vec![
                StopTarget {
                    terminal: "kept".into(),
                    pid: 125,
                    started: Some(42),
                },
                StopTarget {
                    terminal: "another".into(),
                    pid: 150,
                    started: Some(55),
                },
            ],
        };
        let receipt = || {
            Some(AppliedRequest {
                write: NamedWrite::new(&id, "close").unwrap(),
                space: None,
                outcome_version: None,
                opening: None,
                closing: Some(&pending),
            })
        };
        store
            .0
            .execute_batch(
                "CREATE TEMP TRIGGER refuse_close BEFORE INSERT ON removed_spaces
             BEGIN SELECT RAISE(ABORT,'removed space write failed'); END;",
            )
            .unwrap();
        assert!(store.save_applying(&before, &next, receipt()).is_err());
        assert!(store.settled(&id).unwrap().is_none());
        assert!(store.pending_close(&id).unwrap().is_none());
        store.0.execute_batch("DROP TRIGGER refuse_close;").unwrap();
        store.save_applying(&before, &next, receipt()).unwrap();
        pending.targets.pop();
        store.close_progress(&id, &pending).unwrap();
        drop(store);

        let (mut store, ws) = Store::open(&root).unwrap();
        assert_eq!(ws.spaces.len(), 1);
        assert_eq!(ws.spaces[0].id, "other");
        assert_eq!(store.settled(&id).unwrap(), Some(Err(UNSURE.into())));
        let mut record = store.pending_close(&id).unwrap().unwrap();
        assert_eq!(record.host_instance, "previous host");
        assert_eq!(record.targets.len(), 1);
        assert_eq!(record.targets[0].terminal, "kept");
        assert_eq!(record.targets[0].pid, 125);
        assert_eq!(record.targets[0].started, Some(42));
        record.targets.clear();
        store.close_progress(&id, &record).unwrap();
        assert_eq!(store.settled(&id).unwrap(), Some(Ok(())));
        assert!(store.pending_close(&id).unwrap().is_none());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn space_targets_survive_reopen_and_expire_with_their_request() {
        use fibo_core::model::{Edit, Space};

        let root = std::env::temp_dir().join(format!("kl-space-rq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let (mut store, before) = Store::open(&root).unwrap();
        let id = |n: &str| RequestId {
            client: "c".into(),
            id: n.into(),
        };
        let mut next = before.clone();
        let space = Space {
            id: "s1".into(),
            name: "Here".into(),
            cwd: "/tmp/here".into(),
        };
        next.edit(Edit::AddSpace(space.clone())).unwrap();
        let created = id("created");
        let receipt = || {
            Some(AppliedRequest {
                write: NamedWrite::new(&created, "create").unwrap(),
                space: Some(&space.id),
                outcome_version: None,
                opening: None,
                closing: None,
            })
        };
        store.0.execute_batch("CREATE TEMP TRIGGER refuse_space BEFORE INSERT ON spaces BEGIN SELECT RAISE(ABORT,'space write failed'); END;").unwrap();
        assert!(store.save_applying(&before, &next, receipt()).is_err());
        assert!(store.settled(&created).unwrap().is_none());
        assert!(store.addspace_target(&created).unwrap().is_none());
        store
            .0
            .execute_batch(
                "DROP TRIGGER refuse_space;
            CREATE TEMP TRIGGER refuse_intent BEFORE INSERT ON request_intents
            BEGIN SELECT RAISE(ABORT,'intent write failed'); END;",
            )
            .unwrap();
        assert!(store.save_applying(&before, &next, receipt()).is_err());
        assert!(store.settled(&created).unwrap().is_none());
        assert!(store.addspace_target(&created).unwrap().is_none());
        assert!(Store::open(&root).unwrap().1.spaces.is_empty());
        store
            .0
            .execute_batch("DROP TRIGGER refuse_intent;")
            .unwrap();
        store.save_applying(&before, &next, receipt()).unwrap();
        store
            .record_existing_space(NamedWrite::new(&id("matched"), "match").unwrap(), &space.id)
            .unwrap();
        drop(store);

        let (mut store, loaded) = Store::open(&root).unwrap();
        assert_eq!(loaded.spaces, [space]);
        for request in [id("created"), id("matched")] {
            assert_eq!(store.settled(&request).unwrap(), Some(Ok(())));
            assert_eq!(
                store.addspace_target(&request).unwrap().as_deref(),
                Some("s1")
            );
        }
        store.0.execute("UPDATE requests SET at=0", []).unwrap();
        store
            .started(NamedWrite::new(&id("other"), "new").unwrap())
            .unwrap();
        assert!(store.addspace_target(&id("created")).unwrap().is_none());
        assert!(store.addspace_target(&id("matched")).unwrap().is_none());
        // Collection also frees the request name for a genuinely new intent.
        let new = NamedWrite::new(&created, "new intent").unwrap();
        assert!(store.replay(new).unwrap().is_none());
        store.started(new).unwrap();
        store.finished(&created, None).unwrap();
        assert_eq!(store.replay(new).unwrap(), Some(Ok(())));
        assert!(store
            .replay(NamedWrite::new(&created, "create").unwrap())
            .is_err());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_retained_worktree_reason_survives_reopening_the_store() {
        let root = std::env::temp_dir().join(format!("kl-rq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let request = RequestId {
            client: "open:device:fixture".into(),
            id: "retained".into(),
        };
        let (mut store, _) = Store::open(&root).unwrap();
        store
            .started(NamedWrite::new(&request, "checkout").unwrap())
            .unwrap();
        let reason = "kept /repo-worktrees/demo, but could not launch";
        store.retain_worktree(&request, reason).unwrap();
        drop(store);

        let (store, _) = Store::open(&root).unwrap();
        let error = store.settled(&request).unwrap().unwrap().unwrap_err();
        assert_eq!(Store::retained_worktree_reason(&error), Some(reason));
        assert!(Store::retained_worktree_reason("write-free refusal").is_none());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn outcomes_are_kept_a_day_and_then_forgotten() {
        let root = std::env::temp_dir().join(format!("kl-rq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let (mut store, _) = Store::open(&root).unwrap();
        let id = |n: &str| RequestId {
            client: "c".into(),
            id: n.into(),
        };
        store
            .0
            .execute("INSERT INTO requests VALUES('c','old',0,NULL)", [])
            .unwrap();
        assert_eq!(store.settled(&id("old")).unwrap(), Some(Ok(())));
        store
            .record_result(NamedWrite::new(&id("new"), "edit").unwrap(), "不行")
            .unwrap();
        assert_eq!(store.settled(&id("old")).unwrap(), None);
        assert_eq!(store.settled(&id("new")).unwrap(), Some(Err("不行".into())));
        assert_eq!(store.settled(&id("other")).unwrap(), None);
        // Begun and never finished: unsure, so a resend does not act again.
        store
            .started(NamedWrite::new(&id("typing"), "text").unwrap())
            .unwrap();
        assert_eq!(
            store.settled(&id("typing")).unwrap(),
            Some(Err(UNSURE.into()))
        );
        store.finished(&id("typing"), None).unwrap();
        assert_eq!(store.settled(&id("typing")).unwrap(), Some(Ok(())));
        // Turned away before typing anything: no outcome, the resend acts.
        store
            .started(NamedWrite::new(&id("waiting"), "text").unwrap())
            .unwrap();
        store.forgotten(&id("waiting")).unwrap();
        assert_eq!(store.settled(&id("waiting")).unwrap(), None);
        drop(store); // Windows 不删还开着的文件.
        std::fs::remove_dir_all(root).unwrap();
    }
}
