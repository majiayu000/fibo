//! Phase-split batch commits for [`Index::update_many`] and [`Index::update`]:
//! Phase 1 reads files and parses JSONL without holding SQLite's `BEGIN IMMEDIATE` write lock;
//! Phase 2 applies all prepared state changes inside one tight `BEGIN IMMEDIATE ... COMMIT`.
use super::refresh_parent;
use crate::log_index::{err, write_cursor, Cursor, Entry, Held, Index};
use crate::recognition::Transcript;
use fibo_core::model::Agent;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(super) struct PreparedSubagents {
    pub(super) runtime: Agent,
    pub(super) key: String,
    pub(super) cli_id: String,
    pub(super) cwd: String,
    pub(super) updated: u64,
    pub(super) all: Vec<fibo_core::content::Subagent>,
}

pub(super) enum PreparedUpdate {
    Noop(Option<Transcript>),
    Delete {
        key: String,
    },
    TouchOnly {
        key: String,
        runtime: Agent,
        cursor: Cursor,
        stored: crate::content::Parser,
        subagents: Option<Vec<fibo_core::content::Subagent>>,
        touched: bool,
        in_db: bool,
        ahead: Option<Instant>,
        seeded: bool,
        defer: bool,
    },
    Write {
        key: String,
        runtime: Agent,
        cursor: Cursor,
        parser: crate::content::Parser,
        subagents: Option<Vec<fibo_core::content::Subagent>>,
        in_db: bool,
        ahead: Option<Instant>,
        replaced: bool,
        seeded: bool,
        refresh_initial_ask: bool,
        known: bool,
        defer: bool,
    },
}

impl PreparedUpdate {
    pub(super) fn needs_write(&self) -> bool {
        match self {
            Self::Noop(_) => false,
            Self::Delete { .. } | Self::Write { .. } => true,
            Self::TouchOnly {
                touched,
                in_db,
                ahead,
                ..
            } => *touched && *in_db && ahead.is_none(),
        }
    }
}

pub(super) enum PreparedItem {
    Subagents {
        meta: PathBuf,
        since: u64,
        sub: PreparedSubagents,
    },
    Update {
        path: PathBuf,
        runtime: Agent,
        since: u64,
        upd: Box<PreparedUpdate>,
    },
}

impl Index {
    /// Phase 1 for a subagent metadata path: reads subagents from disk and looks up the
    /// parent row read-only, without holding a SQLite write lock.
    pub(super) fn prepare_subagents(&self, meta: &Path) -> io::Result<Option<PreparedSubagents>> {
        use rusqlite::OptionalExtension;
        let Some(runtime) = self.runtime(meta) else {
            return Ok(None);
        };
        let Some(parent) = crate::agents::adapter(runtime).subagent_parent(meta) else {
            return Ok(None);
        };
        let Some(all) = crate::agents::adapter(runtime).subagents(&parent) else {
            return Ok(None);
        };
        let key = parent.to_string_lossy().into_owned();
        let row = self
            .db
            .prepare_cached(
                "SELECT cli_id,cwd,updated FROM log_files WHERE path=?1 AND cli_id IS NOT NULL",
            )
            .map_err(err)?
            .query_row([&key], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? as u64,
                ))
            })
            .optional()
            .map_err(err)?;
        let Some((cli_id, cwd, updated)) = row else {
            return Ok(None);
        };
        Ok(Some(PreparedSubagents {
            runtime,
            key,
            cli_id,
            cwd,
            updated,
            all,
        }))
    }

    /// Phase 2 for a prepared subagent metadata change (runs inside `BEGIN IMMEDIATE`).
    pub(super) fn apply_subagents(
        &mut self,
        held: &mut Held,
        sub: PreparedSubagents,
    ) -> io::Result<Option<Transcript>> {
        if let Some(e) = held.entries.get_mut(&sub.key) {
            e.subagents = Some(sub.all.clone());
            let before = e.parser.card.subagents.clone();
            e.parser.card.keep_subagents(sub.all);
            if e.parser.card.subagents == before {
                return Ok(None);
            }
            e.dirty.get_or_insert_with(Instant::now);
            held.writes.record(&sub.key);
        } else {
            let mut parser = match crate::content::load(&self.db, &sub.key) {
                Err(e) if crate::content::damaged(&e) => {
                    held.rebuild(&sub.key, &e);
                    return Ok(None);
                }
                parser => parser?,
            };
            let before = parser.card.subagents.clone();
            parser.card.keep_subagents(sub.all);
            if parser.card.subagents == before {
                return Ok(None);
            }
            crate::content::save(&self.db, &sub.key, &parser)?;
            self.counts.writes += 1;
            held.writes.record(&sub.key);
        }
        Ok(Some(Transcript {
            runtime: sub.runtime,
            cli_id: sub.cli_id,
            path: sub.key,
            cwd: sub.cwd,
            updated: sub.updated,
        }))
    }

    /// Phase 2 for a prepared transcript update (runs inside `BEGIN IMMEDIATE` whenever
    /// `prepared.needs_write()` is true, doing zero filesystem I/O).
    pub(super) fn apply_prepared(
        &mut self,
        held: &mut Held,
        prepared: PreparedUpdate,
    ) -> io::Result<Option<Transcript>> {
        match prepared {
            PreparedUpdate::Noop(found) => Ok(found),
            PreparedUpdate::Delete { key } => {
                self.delete_log(held, &key)?;
                Ok(None)
            }
            PreparedUpdate::TouchOnly {
                key,
                runtime,
                cursor,
                stored,
                subagents,
                touched,
                in_db,
                ahead,
                seeded,
                defer,
            } => {
                if touched && in_db && ahead.is_none() {
                    write_cursor(&self.db, &key, runtime, &cursor)?;
                    self.counts.writes += 1;
                    held.writes.record(&key);
                }
                let found = cursor.identity.as_ref().map(|(id, cwd)| Transcript {
                    runtime,
                    cli_id: id.clone(),
                    cwd: cwd.clone(),
                    path: key.clone(),
                    updated: cursor.updated,
                });
                if in_db && seeded && (defer || held.entries.contains_key(&key)) {
                    held.entries.insert(
                        key,
                        Entry {
                            runtime,
                            cursor,
                            parser: stored,
                            dirty: ahead,
                            subagents,
                            used: Instant::now(),
                        },
                    );
                }
                Ok(found)
            }
            PreparedUpdate::Write {
                key,
                runtime,
                cursor: c,
                mut parser,
                subagents,
                in_db,
                ahead,
                replaced,
                seeded,
                refresh_initial_ask,
                known,
                defer,
            } => {
                let links_children = crate::agents::adapter(runtime).links_children();
                // Both update paths already hold BEGIN IMMEDIATE for writes.
                // Any error here rolls back the whole batch in Index::finish.
                let tx = &self.db;
                // The parent reads the child's episode from its saved card in this
                // transaction. Only a new dialog needs to bypass deferred writes.
                let new_child_dialog = links_children
                    && !parser.card.parent.is_empty()
                    && parser.card.active_wait().is_some()
                    && parser.card.active_wait()
                        != held
                            .entries
                            .get(&key)
                            .and_then(|e| e.parser.card.active_wait());
                let now_written = !defer
                    || !in_db
                    || replaced
                    || new_child_dialog
                    || !seeded
                    || refresh_initial_ask
                    || (c.identity.is_some() && !known);
                if now_written {
                    write_cursor(tx, &key, runtime, &c)?;
                }
                if !seeded || replaced {
                    tx.execute("DELETE FROM session_records WHERE path=?1", [&key])
                        .map_err(err)?;
                    tx.execute("DELETE FROM log_backfill WHERE path=?1", [&key])
                        .map_err(err)?;
                    tx.execute(
                        "INSERT INTO log_generations VALUES(?1,?2) ON CONFLICT(path) DO UPDATE SET generation=excluded.generation",
                        rusqlite::params![key, uuid::Uuid::new_v4().to_string()],
                    )
                    .map_err(err)?;
                }
                let now = fibo_core::content::now();
                let live = |path: &str| fibo_core::content::Source {
                    path: path.into(),
                    offset: now,
                    ..Default::default()
                };
                let mut parent = None;
                if links_children {
                    if !parser.card.parent.is_empty() {
                        crate::content::link_child(tx, &key, &parser.card)?;
                        parent = Some(parser.card.parent.clone());
                    } else if let Some((id, _)) = &c.identity {
                        let kids = crate::content::children(tx, runtime, id, now, &parser)?;
                        parser.children(&kids, now, live(&key));
                    }
                }
                crate::content::save_records(tx, &key, &parser)?;
                if now_written {
                    crate::content::save_state(tx, &key, &parser)?;
                }
                let touched = if let Some(parent) = parent {
                    refresh_parent(tx, held, runtime, &parent, &key, false)?
                } else {
                    None
                };
                held.writes.record(&key);
                if replaced {
                    held.removed.push(key.clone());
                }
                self.touched.extend(touched.map(|p| p.publish(held)));
                self.counts.writes += 1;
                let found = c.identity.clone().map(|(cli_id, cwd)| Transcript {
                    runtime,
                    cli_id,
                    path: key.clone(),
                    cwd,
                    updated: c.updated,
                });
                // A direct read (e.g. on watch registration) can advance a
                // clean cached entry too. Readers prefer that entry over SQLite.
                if defer || held.entries.contains_key(&key) {
                    parser.records.clear();
                    parser.transitions.clear();
                    parser.rules = crate::content::RULES;
                    held.entries.insert(
                        key,
                        Entry {
                            runtime,
                            cursor: c,
                            parser,
                            dirty: if now_written {
                                None
                            } else {
                                Some(ahead.unwrap_or_else(Instant::now))
                            },
                            subagents,
                            used: Instant::now(),
                        },
                    );
                }
                Ok(found)
            }
        }
    }

    /// Deduplicates incoming watcher paths while preserving order for Phase 1 preparation,
    /// taking only brief read-lock snapshots per path so readers and concurrent writers on
    /// other paths never wait on disk I/O or lookbacks.
    pub(super) fn prepare_batch_unlocked(
        &mut self,
        paths: impl IntoIterator<Item = PathBuf>,
    ) -> io::Result<Vec<PreparedItem>> {
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for path in paths {
            if !seen.insert(path.clone()) {
                continue;
            }
            let since = self.read_held()?.writes.seq;
            if let Some(sub) = self.prepare_subagents(&path)? {
                items.push(PreparedItem::Subagents {
                    meta: path,
                    since,
                    sub,
                });
                continue;
            }
            if let Some(runtime) = self.runtime(&path) {
                if !crate::agents::adapter(runtime).is_transcript(&path) {
                    continue;
                }
                let key = path.to_string_lossy();
                let (since, entry) = self.read_held()?.snapshot(key.as_ref());
                if self.waits(&path)? {
                    continue;
                }
                let read = self.prepare_update_from(entry, runtime, &path, true, true);
                let Some(upd) = self.or_set_aside(&path, read)? else {
                    continue;
                };
                items.push(PreparedItem::Update {
                    path,
                    runtime,
                    since,
                    upd: Box::new(upd),
                });
            }
        }
        Ok(items)
    }
}

#[cfg(test)]
mod tests {
    use crate::store::Store;
    use rusqlite::Connection;
    use std::time::Duration;

    #[test]
    fn concurrent_immediate_writers_wait_for_busy_timeout_instead_of_failing_on_upgrade() {
        let root = std::env::temp_dir().join(format!("fibo-tx-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let (mut store, mut workspace) = Store::open(&root).unwrap();
        let blocker = Connection::open(root.join("workbench.sqlite")).unwrap();
        blocker.execute_batch("BEGIN IMMEDIATE;").unwrap();

        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            blocker.execute_batch("COMMIT;").unwrap();
        });

        let before = workspace.clone();
        workspace.revision += 1;
        store
            .save(&before, &workspace)
            .expect("BEGIN IMMEDIATE must honor busy_timeout instead of failing with SQLITE_BUSY");
        release.join().unwrap();
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn session_content_deduplicates_card_and_reads_legacy_rows() {
        let root = std::env::temp_dir().join(format!("fibo-dedup-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let (store, _) = Store::open(&root).unwrap();
        let db = store.startup_connection();
        let mut parser = crate::content::Parser::default();
        parser.card.title = "deduped title".into();
        parser.card.updated = 12345;
        crate::content::save_state(db, "/tmp/a.jsonl", &parser).unwrap();

        let (projection, raw_parser): (String, String) = db
            .query_row(
                "SELECT projection, parser FROM session_content WHERE path='/tmp/a.jsonl'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(projection.contains("deduped title"));
        assert!(
            !raw_parser.contains("\"card\""),
            "new rows must not duplicate card inside parser column: {raw_parser}"
        );
        let reloaded = crate::content::load(db, "/tmp/a.jsonl").unwrap();
        assert_eq!(reloaded.card.title, "deduped title");
        assert_eq!(reloaded.card.updated, 12345);

        // Legacy row that stored card inside parser still loads cleanly.
        let legacy_parser = serde_json::to_string(&parser).unwrap();
        db.execute(
            "INSERT INTO session_content VALUES('/tmp/legacy.jsonl','deduped title','Unknown',12345,?1,?2)",
            rusqlite::params![projection, legacy_parser],
        )
        .unwrap();
        let legacy = crate::content::load(db, "/tmp/legacy.jsonl").unwrap();
        assert_eq!(legacy.card.title, "deduped title");

        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}
