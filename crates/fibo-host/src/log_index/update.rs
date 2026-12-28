//! The write path: reading a log's new lines into its card and flushing them.
#[path = "update/batch.rs"]
mod batch;
#[path = "update/initial_tail.rs"]
mod initial_tail;

use batch::{PreparedItem, PreparedUpdate};
use fibo_core::content::Source;
use rusqlite::{Transaction, TransactionBehavior};

use super::{
    deletion::{indexed_inode, regular_file},
    *,
};

impl Index {
    pub fn hook(
        &self,
        runtime: Agent,
        cli_id: &str,
        path: &str,
        event: &str,
        facts: &fibo_core::protocol::HookFacts,
    ) -> io::Result<()> {
        self.amend(runtime, cli_id, path, |parser, at, source| {
            parser.hook(event, facts, at, source);
            Ok(true)
        })
        .map(|_| ())
    }
    /// The user's input answered what the session waits on (`Content::answer`).
    pub fn answered(
        &self,
        runtime: Agent,
        cli_id: &str,
        path: &str,
        seen: &fibo_core::content::Content,
        at: u64,
    ) -> io::Result<bool> {
        self.amend(runtime, cli_id, path, |parser, _, _| {
            if !parser.card.same_unanswered_wait(seen) {
                return Ok(false);
            }
            parser.card.answer(at);
            Ok(true)
        })
    }
    /// One poll of a waiting session. `status` is the CLI's answer, if it gave one; either
    /// way a subagent's dialog ends here once `children` no longer reports it. Returns
    /// whether the card may have changed.
    pub fn official(
        &self,
        runtime: Agent,
        cli_id: &str,
        path: &str,
        status: Option<&crate::content::Official>,
    ) -> io::Result<bool> {
        if status.is_none() && !self.waits_on_child(path)? {
            return Ok(false);
        }
        self.amend(runtime, cli_id, path, |parser, at, source| {
            if parser.waits_on_child() {
                let kids = crate::content::children(&self.db, runtime, cli_id, at, parser)?;
                parser.recheck_children(&kids, status, at, source.clone());
            }
            if let Some(status) = status {
                parser.official(status, at, source);
            }
            Ok(true)
        })?;
        Ok(true)
    }
    fn waits_on_child(&self, path: &str) -> io::Result<bool> {
        let held = self.read_held()?;
        Ok(match held.entries.get(path) {
            Some(e) => e.parser.waits_on_child(),
            None => match crate::content::load(&self.db, path) {
                Err(e) if crate::content::damaged(&e) => false,
                parser => parser?.waits_on_child(),
            },
        })
    }
    /// Applies a live signal that has no transcript offset; its source is the arrival time.
    fn amend(
        &self,
        runtime: Agent,
        cli_id: &str,
        path: &str,
        apply: impl FnOnce(
            &mut crate::content::Parser,
            u64,
            fibo_core::content::Source,
        ) -> io::Result<bool>,
    ) -> io::Result<bool> {
        let mut held = self.write_held()?;
        let source = fibo_core::content::Source {
            path: path.into(),
            offset: std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(err)?
                .as_nanos() as u64,
            ..Default::default()
        };
        // A log being read: its entry takes the signal and is written with its cursor.
        if let Some(e) = held.entries.get_mut(path) {
            if e.runtime != runtime
                || e.cursor
                    .identity
                    .as_ref()
                    .is_none_or(|(id, _)| id != cli_id)
            {
                return Ok(false);
            }
            if !apply(&mut e.parser, fibo_core::content::now(), source)? {
                return Ok(false);
            }
            let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)
                .map_err(err)?;
            let written = write_cursor(&tx, path, e.runtime, &e.cursor)
                .and_then(|()| crate::content::save(&tx, path, &e.parser))
                .and_then(|()| tx.commit().map_err(err));
            e.parser.records.clear();
            e.parser.transitions.clear();
            e.dirty = None;
            if written.is_err() {
                held.entries.remove(path);
            }
            held.writes.record(path);
            return written.map(|_| true);
        }
        if indexed_inode(&self.db, runtime, cli_id, path)?.is_none() {
            return Ok(false);
        }
        let mut parser = match crate::content::load(&self.db, path) {
            // Saved over an empty card, the signal would pass for the whole conversation.
            Err(e) if crate::content::damaged(&e) => {
                held.rebuild(path, &e);
                return Ok(false);
            }
            parser => parser?,
        };
        if !apply(&mut parser, fibo_core::content::now(), source)? {
            return Ok(false);
        }
        let tx =
            Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate).map_err(err)?;
        crate::content::save(&tx, path, &parser)?;
        tx.commit().map_err(err)?;
        held.writes.record(path);
        drop(held);
        Ok(true)
    }
    /// Read [offset, captured size) only; a bounded partial line survives restart.
    /// First import reads a 16 KiB identity header and at most 128 KiB of recent content.
    /// Phase 1 runs completely outside `gate` and any SQLite write lock so concurrent
    /// readers and writers on other logs are never blocked by disk I/O or lookbacks.
    pub fn update(
        &mut self,
        runtime: Agent,
        path: &Path,
        historical: bool,
    ) -> io::Result<Option<Transcript>> {
        if !crate::agents::adapter(runtime).is_transcript(path) {
            return Ok(None);
        }
        let key = path.to_string_lossy().into_owned();
        // Phase 1 (off-lock): clone any held entry under a brief read lock, then perform
        // all disk reads, hashing, lookback and parsing without holding `gate`.
        let (since, entry) = self.read_held()?.snapshot(&key);
        let mut prepared = self.prepare_update_from(entry, runtime, path, historical, false)?;
        // Unchanged, non-deferred files need neither a SQLite write nor a write lock.
        if !self.read_held()?.writes.changed_since(&key, since) {
            match prepared {
                PreparedUpdate::Noop(found) => return Ok(found),
                PreparedUpdate::TouchOnly {
                    touched: false,
                    ahead: None,
                    defer: false,
                    cursor,
                    key,
                    runtime,
                    ..
                } => {
                    return Ok(cursor.identity.map(|(id, cwd)| Transcript {
                        runtime,
                        cli_id: id,
                        cwd,
                        path: key,
                        updated: cursor.updated,
                    }));
                }
                _ => (),
            }
        }
        // Phase 2 (short write lock): verify no concurrent write touched `key`, else
        // re-prepare against the current state before committing.
        let gate = self.gate.clone();
        let mut held = gate
            .write()
            .map_err(|_| io::Error::other("log cursor lock poisoned"))?;
        if held.writes.changed_since(&key, since) {
            let fresh = held.entries.get(&key).cloned();
            prepared = self.prepare_update_from(fresh, runtime, path, historical, false)?;
        }
        if prepared.needs_write() {
            self.db.execute_batch("BEGIN IMMEDIATE").map_err(err)?;
            let result = self.apply_prepared(&mut held, prepared);
            self.finish(&mut held, result)
        } else {
            let result = self.apply_prepared(&mut held, prepared);
            if result.is_err() {
                held.reset();
            }
            result
        }
    }
    /// Writes every entry that is ahead of the database, then the checkpoint it held back.
    pub fn flush(&mut self) -> io::Result<()> {
        let gate = self.gate.clone();
        let mut held = gate
            .write()
            .map_err(|_| io::Error::other("log cursor lock poisoned"))?;
        self.db.execute_batch("BEGIN IMMEDIATE").map_err(err)?;
        let result = self.flush_unlocked(&mut held);
        self.finish(&mut held, result)
    }
    /// How long until an unflushed entry or a log set aside is due; `None` when nothing
    /// waits, so an idle subscriber keeps blocking on events alone.
    pub fn flush_due(&self) -> Option<Duration> {
        let held = self.gate.read().ok()?;
        let flush = (held.oldest_dirty()).map(|at| FLUSH_AFTER.saturating_sub(at.elapsed()));
        flush.into_iter().chain(held.retry_in()).min()
    }
    fn flush_unlocked(&mut self, held: &mut Held) -> io::Result<()> {
        let mut flushed = Vec::new();
        for (key, e) in held.entries.iter_mut() {
            if e.dirty.take().is_some() {
                write_cursor(&self.db, key, e.runtime, &e.cursor)?;
                crate::content::save_state(&self.db, key, &e.parser)?;
                self.counts.writes += 1;
                flushed.push(key.clone());
            }
        }
        for key in flushed {
            held.writes.record(&key);
        }
        if let Some(event) = held.pending_event.take() {
            self.checkpoint(event)?;
        }
        held.trim();
        Ok(())
    }
    /// Commits a batch, or rolls it back and forgets what memory held beyond the
    /// database: the subscriber restarts from the checkpoint and reads it again.
    fn finish<T>(&mut self, held: &mut Held, result: io::Result<T>) -> io::Result<T> {
        let result = result.and_then(|v| self.db.execute_batch("COMMIT").map_err(err).map(|()| v));
        if result.is_err() {
            let _ = self.db.execute_batch("ROLLBACK");
            held.reset();
        }
        result
    }
    /// Coalesced native notifications share one durable commit, with no timer or durability loss.
    /// Phase 1 reads and parses all changed logs outside both `Index::gate` and any SQLite
    /// write lock; Phase 2 briefly holds `gate.write()` and applies the prepared writes in one
    /// tight `BEGIN IMMEDIATE ... COMMIT`, re-preparing any single path that raced with a
    /// concurrent writer.
    pub fn update_many(
        &mut self,
        paths: impl IntoIterator<Item = PathBuf>,
        event: u64,
    ) -> io::Result<Vec<Transcript>> {
        let prepared = self.prepare_batch_unlocked(paths)?;
        let gate = self.gate.clone();
        let mut held = gate
            .write()
            .map_err(|_| io::Error::other("log cursor lock poisoned"))?;
        let previous_removals = held.removed.len();
        self.db.execute_batch("BEGIN IMMEDIATE").map_err(err)?;
        let result = (|| {
            let mut found = vec![];
            for item in prepared {
                let transcript = match item {
                    PreparedItem::Subagents { meta, since, sub } => {
                        let sub = if held.writes.changed_since(&sub.key, since) {
                            self.prepare_subagents(&meta)?
                        } else {
                            Some(sub)
                        };
                        match sub {
                            Some(sub) => self.apply_subagents(&mut held, sub)?,
                            None => None,
                        }
                    }
                    PreparedItem::Update {
                        path,
                        runtime,
                        since,
                        upd,
                    } => {
                        let key = path.to_string_lossy();
                        let upd = if held.writes.changed_since(key.as_ref(), since) {
                            let fresh = held.entries.get(key.as_ref()).cloned();
                            let read = self.prepare_update_from(fresh, runtime, &path, true, true);
                            match held.or_set_aside(&path, read)? {
                                Some(upd) => upd,
                                None => continue,
                            }
                        } else {
                            *upd
                        };
                        self.apply_prepared(&mut held, upd)?
                    }
                };
                if let Some(t) = transcript {
                    if !found.iter().any(|f: &Transcript| f.path == t.path) {
                        found.push(t);
                    }
                }
            }
            held.pending_event = held.pending_event.max(Some(event));
            if held
                .oldest_dirty()
                .is_none_or(|t| t.elapsed() >= FLUSH_AFTER)
            {
                self.flush_unlocked(&mut held)?;
            }
            // A subagent's log moved its parent's card; the parent is refreshed with it.
            for t in std::mem::take(&mut self.touched) {
                if !found.iter().any(|f: &Transcript| f.path == t.path) {
                    found.push(t);
                }
            }
            Ok(found)
        })();
        let result = self.finish(&mut held, result);
        if result.is_err() {
            held.removed.truncate(previous_removals);
        }
        result
    }
    /// Phase 1 of updating a transcript: reads existing state read-only and performs all
    /// filesystem I/O and parsing without holding `gate` or a SQLite write lock.
    /// `defer`: a log that keeps moving stays ahead of the database in `held` for up to
    /// `FLUSH_AFTER`; its first read, a replacement and a newly known identity are
    /// written at once, since walks and `cached` read them from the database.
    fn prepare_update_from(
        &mut self,
        entry: Option<Entry>,
        runtime: Agent,
        path: &Path,
        historical: bool,
        defer: bool,
    ) -> io::Result<PreparedUpdate> {
        let adapter = crate::agents::adapter(runtime);
        if !adapter.is_transcript(path) {
            return Ok(PreparedUpdate::Noop(None));
        }
        let key = path.to_string_lossy().into_owned();
        // Confirm that the log root is available before interpreting an absent file.
        let Some(meta) = regular_file(path)? else {
            if self.can_confirm_absence(path) {
                return Ok(PreparedUpdate::Delete { key });
            }
            return Ok(PreparedUpdate::Noop(None));
        };
        // The entry, when this log is held, is newer than the database.
        let ahead = entry.as_ref().and_then(|e| e.dirty);
        let (mut cursor, stored, mut subagents) = match entry {
            Some(e) => (Some(e.cursor), Some(e.parser), e.subagents),
            None => (None, None, None),
        };
        let in_db = ahead.is_some()
            || cursor.is_some()
            || {
                cursor = self.db.prepare_cached("SELECT dev,inode,offset,pending,discard,cli_id,cwd,updated,nanos,seen,digest FROM log_files LEFT JOIN log_mtime USING(path) LEFT JOIN log_digest USING(path) WHERE path=?1").map_err(err)?.query_row([&key],|r| {
            let id: Option<String> = r.get(5)?; let cwd: Option<String> = r.get(6)?;
            Ok(Cursor { dev:r.get::<_,i64>(0)? as u64,inode:r.get::<_,i64>(1)? as u64,offset:r.get::<_,i64>(2)? as u64,pending:r.get(3)?,discard:r.get(4)?,identity:id.zip(cwd),updated:r.get::<_,i64>(7)? as u64, modified_nanos:r.get(8)?, seen:r.get::<_,Option<i64>>(9)?.map(|s| s as u64), digest:r.get(10)?, elide: Elide::default() })
        }).optional().map_err(err)?;
                cursor.is_some()
            };
        let id = fibo_platform::fs::file_id(path, &meta)?;
        // Checked before anything is written: this log's row could not hold them.
        for part in [id.device, id.inode] {
            i64::try_from(part).map_err(err)?;
        }
        let modified = meta.modified()?.duration_since(UNIX_EPOCH).map_err(err)?;
        let updated = modified.as_secs();
        let modified_nanos = modified.subsec_nanos();
        // The saved state is read once: whether it is current decides both the early return
        // and whether reading continues from it. A held entry was saved under these rules.
        let mut damaged = false;
        let mut stored = match stored {
            Some(p) => p,
            None => match crate::content::load(&self.db, &key) {
                Err(e) if crate::content::damaged(&e) => {
                    log::warn!("库里这段对话的卡片坏了，从日志重算 {key}：{e}");
                    damaged = true;
                    crate::content::Parser::default()
                }
                parser => parser?,
            },
        };
        // Rules 21 only recover a question missing from the saved projection. The
        // previously indexed message rows, generation and file cursor are still valid.
        let refresh_initial_ask = (stored.rules, crate::content::RULES) == (20, 21);
        let seeded = stored.rules == crate::content::RULES || refresh_initial_ask;
        // A damaged row is read back whole however old its log is: nothing else would.
        let recent = damaged || self.recent(updated);
        let refresh_recent = (!seeded || refresh_initial_ask) && recent;
        let known = cursor.as_ref().is_some_and(|c| c.identity.is_some());
        // At the same length, a changed modification time cannot be an append: it is a
        // rewrite, unless every byte is what was read (`touch`).
        let (mut replaced, mut touched, mut rewritten) = (false, false, false);
        let mut idle = None;
        if let Some(c) = &mut cursor {
            let same = c.dev == id.device && c.inode == id.inode;
            let moved = meta.len() == c.offset
                && (c.seen.unwrap_or(c.updated) != updated
                    || c.modified_nanos.is_some_and(|old| old != modified_nanos));
            touched = same && moved && touch::only_touched(path, c, &mut self.counts)?;
            rewritten = same && moved && !touched;
            if rewritten && c.digest.is_none() && stored.card.signal == "官方状态" {
                let owner = c.identity.take();
                idle = owner.map(|id| (id, std::mem::take(&mut stored.card)));
            }
            if touched {
                c.seen = Some(updated);
                c.modified_nanos = Some(modified_nanos);
                c.updated = touch::activity(c.updated, stored.card.updated);
            }
            if !same || meta.len() < c.offset || rewritten {
                cursor = None;
                replaced = true;
            } else if c.offset == meta.len() && !refresh_recent {
                return Ok(PreparedUpdate::TouchOnly {
                    key,
                    runtime,
                    cursor: cursor.unwrap_or_default(),
                    stored,
                    subagents,
                    touched,
                    in_db,
                    ahead,
                    seeded,
                    defer,
                });
            }
        }
        let fresh = cursor.is_none();
        let mut c = cursor.unwrap_or_default();
        c.elide = Elide::over(&c.pending);
        #[cfg(test)]
        if let Some(hook) = &self.on_phase1_read {
            hook(path);
        }
        self.counts.opens += 1;
        let mut file = File::open(path)?;
        if fibo_platform::fs::open_file_id(&file)? != id {
            return Err(io::Error::other(
                "log rotated while opening; cursor not advanced",
            ));
        }
        let (mut parser, previous) = if fresh || !seeded {
            (Default::default(), (!fresh).then_some(stored.card))
        } else {
            (stored, None)
        };
        parser.file_mtime = Some((key.clone(), Some(updated)));
        if let Some((_, cwd)) = &c.identity {
            parser.observe_cwd(cwd);
        }
        if !parser.card.interactive && parser.card.hidden_reason.is_empty() {
            adapter.observe_file(&mut parser, path);
        }
        let seed = (fresh && historical) || (!seeded && !fresh);
        // Where a first read of a recent log's body began, when it skipped earlier records.
        let mut tail_from = None;
        if seed {
            // Identity requires only the header, even when old bodies are deliberately skipped.
            file.seek(SeekFrom::Start(0))?;
            // Recent files get one cached prefix search: 64 KiB steps, at most 384 KiB.
            // Real Codex developer/environment records often push the first user past 128 KiB.
            // Old files retain the cheap identity-only 16 KiB read.
            let budget = meta.len().min(if recent { 384 * 1024 } else { 16 * 1024 });
            // Where the body read below begins: a line of the prefix before it is read only here.
            let body_from = if recent {
                meta.len().saturating_sub(128 * 1024)
            } else {
                meta.len()
            };
            let mut head = Vec::new();
            let mut parsed = 0usize;
            while (head.len() as u64) < budget {
                let end = budget.min(head.len() as u64 + if recent { 64 * 1024 } else { 16 * 1024 })
                    as usize;
                let old = head.len();
                head.resize(end, 0);
                file.read_exact(&mut head[old..])?;
                self.counts.bytes += (end - old) as u64;
                for line in head[parsed..].split_inclusive(|b| *b == b'\n') {
                    parser.observe_header(runtime, line);
                    if c.identity.is_none() {
                        c.identity = crate::agents::identity(runtime, path, line);
                        if let Some((_, cwd)) = &c.identity {
                            parser.observe_cwd(cwd);
                        }
                    }
                    if line.last() != Some(&b'\n') {
                        break;
                    }
                    if recent && !parser.card.first_ask_known {
                        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) {
                            let source = fibo_core::content::Source {
                                path: key.clone(),
                                inode: id.inode,
                                offset: parsed as u64,
                            };
                            if adapter.is_user(&v) {
                                parser.add(runtime, line, source);
                            } else if (parsed as u64) < body_from {
                                keep_turn_start(&mut parser, runtime, &v, source);
                            }
                        }
                    }
                    parsed += line.len();
                }
                if parser.card.first_ask_known || !parser.card.hidden_reason.is_empty() || !recent {
                    break;
                }
            }
            c.offset = body_from;
            tail_from = (recent && c.offset > 0).then_some(c.offset);
            // The prefix is original intent, never proof of the current turn.
            parser.card.turn = fibo_core::content::Turn::Unknown;
            parser.card.turn_started = 0;
            parser.card.turn_start_source = None;
            parser.card.turn_key.clear();
            parser.turn_id.clear();
            c.pending.clear();
            c.elide = Elide::default();
            c.discard = c.offset > 0;
            parser.card.partial_history = c.offset > 0;
            parser.card.from_offset = c.offset;
            // One preceding byte lets a tail beginning exactly on a line boundary remain usable.
            if c.offset > 0 {
                file.seek(SeekFrom::Start(c.offset - 1))?;
                let mut b = [0];
                file.read_exact(&mut b)?;
                self.counts.bytes += 1;
                c.discard = b[0] != b'\n';
            }
        }
        file.seek(SeekFrom::Start(c.offset))?;
        let mut digest = touch::begin(c.offset, c.digest.take().filter(|_| !seed));
        let end = meta.len();
        let mut buffer = [0u8; 16 * 1024];
        let mut line_offset = c.offset.saturating_sub(c.pending.len() as u64);
        while c.offset < end {
            let want = ((end - c.offset) as usize).min(buffer.len());
            let n = file.read(&mut buffer[..want])?;
            if n == 0 {
                break;
            }
            self.counts.bytes += n as u64;
            touch::add(&mut digest, &buffer[..n]);
            for byte in &buffer[..n] {
                c.offset += 1;
                if *byte == b'\n' {
                    if !c.discard {
                        if c.identity.is_none() {
                            c.identity = crate::agents::identity(runtime, path, &c.pending);
                            if let Some((_, cwd)) = &c.identity {
                                parser.observe_cwd(cwd);
                            }
                        }
                        parser.add(
                            runtime,
                            &c.pending,
                            fibo_core::content::Source {
                                path: key.clone(),
                                inode: id.inode,
                                offset: line_offset,
                            },
                        );
                    } else {
                        parser.card.partial_history = true;
                    }
                    c.pending.clear();
                    c.elide = Elide::default();
                    c.discard = false;
                    line_offset = c.offset;
                } else if !c.discard {
                    if c.pending.len() == 256 * 1024 {
                        c.pending.clear();
                        c.discard = true;
                        parser.card.unknown_records += 1;
                    } else if c.elide.keep(*byte) {
                        c.pending.push(*byte);
                    }
                }
            }
        }
        let refresh_initial_ask = refresh_initial_ask && !fresh;
        if let Some(offset) = tail_from.or_else(|| {
            (refresh_initial_ask && parser.card.from_offset > 0).then_some(parser.card.from_offset)
        }) {
            let source = Source {
                path: key.clone(),
                inode: id.inode,
                offset,
            };
            self.recover_before_tail(runtime, &mut file, source, c.offset, &mut parser)?;
            // Only the same question at the same place in the same file can
            // tie a prefix or hook key to the recovered start. A later start
            // without a question yet still belongs to a different turn.
            let card = &mut parser.card;
            if let (Some(previous), Some(ask), Some(start)) =
                (&previous, card.asks.last(), &card.turn_start_source)
            {
                if previous.asks.last() == Some(ask)
                    && start.offset < card.from_offset
                    && start.offset <= ask.source.offset
                {
                    card.turn_key_before_recovery = if previous.turn_key == card.turn_key {
                        previous.turn_key_before_recovery.clone()
                    } else {
                        previous.turn_key.clone()
                    };
                }
            }
        }
        if let Some(previous) = &previous {
            initial_tail::keep_hook_background(previous, &mut parser.card);
        }
        if recent {
            if let Some(q) = c
                .identity
                .as_ref()
                .and_then(|(id, _)| adapter.account(path, id))
            {
                if parser.card.quota.as_ref().is_none_or(|old| q.at >= old.at) {
                    parser.card.quota = Some(q);
                }
            }
        }
        if replaced {
            subagents = None;
        }
        if subagents.is_none() {
            subagents = adapter.subagents(path);
        }
        if let Some(all) = &subagents {
            parser.card.keep_subagents(all.clone());
        }
        c.dev = id.device;
        c.inode = id.inode;
        // Nothing was appended: the conversation moved when its records say it did.
        let at = if touched { c.updated } else { updated };
        c.updated = if touched || rewritten {
            touch::activity(at, parser.card.updated)
        } else {
            at
        };
        if let Some((_, old)) = idle.filter(|(id, _)| c.identity.as_ref() == Some(id)) {
            initial_tail::keep_idle(&old, &mut parser);
        }
        c.seen = Some(updated);
        c.modified_nanos = Some(modified_nanos);
        c.digest = digest.map(|d| d as i64);
        Ok(PreparedUpdate::Write {
            key,
            runtime,
            cursor: c,
            parser,
            subagents,
            in_db,
            ahead,
            replaced,
            seeded,
            refresh_initial_ask,
            known,
            defer,
        })
    }
}

/// Keeps when a turn began from a line of a first read's prefix that the body read skips,
/// without moving the card: the prefix is intent, not the current turn. Shared-daemon Codex
/// starts the turn at Enter and logs the prompt seconds later, so a screen's Enter press is
/// matched to that start (`Index::turn_began`). Codex 0.172 writes over 200 KiB of tools and
/// instructions between the two (0.169: about 90 KiB); a log first read once that is
/// written lost the start to the 128 KiB tail, and its first prompt never bound by Enter
/// (v0.1.4 RC1, 6 of 7 `fibo run codex`).
fn keep_turn_start(
    parser: &mut crate::content::Parser,
    runtime: Agent,
    v: &serde_json::Value,
    source: fibo_core::content::Source,
) {
    let mut probe = crate::content::Parser {
        file_mtime: parser.file_mtime.clone(),
        ..Default::default()
    };
    let at = crate::content::seconds(&v["timestamp"]);
    crate::agents::adapter(runtime).add(&mut probe, v, at, &source);
    parser
        .records
        .extend((probe.records.into_iter()).filter(|r| r.kind == "turn" && r.text == "Running"));
}

pub(super) struct ParentRefresh {
    transcript: Transcript,
    parser: Option<crate::content::Parser>,
}

impl ParentRefresh {
    pub(super) fn publish(self, held: &mut Held) -> Transcript {
        if let (Some(parser), Some(e)) = (self.parser, held.entries.get_mut(&self.transcript.path))
        {
            e.parser = parser;
            e.dirty = None;
            held.writes.record(&self.transcript.path);
        }
        self.transcript
    }
}

/// Rebuild the one parent projection affected by a child log change.
pub(super) fn refresh_parent(
    db: &Connection,
    held: &mut Held,
    runtime: Agent,
    parent: &str,
    child_path: &str,
    persist: bool,
) -> io::Result<Option<ParentRefresh>> {
    let row = db
        .prepare_cached(
            "SELECT cli_id,path,cwd,updated FROM log_files WHERE runtime=?2 AND cli_id=?1 LIMIT 1",
        )
        .map_err(err)?
        .query_row([parent, runtime.executable()], |r| {
            Ok(Transcript {
                runtime,
                cli_id: r.get(0)?,
                path: r.get(1)?,
                cwd: r.get(2)?,
                updated: r.get::<_, i64>(3)? as u64,
            })
        })
        .optional()
        .map_err(err)?;
    let Some(t) = row.filter(|t| t.path != child_path) else {
        return Ok(None);
    };
    let now = fibo_core::content::now();
    let source = fibo_core::content::Source {
        path: t.path.clone(),
        offset: now,
        ..Default::default()
    };
    let mut record_write = false;
    let parser = if let Some(e) = held.entries.get_mut(&t.path) {
        let kids = crate::content::children(db, runtime, parent, now, &e.parser)?;
        if persist {
            let mut updated = e.parser.clone();
            updated.children(&kids, now, source);
            write_cursor(db, &t.path, e.runtime, &e.cursor)?;
            crate::content::save_state(db, &t.path, &updated)?;
            Some(updated)
        } else {
            e.parser.children(&kids, now, source);
            e.dirty.get_or_insert_with(std::time::Instant::now);
            record_write = true;
            None
        }
    } else {
        let mut owner = match crate::content::load(db, &t.path) {
            // The child's log is fine: its write goes on, and the parent is read again.
            Err(e) if crate::content::damaged(&e) => {
                held.rebuild(&t.path, &e);
                return Ok(None);
            }
            owner => owner?,
        };
        let kids = crate::content::children(db, runtime, parent, now, &owner)?;
        owner.children(&kids, now, source);
        crate::content::save(db, &t.path, &owner)?;
        record_write = true;
        None
    };
    if record_write {
        held.writes.record(&t.path);
    }
    Ok(Some(ParentRefresh {
        transcript: t,
        parser,
    }))
}
