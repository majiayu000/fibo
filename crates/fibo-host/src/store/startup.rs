//! Open, validate and stage the workspace before the host starts serving.
use super::{
    db_error, keep_awake, outcome_turns, requests, scheduled, settled_pins, starts, task_steps,
    Store, SCHEMA_VERSION,
};
use fibo_core::model::{ProcessState, Workspace};
use rusqlite::{Connection, OpenFlags};
use std::{collections::HashSet, io, path::Path};

impl Store {
    #[cfg(test)]
    pub fn open(root: &Path) -> io::Result<(Self, Workspace)> {
        Self::open_keeping(root, &Default::default())
    }
    #[cfg(test)]
    pub fn open_keeping(root: &Path, kept: &HashSet<String>) -> io::Result<(Self, Workspace)> {
        let store = Self::begin_startup(root)?;
        crate::log_index::Index::create_schema(store.startup_connection())?;
        let workspace = store.prepare_keeping_at(kept, None)?;
        store.finish_startup()?;
        Ok((store, workspace))
    }
    /// Read an existing workspace for handoff preflight without changing its database.
    pub fn open_existing_for_handoff(
        root: &Path,
        kept: &HashSet<String>,
    ) -> io::Result<(Self, Workspace)> {
        let db = Connection::open_with_flags(
            root.join("workbench.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(db_error)?;
        Self::read_existing(root, db, kept)
    }
    pub(super) fn read_existing(
        root: &Path,
        db: Connection,
        kept: &HashSet<String>,
    ) -> io::Result<(Self, Workspace)> {
        db.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(db_error)?;
        let store = Self(db);
        let read = store.0.unchecked_transaction().map_err(db_error)?;
        supported_version(&read)?;
        check_legacy_layout(root, &read)?;
        check_tab_layout(root, &read)?;
        let workspace = store.load(kept, Some(retention_cutoff()?), true)?;
        read.commit().map_err(db_error)?;
        Ok((store, workspace))
    }

    /// Stage schema and workspace startup changes together. Closing this connection
    /// before `finish_startup` rolls them back, including a failed host handoff.
    pub fn begin_startup(root: &Path) -> io::Result<Self> {
        let db = Connection::open(root.join("workbench.sqlite")).map_err(db_error)?;
        db.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(db_error)?;
        let version = supported_version(&db)?;
        check_legacy_layout(root, &db)?;
        // Before the first page is allocated, incremental vacuum needs no
        // rewrite. Leave populated databases to the existing background pass.
        if version == 0
            && db
                .pragma_query_value(None, "page_count", |row| row.get::<_, i64>(0))
                .map_err(db_error)?
                == 0
        {
            db.execute_batch("PRAGMA auto_vacuum=INCREMENTAL;")
                .map_err(db_error)?;
        }
        // WAL + NORMAL (docs/plan.md, stage 3): a crashed process loses nothing; only power loss
        // or an OS crash can drop the last few commits. Layout, tasks and outcomes can take that,
        // and commits under the host lock no longer fsync every time.
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
            BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS meta (id INTEGER PRIMARY KEY CHECK(id=1), revision INTEGER NOT NULL);
            INSERT OR IGNORE INTO meta VALUES(1,0);
            CREATE TABLE IF NOT EXISTS app_settings (id INTEGER PRIMARY KEY CHECK(id=1), notifications INTEGER NOT NULL, stale_days INTEGER NOT NULL, away_minutes INTEGER NOT NULL, default_agent TEXT NOT NULL);
            INSERT OR IGNORE INTO app_settings VALUES(1,0,3,30,'Codex');
            CREATE TABLE IF NOT EXISTS app_sound (id INTEGER PRIMARY KEY CHECK(id=1), sound INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS notification_receipts (session_id TEXT PRIMARY KEY, fact_key TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS client_state (id INTEGER PRIMARY KEY CHECK(id=1), last_left INTEGER NOT NULL);
            INSERT OR IGNORE INTO client_state VALUES(1,0);
            CREATE TABLE IF NOT EXISTS spaces (id TEXT PRIMARY KEY, name TEXT NOT NULL, cwd TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS tasks (id TEXT PRIMARY KEY, space_id TEXT NOT NULL REFERENCES spaces(id), title TEXT NOT NULL, description TEXT NOT NULL, runtime TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS outcome_history (sequence INTEGER PRIMARY KEY, session_id TEXT NOT NULL, before_json TEXT NOT NULL, after_json TEXT NOT NULL, at INTEGER NOT NULL, reason TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS task_outcomes (task_id TEXT PRIMARY KEY REFERENCES tasks(id), outcome TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS task_logs (task_id TEXT PRIMARY KEY REFERENCES tasks(id), log TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS pending_tasks (terminal_id TEXT PRIMARY KEY REFERENCES terminals(id), task_id TEXT REFERENCES tasks(id));
            CREATE TABLE IF NOT EXISTS lost_agents (terminal_id TEXT PRIMARY KEY REFERENCES terminals(id), session_id TEXT REFERENCES agent_sessions(id));
            CREATE TABLE IF NOT EXISTS lost_shell_since (terminal_id TEXT PRIMARY KEY REFERENCES lost_agents(terminal_id) ON DELETE CASCADE, interrupted_at INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS agent_launch (session_id TEXT PRIMARY KEY REFERENCES agent_sessions(id), flags TEXT NOT NULL);
            -- A removed space keeps its row: its terminals and settled tasks still point at it.
            CREATE TABLE IF NOT EXISTS removed_spaces (space_id TEXT PRIMARY KEY REFERENCES spaces(id));
            CREATE TABLE IF NOT EXISTS quiet_spaces (space_id TEXT PRIMARY KEY REFERENCES spaces(id));
            CREATE TABLE IF NOT EXISTS space_last_cwd (space_id TEXT PRIMARY KEY REFERENCES spaces(id), cwd TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS pinned_terminals (terminal_id TEXT PRIMARY KEY, position INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS seen_turns (session_id TEXT PRIMARY KEY, turn_key TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS review_branches (child_id TEXT PRIMARY KEY REFERENCES agent_sessions(id), parent_id TEXT NOT NULL REFERENCES agent_sessions(id));
            CREATE TABLE IF NOT EXISTS tab_order (tab_id TEXT PRIMARY KEY REFERENCES tabs(id), position INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS task_criteria (task_id TEXT NOT NULL REFERENCES tasks(id), id TEXT NOT NULL, position INTEGER NOT NULL,
                description TEXT NOT NULL, evidence TEXT, PRIMARY KEY(task_id,id), UNIQUE(task_id,position));
            CREATE TABLE IF NOT EXISTS tabs (id TEXT PRIMARY KEY, space_id TEXT NOT NULL REFERENCES spaces(id), default_task_id TEXT REFERENCES tasks(id), title TEXT NOT NULL, closed INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS terminals (id TEXT PRIMARY KEY, space_id TEXT NOT NULL REFERENCES spaces(id), argv TEXT NOT NULL, cwd TEXT NOT NULL, pid INTEGER, process_state TEXT NOT NULL, exit_code INTEGER, error TEXT);
            CREATE TABLE IF NOT EXISTS tab_layout_nodes (tab_id TEXT NOT NULL REFERENCES tabs(id), path TEXT NOT NULL, terminal_id TEXT UNIQUE REFERENCES terminals(id), axis TEXT, ratio INTEGER, PRIMARY KEY(tab_id,path), CHECK ((terminal_id IS NOT NULL AND axis IS NULL AND ratio IS NULL) OR (terminal_id IS NULL AND axis IN ('Right','Down') AND ratio BETWEEN 1 AND 9999)));
            CREATE TABLE IF NOT EXISTS agent_sessions (id TEXT PRIMARY KEY, runtime TEXT NOT NULL, cli_session_id TEXT NOT NULL,
                terminal_id TEXT REFERENCES terminals(id), is_current INTEGER NOT NULL, task_id TEXT REFERENCES tasks(id),
                outcome TEXT NOT NULL, deferred_reason TEXT, deferred_until INTEGER, updated INTEGER NOT NULL, cwd TEXT NOT NULL, transcript TEXT NOT NULL,
                UNIQUE(runtime,cli_session_id));
            CREATE UNIQUE INDEX IF NOT EXISTS one_current_agent_per_terminal ON agent_sessions(terminal_id) WHERE is_current=1;
            -- Beside agent_sessions, not in it: a host from before keeps writing its full rows.
            CREATE TABLE IF NOT EXISTS agent_bindings (session_id TEXT PRIMARY KEY, evidence TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS session_names (session_id TEXT PRIMARY KEY REFERENCES agent_sessions(id), name TEXT NOT NULL);")
            .map_err(db_error)?;
        db.execute_batch(outcome_turns::SCHEMA).map_err(db_error)?;
        db.execute_batch(requests::TABLE).map_err(db_error)?;
        db.execute_batch(starts::TABLE).map_err(db_error)?;
        db.execute_batch(scheduled::TABLE).map_err(db_error)?;
        db.execute_batch(task_steps::TABLE).map_err(db_error)?;
        db.execute_batch(keep_awake::TABLE).map_err(db_error)?;
        check_tab_layout(root, &db)?;
        if version != SCHEMA_VERSION {
            db.pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(db_error)?;
        }
        Ok(Self(db))
    }

    pub fn startup_connection(&self) -> &Connection {
        &self.0
    }

    pub fn finish_startup(&self) -> io::Result<()> {
        self.0.execute_batch("COMMIT").map_err(db_error)
    }

    /// Terminals in `kept` were handed over alive, so they keep their current Agent.
    pub fn prepare_keeping(&self, kept: &HashSet<String>) -> io::Result<Workspace> {
        self.prepare_keeping_at(kept, Some(retention_cutoff()?))
    }

    pub(super) fn prepare_keeping_at(
        &self,
        kept: &HashSet<String>,
        cutoff: Option<i64>,
    ) -> io::Result<Workspace> {
        let mut workspace = self.load(kept, cutoff, false)?;
        let before = workspace.clone();
        // Names pinned on tabs before a name had one owner move onto their conversation.
        workspace.adopt_tab_names();
        if settled_pins::due(&self.0)? {
            workspace.unpin_settled();
        }
        for terminal in &mut workspace.terminals {
            if !kept.contains(&terminal.id)
                && matches!(
                    terminal.state,
                    ProcessState::Starting | ProcessState::Running | ProcessState::Draining
                )
            {
                // Recorded before `current` is cleared below: the conversation still
                // running when the host went away is the one to resume in its place.
                let agent = workspace
                    .agent_sessions
                    .iter()
                    .find(|s| s.current && s.terminal.as_ref() == Some(&terminal.id))
                    .or_else(|| {
                        // The host can stop between accepting a resume and binding its CLI.
                        let start = workspace.agent_starts.get(&terminal.id)?;
                        start.resume.as_ref()?;
                        workspace.agent_sessions.iter().find(|s| start.resumes(s))
                    })
                    .map(|s| s.id.clone());
                workspace.lost_agents.insert(terminal.id.clone(), agent);
                terminal.state = ProcessState::Interrupted;
                terminal.error = Some("后台已重启，原 PTY 不可重新连接；可用原 CLI 恢复".into());
            }
        }
        for session in &mut workspace.agent_sessions {
            if !session.terminal.as_ref().is_some_and(|t| kept.contains(t)) {
                session.current = false;
            }
        }
        workspace.settle_interrupted_schedule(fibo_core::time::now());
        let closed = workspace.close_dead_tabs(fibo_core::time::now());
        if closed > 0 {
            log::info!("closed {closed} tabs a restart left with nothing to pick up");
        }
        workspace.revision += 1;
        Self::write_workspace(&self.0, &before, &workspace, None)?;
        Ok(workspace)
    }
}

fn retention_cutoff() -> io::Result<i64> {
    let cutoff = fibo_core::content::now().saturating_sub(fibo_core::retention::KEEP_FOR - 1);
    i64::try_from(cutoff).map_err(db_error)
}

pub(super) fn supported_version(db: &Connection) -> io::Result<i32> {
    let version: i32 = db
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(db_error)?;
    if !matches!(version, 0 | SCHEMA_VERSION) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            t!(
                "工作区数据库版本 {version} 不受支持，请用匹配的 Fibo 打开（当前支持 {supported}）",
                version,
                supported = SCHEMA_VERSION,
            ),
        ));
    }
    Ok(version)
}

fn check_legacy_layout(root: &Path, db: &Connection) -> io::Result<()> {
    let old: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='workspace')",
            [],
            |r| r.get(0),
        )
        .map_err(db_error)?;
    let old_grid: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('terminals') WHERE name='position')",
            [],
            |r| r.get(0),
        )
        .map_err(db_error)?;
    if old_grid {
        return Err(old_format(root, "固定网格布局"));
    }
    if old {
        return Err(old_format(root, "workspace JSON"));
    }
    Ok(())
}

fn check_tab_layout(root: &Path, db: &Connection) -> io::Result<()> {
    // Tabs are deleted when closed, with their panes and place in the order. A row an
    // older build only marked closed, or left without panes or a place, is that build's.
    let old_tabs: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM tabs WHERE closed<>0 OR id NOT IN (SELECT tab_id FROM tab_layout_nodes) OR id NOT IN (SELECT tab_id FROM tab_order))",
            [],
            |r| r.get(0),
        )
        .map_err(db_error)?;
    if old_tabs {
        return Err(old_format(root, "只标记关闭或没有窗格、没有顺序的标签行"));
    }
    Ok(())
}

/// Refuses a database an older build left: it is not read, migrated or deleted, so nothing in
/// it is lost; the user starts on a new runtime directory instead.
fn old_format(root: &Path, what: &str) -> io::Error {
    io::Error::other(format!(
        "{} 是旧版本的格式（{what}），这个版本不读也不改它，不自动迁移或删除；\
         用 --runtime <新目录> 启动，换一个新的运行目录",
        root.join("workbench.sqlite").display()
    ))
}
