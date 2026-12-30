use fibo_core::model::*;
use rusqlite::{params, Connection, TransactionBehavior};
use std::io;
mod archive;
pub mod backup;
mod keep_awake;
mod manager_desk;
mod outcome_turns;
pub(crate) mod reclaim;
mod requests;
mod scheduled;
mod settled_pins;
mod starts;
mod startup;
mod task_steps;
mod trim;

#[cfg(test)]
mod schema_tests;

pub(crate) use requests::{
    AppliedRequest, NamedWrite, PendingClose, StopTarget, UNSURE as REQUEST_UNSURE,
};
/// What runs beside the host on connections of its own, never under the host lock.
pub(crate) fn start_upkeep(root: &std::path::Path) {
    reclaim::start(root);
    backup::start(root);
}
pub struct Store(Connection);
const SCHEMA_VERSION: i32 = 1;
fn db_error(error: impl std::error::Error + Send + Sync + 'static) -> io::Error {
    io::Error::other(error)
}
fn enum_name<T: serde::Serialize>(value: &T) -> io::Result<String> {
    match serde_json::to_value(value).map_err(db_error)? {
        serde_json::Value::String(name) => Ok(name),
        _ => Err(io::Error::other("expected scalar enum")),
    }
}
fn enum_value<T: serde::de::DeserializeOwned>(name: String) -> io::Result<T> {
    serde_json::from_value(serde_json::Value::String(name)).map_err(db_error)
}
/// A criterion's evidence column: a JSON list of attached session records, NULL when there
/// is none. Anything else fails the load rather than quietly dropping what proved it.
fn criterion_evidence(column: Option<String>) -> io::Result<Vec<CriterionEvidence>> {
    column.map_or(Ok(vec![]), |text| {
        serde_json::from_str(&text)
            .map_err(|e| io::Error::other(format!("验收条件的证据列不是证据列表：{e}")))
    })
}

impl Store {
    /// The runtime directory it is in.
    pub(crate) fn folder(&self) -> io::Result<std::path::PathBuf> {
        (self.0.path().map(std::path::Path::new))
            .and_then(std::path::Path::parent)
            .map(std::path::Path::to_owned)
            .ok_or_else(|| io::Error::other("the workspace has no folder"))
    }
    pub fn claim_notification(&self, session: &str, key: &str) -> io::Result<bool> {
        self.0.execute("INSERT INTO notification_receipts VALUES(?1,?2) ON CONFLICT(session_id) DO UPDATE SET fact_key=excluded.fact_key WHERE fact_key<>excluded.fact_key",params![session,key]).map(|n|n>0).map_err(db_error)
    }
    pub fn subscription_error(&self) -> io::Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .0
            .query_row("SELECT error FROM log_index WHERE id=1", [], |r| {
                r.get::<_, Option<String>>(0)
            })
            .optional()
            .map_err(db_error)?
            .flatten())
    }
    fn load(
        &self,
        kept: &std::collections::HashSet<String>,
        cutoff: Option<i64>,
        allow_missing_handoff_tables: bool,
    ) -> io::Result<Workspace> {
        let can_read = |name| {
            if !allow_missing_handoff_tables {
                return Ok(true);
            }
            self.0
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name=?1 COLLATE NOCASE)",
                    [name],
                    |row| row.get::<_, bool>(0),
                )
                .map_err(db_error)
        };
        let mut w = Workspace {
            revision: u64::try_from(
                self.0
                    .query_row("SELECT revision FROM meta WHERE id=1", [], |r| {
                        r.get::<_, i64>(0)
                    })
                    .map_err(db_error)?,
            )
            .map_err(db_error)?,
            ..Workspace::default()
        };
        w.settings=self.0.query_row("SELECT notifications,stale_days,away_minutes,default_agent FROM app_settings WHERE id=1",[],|r| Ok((r.get::<_,bool>(0)?,r.get::<_,u32>(1)?,r.get::<_,u32>(2)?,r.get::<_,String>(3)?))).map_err(db_error).and_then(|(notifications,stale_days,away_minutes,agent)|Ok(Settings {notifications,sound:false,keep_awake:false,stale_days,away_minutes,default_agent:enum_value(agent)?}))?;
        {
            use rusqlite::OptionalExtension;
            w.settings.sound = self
                .0
                .query_row("SELECT sound FROM app_sound WHERE id=1", [], |r| {
                    r.get::<_, bool>(0)
                })
                .optional()
                .map_err(db_error)?
                .unwrap_or(false);
        }
        w.settings.keep_awake = keep_awake::load(&self.0, can_read("app_keep_awake")?)?;
        w.last_left = u64::try_from(
            self.0
                .query_row("SELECT last_left FROM client_state WHERE id=1", [], |r| {
                    r.get::<_, i64>(0)
                })
                .map_err(db_error)?,
        )
        .map_err(db_error)?;
        for row in self.0.prepare("SELECT session_id,before_json,after_json,at,reason FROM outcome_history ORDER BY sequence").map_err(db_error)?.query_map([], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,i64>(3)?,r.get::<_,String>(4)?))).map_err(db_error)? {
            let (session,before,after,at,reason)=row.map_err(db_error)?;
            w.outcome_history.push(OutcomeChange {session,before:serde_json::from_str(&before).map_err(db_error)?,after:serde_json::from_str(&after).map_err(db_error)?,at:u64::try_from(at).map_err(db_error)?,reason});
        }
        for row in self
            .0
            .prepare("SELECT task_id,log FROM task_logs")
            .map_err(db_error)?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db_error)?
        {
            let (id, value) = row.map_err(db_error)?;
            w.task_logs
                .insert(id, serde_json::from_str(&value).map_err(db_error)?);
        }
        for row in self
            .0
            .prepare("SELECT task_id,outcome FROM task_outcomes")
            .map_err(db_error)?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db_error)?
        {
            let (id, value) = row.map_err(db_error)?;
            w.task_outcomes
                .insert(id, serde_json::from_str(&value).map_err(db_error)?);
        }
        for row in self
            .0
            .prepare("SELECT terminal_id,task_id FROM pending_tasks")
            .map_err(db_error)?
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(db_error)?
        {
            let (id, task) = row.map_err(db_error)?;
            w.pending_tasks.insert(id, task);
        }
        for row in self
            .0
            .prepare("SELECT terminal_id,session_id FROM lost_agents")
            .map_err(db_error)?
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(db_error)?
        {
            let (id, session) = row.map_err(db_error)?;
            w.lost_agents.insert(id, session);
        }
        for row in self
            .0
            .prepare("SELECT session_id,flags FROM agent_launch")
            .map_err(db_error)?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db_error)?
        {
            let (id, flags) = row.map_err(db_error)?;
            w.agent_launch
                .insert(id, serde_json::from_str(&flags).map_err(db_error)?);
        }
        let mut statement = self
            .0
            .prepare("SELECT id,name,cwd FROM spaces WHERE id NOT IN (SELECT space_id FROM removed_spaces) ORDER BY rowid")
            .map_err(db_error)?;
        let rows = statement
            .query_map([], |r| {
                Ok(Space {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    cwd: r.get(2)?,
                })
            })
            .map_err(db_error)?;
        for row in rows {
            w.spaces.push(row.map_err(db_error)?);
        }
        for row in self
            .0
            .prepare("SELECT space_id FROM quiet_spaces")
            .map_err(db_error)?
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(db_error)?
        {
            w.quiet_spaces.insert(row.map_err(db_error)?);
        }
        for row in self
            .0
            .prepare("SELECT space_id,cwd FROM space_last_cwd")
            .map_err(db_error)?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db_error)?
        {
            let (id, cwd) = row.map_err(db_error)?;
            w.space_last_cwd.insert(id, cwd);
        }
        // Always Some: windows read None as a host that keeps no pins.
        let mut pins = Vec::new();
        for row in self
            .0
            .prepare("SELECT terminal_id FROM pinned_terminals ORDER BY position")
            .map_err(db_error)?
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(db_error)?
        {
            pins.push(row.map_err(db_error)?);
        }
        w.pinned_terminals = Some(pins);
        if can_read("review_branches")? {
            let mut links = self
                .0
                .prepare("SELECT child_id,parent_id FROM review_branches")
                .map_err(db_error)?;
            w.review_branches = links
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(db_error)?
                .collect::<Result<_, _>>()
                .map_err(db_error)?;
        }
        if can_read("seen_turns")? {
            for row in self
                .0
                .prepare("SELECT session_id,turn_key FROM seen_turns")
                .map_err(db_error)?
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(db_error)?
            {
                let (id, turn) = row.map_err(db_error)?;
                w.seen_turns.insert(id, turn);
            }
        }
        let mut statement = self
            .0
            .prepare("SELECT id,space_id,title,description,runtime FROM tasks ORDER BY rowid")
            .map_err(db_error)?;
        let mut rows = statement.query([]).map_err(db_error)?;
        while let Some(r) = rows.next().map_err(db_error)? {
            w.tasks.push(Task {
                id: r.get(0).map_err(db_error)?,
                space: r.get(1).map_err(db_error)?,
                title: r.get(2).map_err(db_error)?,
                description: r.get(3).map_err(db_error)?,
                agent: enum_value(r.get(4).map_err(db_error)?)?,
                acceptance: vec![],
            });
        }
        let task_positions: std::collections::HashMap<String, usize> = w
            .tasks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id.clone(), i))
            .collect();
        let mut statement = self
            .0
            .prepare(
                "SELECT task_id,id,description,evidence FROM task_criteria ORDER BY task_id,position",
            )
            .map_err(db_error)?;
        let mut rows = statement.query([]).map_err(db_error)?;
        while let Some(r) = rows.next().map_err(db_error)? {
            let task: String = r.get(0).map_err(db_error)?;
            let position = *task_positions
                .get(&task)
                .ok_or_else(|| io::Error::other("criterion has no task"))?;
            w.tasks[position].acceptance.push(AcceptanceCriterion {
                id: r.get(1).map_err(db_error)?,
                description: r.get(2).map_err(db_error)?,
                evidence: criterion_evidence(r.get(3).map_err(db_error)?)?,
            });
        }
        let mut statement = self
            .0
            .prepare("SELECT id,space_id,default_task_id,title FROM tabs JOIN tab_order ON tab_order.tab_id=tabs.id ORDER BY tab_order.position")
            .map_err(db_error)?;
        let rows = statement
            .query_map([], |r| {
                Ok(Tab {
                    id: r.get(0)?,
                    space: r.get(1)?,
                    default_task: r.get(2)?,
                    title: r.get(3)?,
                    layout: None,
                })
            })
            .map_err(db_error)?;
        for row in rows {
            w.tabs.push(row.map_err(db_error)?);
        }
        let mut layouts = load_all_layouts(&self.0)?;
        for tab in &mut w.tabs {
            tab.layout = match layouts.get_mut(&tab.id) {
                Some(nodes) => build_layout(nodes, "")?,
                None => None,
            };
        }
        self.load_working_rows(&mut w, kept, cutoff)?;
        if can_read("agent_starts")? {
            starts::load(&self.0, &mut w)?;
        }
        scheduled::load(&self.0, &mut w, can_read("scheduled")?)?;
        task_steps::load(&self.0, &mut w, can_read("task_steps")?)?;
        manager_desk::load(&self.0, &mut w, can_read("manager_desk")?)?;
        Ok(w)
    }
    #[cfg(test)]
    pub fn save(&mut self, before: &Workspace, w: &Workspace) -> io::Result<()> {
        self.save_applying(before, w, None)
    }
    /// Saves `w`; with `applied`, records that request as applied in the same transaction.
    pub fn save_applying(
        &mut self,
        before: &Workspace,
        w: &Workspace,
        applied: Option<AppliedRequest<'_>>,
    ) -> io::Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        Self::write_workspace(&tx, before, w, applied)?;
        tx.commit().map_err(db_error)
    }

    fn write_workspace(
        tx: &Connection,
        before: &Workspace,
        w: &Workspace,
        applied: Option<AppliedRequest<'_>>,
    ) -> io::Result<()> {
        if let Some(request) = applied {
            requests::record_applied(tx, request)?;
        }
        if before.settings != w.settings {
            tx.execute("UPDATE app_settings SET notifications=?1,stale_days=?2,away_minutes=?3,default_agent=?4 WHERE id=1",params![w.settings.notifications,w.settings.stale_days,w.settings.away_minutes,enum_name(&w.settings.default_agent)?]).map_err(db_error)?;
            tx.execute(
                "INSERT INTO app_sound VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET sound=excluded.sound",
                [w.settings.sound],
            )
            .map_err(db_error)?;
            keep_awake::save(tx, before, w)?;
        }
        if before.last_left != w.last_left {
            tx.execute(
                "UPDATE client_state SET last_left=?1 WHERE id=1",
                [i64::try_from(w.last_left).map_err(db_error)?],
            )
            .map_err(db_error)?;
        }

        for s in changed(&before.spaces, &w.spaces, |s| &s.id) {
            tx.execute("INSERT INTO spaces VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET name=excluded.name,cwd=excluded.cwd",params![s.id,s.name,s.cwd]).map_err(db_error)?;
        }
        for t in changed(&before.tasks, &w.tasks, |t| &t.id) {
            tx.execute("INSERT INTO tasks VALUES(?1,?2,?3,?4,?5) ON CONFLICT(id) DO UPDATE SET space_id=excluded.space_id,title=excluded.title,description=excluded.description,runtime=excluded.runtime",params![t.id,t.space,t.title,t.description,enum_name(&t.agent)?]).map_err(db_error)?;
            tx.execute("DELETE FROM task_criteria WHERE task_id=?1", [&t.id])
                .map_err(db_error)?;
            for (position, c) in t.acceptance.iter().enumerate() {
                tx.execute(
                    "INSERT INTO task_criteria VALUES(?1,?2,?3,?4,?5)",
                    params![
                        t.id,
                        c.id,
                        i64::try_from(position).map_err(db_error)?,
                        c.description,
                        (!c.evidence.is_empty())
                            .then(|| serde_json::to_string(&c.evidence))
                            .transpose()
                            .map_err(db_error)?
                    ],
                )
                .map_err(db_error)?;
            }
        }
        for s in removed(&before.spaces, &w.spaces, |s| &s.id) {
            tx.execute("INSERT OR IGNORE INTO removed_spaces VALUES(?1)", [&s.id])
                .map_err(db_error)?;
        }
        for id in before.quiet_spaces.difference(&w.quiet_spaces) {
            tx.execute("DELETE FROM quiet_spaces WHERE space_id=?1", [id])
                .map_err(db_error)?;
        }
        for id in w.quiet_spaces.difference(&before.quiet_spaces) {
            tx.execute("INSERT OR IGNORE INTO quiet_spaces VALUES(?1)", [id])
                .map_err(db_error)?;
        }
        for id in before.space_last_cwd.keys() {
            if !w.space_last_cwd.contains_key(id) {
                tx.execute("DELETE FROM space_last_cwd WHERE space_id=?1", [id])
                    .map_err(db_error)?;
            }
        }
        for (id, cwd) in &w.space_last_cwd {
            if before.space_last_cwd.get(id) != Some(cwd) {
                tx.execute(
                    "INSERT OR REPLACE INTO space_last_cwd VALUES(?1,?2)",
                    [id, cwd],
                )
                .map_err(db_error)?;
            }
        }
        if before.pinned_terminals != w.pinned_terminals {
            tx.execute("DELETE FROM pinned_terminals", [])
                .map_err(db_error)?;
            for (position, id) in w.pinned_terminals.iter().flatten().enumerate() {
                tx.execute(
                    "INSERT OR IGNORE INTO pinned_terminals VALUES(?1,?2)",
                    params![id, i64::try_from(position).map_err(db_error)?],
                )
                .map_err(db_error)?;
            }
        }
        if before.seen_turns != w.seen_turns {
            let mut remove = tx
                .prepare_cached("DELETE FROM seen_turns WHERE session_id=?1")
                .map_err(db_error)?;
            for id in before
                .seen_turns
                .keys()
                .filter(|id| !w.seen_turns.contains_key(*id))
            {
                remove.execute([id]).map_err(db_error)?;
            }
            let mut upsert = tx
                .prepare_cached("INSERT OR REPLACE INTO seen_turns VALUES(?1,?2)")
                .map_err(db_error)?;
            for (id, turn) in &w.seen_turns {
                if before.seen_turns.get(id) != Some(turn) {
                    upsert.execute([id, turn]).map_err(db_error)?;
                }
            }
        }
        for t in removed(&before.tabs, &w.tabs, |t| &t.id) {
            tx.execute("DELETE FROM tab_order WHERE tab_id=?1", [&t.id])
                .map_err(db_error)?;
            tx.execute("DELETE FROM tab_layout_nodes WHERE tab_id=?1", [&t.id])
                .map_err(db_error)?;
            tx.execute("DELETE FROM tabs WHERE id=?1", [&t.id])
                .map_err(db_error)?;
        }
        let changed_tabs = changed_pairs(&before.tabs, &w.tabs, |t| &t.id);
        if !changed_tabs.is_empty() {
            let mut upsert = tx
                .prepare_cached("INSERT INTO tabs VALUES(?1,?2,?3,?4,0) ON CONFLICT(id) DO UPDATE SET space_id=excluded.space_id,default_task_id=excluded.default_task_id,title=excluded.title")
                .map_err(db_error)?;
            for (_, t) in &changed_tabs {
                upsert
                    .execute(params![t.id, t.space, t.default_task, t.title])
                    .map_err(db_error)?;
            }
        }
        for t in changed(&before.terminals, &w.terminals, |t| &t.id) {
            tx.execute("INSERT INTO terminals VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(id) DO UPDATE SET space_id=excluded.space_id,argv=excluded.argv,cwd=excluded.cwd,pid=excluded.pid,process_state=excluded.process_state,exit_code=excluded.exit_code,error=excluded.error",params![t.id,t.space,serde_json::to_string(&t.argv).map_err(db_error)?,t.cwd,t.pid,enum_name(&t.state)?,t.exit_code,t.error]).map_err(db_error)?;
        }
        // After its terminal's row, which it refers to.
        starts::save(tx, before, w)?;
        scheduled::save(tx, before, w)?;
        task_steps::save(tx, before, w)?;
        manager_desk::save(tx, before, w)?;
        let order_changed = before.tabs.len() != w.tabs.len()
            || before.tabs.iter().zip(&w.tabs).any(|(a, b)| a.id != b.id);
        if order_changed {
            let mut set_order = tx
                .prepare_cached("INSERT INTO tab_order VALUES(?1,?2) ON CONFLICT(tab_id) DO UPDATE SET position=excluded.position")
                .map_err(db_error)?;
            for (position, tab) in w.tabs.iter().enumerate() {
                set_order
                    .execute(params![tab.id, position as i64])
                    .map_err(db_error)?;
            }
        }
        let layout_changed: Vec<&Tab> = changed_tabs
            .into_iter()
            .filter(|(previous, tab)| previous.is_none_or(|p| p.layout != tab.layout))
            .map(|(_, tab)| tab)
            .collect();
        if !layout_changed.is_empty() {
            let mut del_layout = tx
                .prepare_cached("DELETE FROM tab_layout_nodes WHERE tab_id=?1")
                .map_err(db_error)?;
            for tab in &layout_changed {
                del_layout.execute([&tab.id]).map_err(db_error)?;
            }
            for tab in layout_changed {
                if let Some(tree) = &tab.layout {
                    save_layout(tx, &tab.id, "", tree)?;
                }
            }
            requests::cancel_reopened(tx, w)?;
        }
        let sessions = changed(&before.agent_sessions, &w.agent_sessions, |s| &s.id);
        for s in &sessions {
            tx.execute(
                "UPDATE agent_sessions SET is_current=0 WHERE id=?1",
                [&s.id],
            )
            .map_err(db_error)?;
        }
        for s in sessions {
            let (kind, reason, until) = match &s.outcome {
                Outcome::Open => ("Open", None, None),
                Outcome::Completed => ("Completed", None, None),
                Outcome::Abandoned => ("Abandoned", None, None),
                Outcome::Deferred { reason, until } => (
                    "Deferred",
                    Some(reason.as_str()),
                    Some(i64::try_from(*until).map_err(db_error)?),
                ),
            };
            tx.execute("INSERT INTO agent_sessions VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12) ON CONFLICT(id) DO UPDATE SET runtime=excluded.runtime,cli_session_id=excluded.cli_session_id,terminal_id=excluded.terminal_id,is_current=excluded.is_current,task_id=excluded.task_id,outcome=excluded.outcome,deferred_reason=excluded.deferred_reason,deferred_until=excluded.deferred_until,updated=excluded.updated,cwd=excluded.cwd,transcript=excluded.transcript",params![s.id,enum_name(&s.runtime)?,s.cli_session_id,s.terminal,s.current,s.task,kind,reason,until,i64::try_from(s.updated).map_err(db_error)?,s.cwd,s.transcript]).map_err(db_error)?;
            match s.binding {
                Some(b) => tx.execute("INSERT INTO agent_bindings VALUES(?1,?2) ON CONFLICT(session_id) DO UPDATE SET evidence=excluded.evidence",params![s.id,enum_name(&b)?]).map_err(db_error)?,
                None => tx.execute("DELETE FROM agent_bindings WHERE session_id=?1",[&s.id]).map_err(db_error)?,
            };
            if s.name.is_empty() {
                tx.execute("DELETE FROM session_names WHERE session_id=?1", [&s.id])
                    .map_err(db_error)?;
            } else {
                tx.execute(
                    "INSERT INTO session_names VALUES(?1,?2) ON CONFLICT(session_id) DO UPDATE SET name=excluded.name",
                    params![s.id, s.name],
                )
                .map_err(db_error)?;
            }
        }
        for h in w.outcome_history.iter().skip(before.outcome_history.len()) {
            tx.execute("INSERT INTO outcome_history(session_id,before_json,after_json,at,reason) VALUES(?1,?2,?3,?4,?5)",params![h.session,serde_json::to_string(&h.before).map_err(db_error)?,serde_json::to_string(&h.after).map_err(db_error)?,i64::try_from(h.at).map_err(db_error)?,h.reason]).map_err(db_error)?;
            outcome_turns::record(tx, w, h)?;
        }
        for (id, log) in &w.task_logs {
            if before.task_logs.get(id) != Some(log) {
                tx.execute(
                    "INSERT INTO task_logs VALUES(?1,?2) ON CONFLICT(task_id) DO UPDATE SET log=excluded.log",
                    params![id, serde_json::to_string(log).map_err(db_error)?],
                )
                .map_err(db_error)?;
            }
        }
        if before.task_outcomes != w.task_outcomes {
            for (id, outcome) in &w.task_outcomes {
                if before.task_outcomes.get(id) != Some(outcome) {
                    tx.execute("INSERT INTO task_outcomes VALUES(?1,?2) ON CONFLICT(task_id) DO UPDATE SET outcome=excluded.outcome", params![id,serde_json::to_string(outcome).map_err(db_error)?]).map_err(db_error)?;
                }
            }
        }
        for id in before
            .lost_agents
            .keys()
            .filter(|id| !w.lost_agents.contains_key(*id))
        {
            tx.execute("DELETE FROM lost_agents WHERE terminal_id=?1", [id])
                .map_err(db_error)?;
        }
        for (id, session) in &w.lost_agents {
            if before.lost_agents.get(id) != Some(session) {
                tx.execute("INSERT INTO lost_agents VALUES(?1,?2) ON CONFLICT(terminal_id) DO UPDATE SET session_id=excluded.session_id", params![id,session]).map_err(db_error)?;
                if session.is_none() {
                    tx.execute(
                        "INSERT INTO lost_shell_since VALUES(?1,unixepoch()) ON CONFLICT(terminal_id) DO UPDATE SET interrupted_at=excluded.interrupted_at",
                        [id],
                    )
                    .map_err(db_error)?;
                }
            }
        }
        for child in before
            .review_branches
            .keys()
            .filter(|child| !w.review_branches.contains_key(*child))
        {
            tx.execute("DELETE FROM review_branches WHERE child_id=?1", [child])
                .map_err(db_error)?;
        }
        for (child, parent) in &w.review_branches {
            if before.review_branches.get(child) != Some(parent) {
                tx.execute("INSERT INTO review_branches VALUES(?1,?2) ON CONFLICT(child_id) DO UPDATE SET parent_id=excluded.parent_id", [child, parent])
                    .map_err(db_error)?;
            }
        }
        for id in before
            .agent_launch
            .keys()
            .filter(|id| !w.agent_launch.contains_key(*id))
        {
            tx.execute("DELETE FROM agent_launch WHERE session_id=?1", [id])
                .map_err(db_error)?;
        }
        for (id, flags) in &w.agent_launch {
            if before.agent_launch.get(id) != Some(flags) {
                tx.execute("INSERT INTO agent_launch VALUES(?1,?2) ON CONFLICT(session_id) DO UPDATE SET flags=excluded.flags", params![id,serde_json::to_string(flags).map_err(db_error)?]).map_err(db_error)?;
            }
        }
        if before.pending_tasks != w.pending_tasks {
            for id in before
                .pending_tasks
                .keys()
                .filter(|id| !w.pending_tasks.contains_key(*id))
            {
                tx.execute("DELETE FROM pending_tasks WHERE terminal_id=?1", [id])
                    .map_err(db_error)?;
            }
            for (id, task) in &w.pending_tasks {
                if before.pending_tasks.get(id) != Some(task) {
                    tx.execute("INSERT INTO pending_tasks VALUES(?1,?2) ON CONFLICT(terminal_id) DO UPDATE SET task_id=excluded.task_id", params![id,task]).map_err(db_error)?;
                }
            }
        }
        tx.execute(
            "UPDATE meta SET revision=?1 WHERE id=1",
            [i64::try_from(w.revision).map_err(db_error)?],
        )
        .map_err(db_error)?;
        Ok(())
    }
}

fn changed_pairs<'a, T: PartialEq>(
    before: &'a [T],
    after: &'a [T],
    id: impl Fn(&T) -> &str,
) -> Vec<(Option<&'a T>, &'a T)> {
    // Rows keep their places from one commit to the next, so each is compared with the
    // row at its place; the lookup by id is built only once one has moved (#537: a
    // map over 7000 sessions for every log line was a third of a refresh).
    let mut old: Option<std::collections::HashMap<_, _>> = None;
    (after.iter().enumerate())
        .filter_map(|(at, item)| {
            let previous = match before.get(at).filter(|p| id(p) == id(item)) {
                Some(previous) => Some(previous),
                None => old
                    .get_or_insert_with(|| before.iter().map(|b| (id(b), b)).collect())
                    .get(id(item))
                    .copied(),
            };
            previous
                .is_none_or(|previous| previous != item)
                .then_some((previous, item))
        })
        .collect()
}

fn changed<'a, T: PartialEq>(before: &[T], after: &'a [T], id: impl Fn(&T) -> &str) -> Vec<&'a T> {
    // Rows keep their places from one commit to the next, so each is compared with the
    // row at its place; the lookup by id is built only once one has moved (#537: a
    // map over 7000 sessions for every log line was a third of a refresh).
    let mut old: Option<std::collections::HashMap<_, _>> = None;
    (after.iter().enumerate())
        .filter(|(at, item)| {
            let previous = match before.get(*at).filter(|p| id(p) == id(item)) {
                Some(previous) => Some(previous),
                None => old
                    .get_or_insert_with(|| before.iter().map(|b| (id(b), b)).collect())
                    .get(id(item))
                    .copied(),
            };
            previous.is_none_or(|previous| previous != *item)
        })
        .map(|(_, item)| item)
        .collect()
}

fn removed<'a, T>(before: &'a [T], after: &[T], id: impl Fn(&T) -> &str) -> Vec<&'a T> {
    let kept: std::collections::HashSet<_> = after.iter().map(&id).collect();
    before
        .iter()
        .filter(|item| !kept.contains(id(item)))
        .collect()
}

type LayoutRow = (Option<String>, Option<String>, Option<u16>);
type TabLayoutNodes = std::collections::HashMap<String, LayoutRow>;

fn load_all_layouts(
    db: &Connection,
) -> io::Result<std::collections::HashMap<String, TabLayoutNodes>> {
    let mut statement = db
        .prepare("SELECT tab_id,path,terminal_id,axis,ratio FROM tab_layout_nodes")
        .map_err(db_error)?;
    let mut rows = statement.query([]).map_err(db_error)?;
    let mut by_tab: std::collections::HashMap<String, TabLayoutNodes> =
        std::collections::HashMap::new();
    while let Some(r) = rows.next().map_err(db_error)? {
        let tab_id: String = r.get(0).map_err(db_error)?;
        let path: String = r.get(1).map_err(db_error)?;
        let row = (
            r.get(2).map_err(db_error)?,
            r.get(3).map_err(db_error)?,
            r.get(4).map_err(db_error)?,
        );
        by_tab.entry(tab_id).or_default().insert(path, row);
    }
    Ok(by_tab)
}

fn build_layout(nodes: &mut TabLayoutNodes, path: &str) -> io::Result<Option<Layout>> {
    match nodes.remove(path) {
        None => Ok(None),
        Some((Some(id), None, None)) => Ok(Some(Layout::Leaf(id))),
        Some((None, Some(axis), Some(ratio))) => Ok(Some(Layout::Split {
            axis: enum_value(axis)?,
            ratio,
            first: Box::new(
                build_layout(nodes, &format!("{path}0"))?
                    .ok_or_else(|| io::Error::other("missing first split child"))?,
            ),
            second: Box::new(
                build_layout(nodes, &format!("{path}1"))?
                    .ok_or_else(|| io::Error::other("missing second split child"))?,
            ),
        })),
        _ => Err(io::Error::other("invalid stored layout node")),
    }
}
fn save_layout(db: &Connection, tab: &str, path: &str, tree: &Layout) -> io::Result<()> {
    match tree {
        Layout::Leaf(id) => {
            db.prepare_cached("INSERT INTO tab_layout_nodes VALUES(?1,?2,?3,NULL,NULL)")
                .map_err(db_error)?
                .execute(params![tab, path, id])
                .map_err(db_error)?;
        }
        Layout::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            db.prepare_cached("INSERT INTO tab_layout_nodes VALUES(?1,?2,NULL,?3,?4)")
                .map_err(db_error)?
                .execute(params![tab, path, enum_name(axis)?, ratio])
                .map_err(db_error)?;
            save_layout(db, tab, &format!("{path}0"), first)?;
            save_layout(db, tab, &format!("{path}1"), second)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod incremental_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod review_branches_tests;
