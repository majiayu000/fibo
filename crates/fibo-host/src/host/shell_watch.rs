//! Keeps looking at the background shells of turns that stopped with some left, so the
//! snapshot can tell a job the agent waits for from a server it left running. Looks only
//! while such a turn exists; otherwise the thread waits for the next commit.
use super::*;
use crate::background_shells::{self as shells, Judged, Seen};
use fibo_core::content::Background;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

mod first_look;

/// How often to check for new targets when nothing has poked.
const IDLE: Duration = Duration::from_secs(30);
/// After a restart, how long a stored shell with no verdict yet still counts as a job.
/// Agents are recognized and logs searched in this time; without an end, a shell whose
/// agent is never recognized would keep its session spinning.
const SETTLE: Duration = Duration::from_secs(120);
/// (task id, command) for each shell one Stop listed.
type Tasks = Vec<(String, String)>;
#[derive(Default)]
pub(super) struct ShellWatch {
    /// Session -> (task id, command) from its last Stop. Memory only: a command line may
    /// hold a secret, so it is never stored or sent.
    commands: HashMap<String, Tasks>,
    /// Session -> when its last Stop listed shells, until `FIRST_LOOK` is over.
    listed_at: HashMap<String, Instant>,
    /// (session, task id) -> the judgment so far.
    judged: HashMap<(String, String), Judged>,
    /// Sessions whose log was already searched for commands a restart lost.
    searched: HashSet<String>,
    /// When this host started looking; `SETTLE` runs from here.
    started: Option<Instant>,
    /// `SETTLE` has ended and clients were told: unjudged shells stop counting as jobs.
    settled: bool,
    /// Terminals whose screen says a command was left running.
    pub(super) on_screen: HashSet<String>,
    /// Session -> the pids of the commands found for it, each judged in `judged`.
    pub(super) found: HashMap<String, Vec<String>>,
    wake: Option<SyncSender<()>>,
}
impl ShellWatch {
    /// A hook listed `session`'s shells: these replace what it listed before.
    pub(super) fn listed(&mut self, session: &str, facts: &HookFacts) {
        if facts.background.is_none() {
            return;
        }
        let tasks: Vec<_> = facts
            .shells
            .iter()
            .map(|t| (t.id.clone(), t.command.clone()))
            .collect();
        self.judged
            .retain(|(s, id), _| s != session || tasks.iter().any(|(t, _)| t == id));
        if tasks.is_empty() {
            self.commands.remove(session);
            self.listed_at.remove(session);
        } else {
            self.commands.insert(session.into(), tasks);
            self.listed_at.insert(session.into(), Instant::now());
        }
        self.poke();
    }
    /// Its screen stopped saying so: nothing to look at or remember for this session.
    pub(super) fn forget(&mut self, session: &str) {
        self.found.remove(session);
        self.judged.retain(|(s, _), _| s != session);
    }
    /// One look at a session's found commands; whether the snapshot reads differently.
    fn found_now(
        &mut self,
        session: &str,
        pids: Vec<String>,
        workspace: &Workspace,
        seen: &HashMap<String, Seen>,
    ) -> bool {
        self.judged
            .retain(|(s, id), _| s != session || pids.contains(id));
        let tasks = pids.iter().map(|p| (p.clone(), String::new())).collect();
        let targets = [(session.to_owned(), 0, tasks)];
        let changed = self.judge(&targets, workspace, seen);
        let before = self.found.insert(session.to_owned(), pids);
        changed || before != self.found.get(session).cloned()
    }
    pub(super) fn poke(&self) {
        if let Some(tx) = &self.wake {
            let _ = tx.try_send(());
        }
    }
    /// One look's verdicts; whether any shell changed sides.
    fn judge(
        &mut self,
        targets: &[(String, u32, Tasks)],
        workspace: &Workspace,
        seen: &HashMap<String, Seen>,
    ) -> bool {
        let mut changed = false;
        for (session, _, tasks) in targets {
            let (reply, ports) = workspace
                .content
                .get(session)
                .map(|c| (c.last_reply.as_str(), c.long_reply_ports.as_slice()))
                .unwrap_or_default();
            for (task, _) in tasks {
                let key = (session.clone(), task.clone());
                let before = self.judged.get(&key).copied();
                let seen = seen.get(task).map(|s| s.for_reply(reply, ports));
                let now = shells::judge(before, seen);
                changed |= before.map(|b| (b.job, b.port, b.why == shells::Why::Ended))
                    != Some((now.job, now.port, now.why == shells::Why::Ended));
                // Ids only: a command line may hold a secret.
                if before.map(|b| b.why) != Some(now.why)
                    && matches!(
                        now.why,
                        shells::Why::NotFound | shells::Why::NotFoundTooLong
                    )
                {
                    log::info!("background shells: {session} {task}: {}", now.why.label());
                }
                self.judged.insert(key, now);
            }
        }
        changed
    }
    /// Whether this task of `session` is a job, by what the looks so far found. With no
    /// look yet, a host that just restarted takes it for one: claiming work for a minute
    /// is better than calling you over to a session that is still working. The same for one
    /// a Stop has just listed: its first look is seconds away.
    pub(super) fn job(&self, session: &str, task: &str) -> bool {
        match self.judged.get(&(session.to_owned(), task.to_owned())) {
            Some(j) => j.job,
            None => {
                self.awaits_first_look(session)
                    || self.settling() && !self.search_found_nothing(session)
            }
        }
    }
    /// The port this task of `session` listens on, by the latest look.
    pub(super) fn port(&self, session: &str, task: &str) -> Option<u16> {
        (self.judged.get(&(session.to_owned(), task.to_owned()))).and_then(|j| j.port)
    }
    /// Whether this task's process was seen and has gone.
    pub(super) fn ended(&self, session: &str, task: &str) -> bool {
        (self.judged.get(&(session.to_owned(), task.to_owned())))
            .is_some_and(|j| j.why == shells::Why::Ended)
    }
    /// Why [`Self::job`] says what it says, for `fibo explain`.
    pub(super) fn why(&self, session: &str, task: &str) -> &'static str {
        match self.judged.get(&(session.to_owned(), task.to_owned())) {
            Some(j) => j.why.label(),
            None if self.awaits_first_look(session) => fibo_core::t!("刚停下，还没看过进程"),
            None if self.job(session, task) => "宿主刚重启，还没看过进程",
            None if self.search_found_nothing(session) => fibo_core::t!("日志里未找到这条命令"),
            None => fibo_core::t!("尚未确认这条命令的进程"),
        }
    }
    fn settling(&self) -> bool {
        self.started.is_some_and(|at| at.elapsed() < SETTLE)
    }
    fn search_found_nothing(&self, session: &str) -> bool {
        self.searched.contains(session) && !self.commands.contains_key(session)
    }
    /// True once, when `SETTLE` has just ended and the snapshot may read differently.
    fn just_settled(&mut self) -> bool {
        if self.settled || self.started.is_none() || self.settling() {
            return false;
        }
        self.settled = true;
        true
    }
}
impl Host {
    /// Live agents whose stored shells have no command in memory: the host restarted since
    /// their Stop. Search outside the host lock, retrying only unconfirmed ids on error.
    fn shells_lost(&self) -> Vec<(String, PathBuf, Vec<String>)> {
        let live: HashSet<&String> = self.agent_pids.values().map(|p| &p.session).collect();
        self.workspace
            .agent_sessions
            .iter()
            .filter(|s| live.contains(&s.id) && !s.transcript.is_empty())
            .filter_map(|s| {
                let ids = self.missing_commands(&s.id)?;
                Some((s.id.clone(), PathBuf::from(&s.transcript), ids))
            })
            .collect()
    }
    fn missing_commands(&self, session: &str) -> Option<Vec<String>> {
        let watch = &self.shell_watch;
        if watch.searched.contains(session) {
            return None;
        }
        let known = watch.commands.get(session);
        let ids: Vec<_> = self
            .workspace
            .content
            .get(session)?
            .shells
            .iter()
            .filter(|s| !known.is_some_and(|list| list.iter().any(|(id, _)| *id == s.id)))
            .map(|s| s.id.clone())
            .collect();
        (!ids.is_empty()).then_some(ids)
    }
    /// Sessions to look at: a live agent whose stopped turn left shells it listed.
    fn shell_targets(&self) -> Vec<(String, u32, Tasks)> {
        self.agent_pids
            .iter()
            .filter_map(|(pid, p)| {
                let id = &p.session;
                let c = self.workspace.content.get(id)?;
                // A turn that starts again clears its shells (see `Parser::phase`).
                if c.shells.is_empty() {
                    return None;
                }
                let tasks: Vec<_> = self
                    .shell_watch
                    .commands
                    .get(id)?
                    .iter()
                    .filter(|(t, _)| c.shells.iter().any(|s| &s.id == t))
                    .cloned()
                    .collect();
                (!tasks.is_empty()).then(|| (id.clone(), *pid, tasks))
            })
            .collect()
    }
    /// Marks each shell of a live session a job or not, and counts the jobs: the ones its
    /// hook listed, or for a CLI only whose screen tells, the ones found.
    pub(super) fn overlay_shells(&self, w: &mut Workspace) {
        for s in w.agent_sessions.iter().filter(|s| s.current) {
            let Some(c) = w.content.get_mut(&s.id) else {
                continue;
            };
            let found = s.terminal.as_ref().and_then(|t| self.found_tasks(t, &s.id));
            // Most have no shells: their content stays the host's own, not a copy.
            if found.is_none() && c.shells.is_empty() {
                continue;
            }
            let c = std::sync::Arc::make_mut(c);
            if let Some(tasks) = found {
                c.background = Some(Background {
                    shells: tasks.len() as u32,
                    jobs: tasks.iter().filter(|t| t.job).count() as u32,
                    ..c.background.unwrap_or_default()
                });
                c.shells = tasks;
                continue;
            }
            for t in &mut c.shells {
                t.job = self.shell_watch.job(&s.id, &t.id);
                t.why = self.shell_watch.why(&s.id, &t.id).to_owned();
                t.port = self.shell_watch.port(&s.id, &t.id);
                t.ended = self.shell_watch.ended(&s.id, &t.id);
            }
            if let Some(b) = &mut c.background {
                b.jobs = (c.shells.iter().filter(|t| t.job).count() as u32).min(b.shells);
            }
        }
    }
}
/// A Stop while the log was being read knows better. An incomplete search may restore
/// commands for some tasks but never counts as an empty result for the others.
fn recover_shells(shared: &Shared, session: &str, log: &Path, ids: &[String]) -> io::Result<()> {
    let mut tasks = Vec::new();
    let result = crate::shell_log::commands_in_session(log, ids, &mut tasks);
    let mut host = lock(shared)?;
    if host.missing_commands(session).as_deref() != Some(ids)
        || !host
            .workspace
            .agent_sessions
            .iter()
            .any(|s| s.id == session && Path::new(&s.transcript) == log)
    {
        return Ok(());
    }
    if !tasks.is_empty() {
        host.shell_watch
            .commands
            .entry(session.into())
            .or_default()
            .extend(tasks);
    }
    result?;
    host.shell_watch.searched.insert(session.into());
    if host.shell_watch.search_found_nothing(session) {
        host.bump_overlay_revision()?;
    }
    Ok(())
}

/// Finds and judges the commands of `looking`. `claimed` remembers what each log said about
/// a process, since reading a log is the slow part; a young one may not be logged yet.
fn look_for_commands(
    shared: &Shared,
    looking: &[found_shells::Looking],
    claimed: &mut HashMap<(String, u32), bool>,
) -> io::Result<()> {
    if looking.is_empty() {
        claimed.clear();
        return Ok(());
    }
    // Each CLI's processes once per look, whatever number of its sessions are looked for.
    let mut of_cli: HashMap<&'static str, Vec<(u32, String)>> = HashMap::new();
    let mut owners = HashMap::new();
    let mut found = Vec::with_capacity(looking.len());
    let mut pids = HashSet::new();
    // The system names a process by its file; a test's fake CLI is a link to the shell.
    let fake = std::env::var("MOORING_CLI_PROCESS").ok();
    let mut result = Ok(());
    'session: for target in looking {
        let owner_key = crate::agents::adapter(target.agent).conversation_env();
        let commands = of_cli
            .entry(target.agent.executable())
            .or_insert_with_key(|name| {
                crate::cli_commands::commands_of(fake.as_deref().unwrap_or(name))
            });
        let mut mine = Vec::new();
        for (pid, command) in commands {
            match target.claims(*pid, command, claimed) {
                Ok(true) => (),
                Ok(false) => continue,
                Err(e) => {
                    // Keep this session's last observation and try it again next time.
                    result = Err(e);
                    continue 'session;
                }
            }
            // Check even cached log hits: the child of a shell may only appear
            // after the first look. Never use an environment id to grant a match.
            if owner_key.is_none_or(|key| {
                owners
                    .entry((*pid, key))
                    .or_insert_with(|| crate::cli_commands::conversation(*pid, key))
                    .as_ref()
                    .is_none_or(|owner| *owner == target.cli_id)
            }) {
                pids.insert(*pid);
                mine.push(pid.to_string());
            }
        }
        found.push((&target.session, mine));
    }
    // Share the socket scan, while each session sees only the roots its own log claimed.
    let seen = shells::look_at(&pids)?;
    let mut host = lock(shared)?;
    // Log and socket reads run outside the lock. Ignore sessions that moved on meanwhile.
    let still_looking: HashSet<_> = host.looking().into_iter().map(|s| s.session).collect();
    let mut changed = false;
    for (session, mine) in found {
        if still_looking.contains(session) {
            let host = &mut *host;
            changed |= host
                .shell_watch
                .found_now(session, mine, &host.workspace, &seen);
        }
    }
    if changed {
        host.bump_overlay_revision()?;
    }
    result
}
pub(super) fn start(shared: &Shared) -> io::Result<()> {
    let (tx, rx) = sync_channel(1);
    {
        let mut host = lock(shared)?;
        host.shell_watch.wake = Some(tx);
        host.shell_watch.started = Some(Instant::now());
    }
    let weak = Arc::downgrade(shared);
    let mut claimed = HashMap::new();
    let mut commands = WorkerHealth::new(shared, HostWorker::CommandLookup);
    let mut shell_scan = WorkerHealth::new(shared, HostWorker::ShellScan);
    thread::spawn(move || loop {
        let Some(shared) = weak.upgrade() else {
            return;
        };
        let Ok((lost, waiting)) = lock(&shared).map(|mut host| {
            let over = host.shell_watch.first_looks_over();
            if host.shell_watch.just_settled() || over {
                if let Err(e) = host.bump_overlay_revision() {
                    log::warn!("background shells: {e}");
                }
            }
            (host.shells_lost(), !host.shell_watch.listed_at.is_empty())
        }) else {
            return;
        };
        let mut failed = false;
        for (session, log, ids) in lost {
            if let Err(e) = recover_shells(&shared, &session, &log, &ids) {
                log::warn!("background shells: {}: {e}", log.display());
                failed = true;
            }
        }
        let Ok((targets, looking)) =
            lock(&shared).map(|host| (host.shell_targets(), host.looking()))
        else {
            return;
        };
        if let Err(e) = look_for_commands(&shared, &looking, &mut claimed) {
            log::warn!("background shells: {e}");
            failed = true;
        }
        if failed {
            commands.failed();
        } else {
            commands.recovered();
        }
        drop(shared);
        if targets.is_empty() && looking.is_empty() {
            // A failed log read needs a retry even when nothing else is being watched, and a
            // Stop whose agent is not found yet its `FIRST_LOOK` ended.
            if failed || waiting {
                if !wait_for_next_look(&rx, Duration::from_secs(shells::EVERY)) {
                    return;
                }
                continue;
            }
            // Not forever: an agent recognized after a restart announces itself to no one.
            match rx.recv_timeout(IDLE) {
                Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => (),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
            continue;
        }
        let looks: Vec<(u32, Tasks)> = targets
            .iter()
            .map(|(_, pid, tasks)| (*pid, tasks.clone()))
            .collect();
        match shell_scan.observe(shells::look(&looks)) {
            Ok(seen) => {
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                let Ok(mut host) = lock(&shared) else {
                    return;
                };
                let host = &mut *host;
                let changed = host.shell_watch.judge(&targets, &host.workspace, &seen);
                // Nothing to store; a new revision makes clients fetch the overlaid snapshot.
                if changed {
                    if let Err(e) = host.bump_overlay_revision() {
                        log::warn!("background shells: {e}");
                    }
                }
            }
            Err(e) => log::warn!("background shells: {e}"),
        }
        if !wait_for_next_look(&rx, Duration::from_secs(shells::EVERY)) {
            return;
        }
    });
    Ok(())
}

// Revisions can announce new work, including this watcher's own observations.
// While already watching, none is evidence for a second observation before EVERY.
fn wait_for_next_look(rx: &std::sync::mpsc::Receiver<()>, interval: Duration) -> bool {
    let due = Instant::now() + interval;
    loop {
        if Instant::now() >= due {
            return true;
        }
        match rx.recv_timeout(due.saturating_duration_since(Instant::now())) {
            Ok(()) => (),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return true,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commits_cannot_accelerate_background_shell_observations() {
        let (tx, rx) = sync_channel(1);
        let interval = Duration::from_millis(40);
        tx.send(()).unwrap(); // includes the watcher's own observation
        let began = Instant::now();
        assert!(wait_for_next_look(&rx, interval));
        assert!(began.elapsed() >= interval);
        drop(tx);
        assert!(!wait_for_next_look(&rx, interval));
    }
    use fibo_core::content::{Background, Content, ShellTask};
    fn watch_started(ago: Duration) -> ShellWatch {
        ShellWatch {
            started: Instant::now().checked_sub(ago),
            ..Default::default()
        }
    }
    /// Undoing `settling` in `job` fails the first assert: the session shows 等后台 under
    /// 要你处理 for the seconds after every restart.
    #[test]
    fn a_shell_with_no_verdict_is_a_job_only_while_a_restart_settles() {
        let young = watch_started(Duration::from_secs(1));
        assert!(young.job("s", "b1"), "just restarted, not looked at yet");

        let mut empty = watch_started(Duration::from_secs(1));
        empty.searched.insert("s".into());
        assert!(!empty.job("s", "b1"), "its log does not know this shell");

        let mut found = watch_started(Duration::from_secs(1));
        found.searched.insert("s".into());
        found
            .commands
            .insert("s".into(), vec![("b1".into(), "cargo test".into())]);
        assert!(found.job("s", "b1"), "found, the first look is coming");

        let old = watch_started(SETTLE + Duration::from_secs(1));
        assert!(
            !old.job("s", "b1"),
            "an agent never recognized: no spinning"
        );
        assert_ne!(old.why("s", "b1"), empty.why("s", "b1"));
        assert!(!ShellWatch::default().job("s", "b1"));

        // A server's verdict wins at once, even while settling.
        let mut judged = watch_started(Duration::from_secs(1));
        let server = shells::Seen {
            listening: true,
            own_client: false,
            worker: false,
            age: 60,
            port: None,
            ephemeral: None,
        };
        let targets = vec![(
            "s".to_owned(),
            1,
            vec![("b1".to_owned(), "python3 -m http.server".to_owned())],
        )];
        judged.judge(
            &targets,
            &Workspace::default(),
            &HashMap::from([("b1".to_owned(), server)]),
        );
        assert!(!judged.job("s", "b1"));
    }
    /// v0.1.6 acceptance `st.bgshell`: Codex reports `done` (OSC 7501) as its turn ends,
    /// with a job and a server left in its own background terminals. Applying that report
    /// after the shells cleared what they were seen do: 等你验收 while the job ran, and no
    /// line saying a server was left. Moving `overlay_shells` back before the report fails
    /// the first assert.
    #[test]
    fn a_codex_done_report_keeps_the_jobs_its_terminals_still_run() {
        use crate::program_status::Said;
        use fibo_core::content::Turn;
        let (mut host, root) = crate::host::tests::fixture();
        host.workspace.agent_sessions =
            vec![crate::host::tests::session("s", 1, Some("t"), true).into()];
        host.workspace.content.insert(
            "s".into(),
            std::sync::Arc::new(Content {
                turn: Turn::Completed,
                ..Default::default()
            }),
        );
        host.shell_watch.on_screen.insert("t".into());
        let seen = |listening, port| shells::Seen {
            listening,
            own_client: false,
            worker: false,
            age: 5,
            port,
            ephemeral: None,
        };
        let both = HashMap::from([
            ("10".to_owned(), seen(false, None)),
            ("11".to_owned(), seen(true, Some(18767))),
        ]);
        host.shell_watch
            .found_now("s", vec!["10".into(), "11".into()], &host.workspace, &both);
        let said = Said {
            child_pending: false,
            state: "done".into(),
            kind: None,
            progress: None,
            app: "codex".into(),
            title: String::new(),
            msg: String::new(),
        };
        host.program_said("t", Some(said)).unwrap();
        let w = host.snapshot();
        let b = w.content["s"]
            .background
            .expect("the report must not clear it");
        assert_eq!((b.shells, b.jobs), (2, 1), "the job still runs: 在跑");
        assert_eq!(w.content["s"].turn, Turn::Completed);
        // The job ended: only the server is found, and the row says it was left.
        let server = HashMap::from([("11".to_owned(), seen(true, Some(18767)))]);
        host.shell_watch
            .found_now("s", vec!["11".into()], &host.workspace, &server);
        let w = host.snapshot();
        let b = w.content["s"].background.unwrap();
        assert_eq!((b.shells, b.jobs), (1, 0));
        assert_eq!(w.content["s"].shells[0].port, Some(18767));
        drop(host);
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn the_end_of_settling_is_announced_once() {
        let mut watch = watch_started(Duration::from_secs(1));
        assert!(!watch.just_settled());
        let mut watch_old = watch_started(SETTLE + Duration::from_secs(1));
        assert!(watch_old.just_settled());
        assert!(!watch_old.just_settled());
        watch.started = None;
        assert!(!watch.just_settled());
    }
    fn stored_shells(host: &mut Host, log: &Path, ids: &[&str]) {
        let mut session = crate::host::tests::session("s", 1, Some("t"), true);
        session.transcript = log.to_string_lossy().into_owned();
        host.workspace.agent_sessions = vec![session.into()];
        host.workspace.content.insert(
            "s".into(),
            Arc::new(Content {
                shells: ids
                    .iter()
                    .map(|id| ShellTask {
                        id: (*id).into(),
                        description: "wait".into(),
                        ..Default::default()
                    })
                    .collect(),
                background: Some(Background {
                    shells: ids.len() as u32,
                    ..Default::default()
                }),
                ..Default::default()
            }),
        );
        host.bind_process(std::process::id(), "t", "s");
    }

    #[test]
    fn a_failed_log_read_neither_announces_an_empty_result_nor_prevents_retry() {
        let (mut host, root) = crate::host::tests::fixture();
        let log = root.join("delayed.jsonl");
        stored_shells(&mut host, &log, &["b1"]);
        host.shell_watch = watch_started(Duration::from_secs(1));
        let lost = host.shells_lost();
        let (_, path, ids) = &lost[0];
        let writes = host.store.count_commits();
        let revision = host.workspace.revision;
        let shared = Arc::new(Mutex::new(host));
        assert!(recover_shells(&shared, "s", path, ids).is_err());
        {
            let host = lock(&shared).unwrap();
            assert!(host.shell_watch.job("s", "b1"), "not checked yet");
            assert_eq!(host.shells_lost(), lost);
            assert_eq!(host.workspace.revision, revision);
        }
        fs::write(log, "").unwrap();
        recover_shells(&shared, "s", path, ids).unwrap();
        let host = lock(&shared).unwrap();
        assert!(!host.shell_watch.job("s", "b1"));
        assert!(host.shells_lost().is_empty());
        assert_eq!(host.workspace.revision, revision + 1);
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        drop(host);
        drop(shared);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn a_partial_read_keeps_confirmed_commands_and_retries_only_what_is_missing() {
        let (mut host, root) = crate::host::tests::fixture();
        let log = root.join("s.jsonl");
        stored_shells(&mut host, &log, &["b1", "b2"]);
        let rows = |id| {
            serde_json::json!({"message":{"content":[
                {"type":"tool_use","id":"t1","name":"Bash","input":{"command":id}},
                {"type":"tool_result","tool_use_id":"t1","content":format!("with ID: {id}.")}
            ]}})
            .to_string()
        };
        fs::write(&log, rows("b1")).unwrap();
        fs::create_dir(root.join("s")).unwrap();
        let subs = root.join("s/subagents");
        fs::write(&subs, "").unwrap();
        let lost = host.shells_lost();
        let shared = Arc::new(Mutex::new(host));
        assert!(recover_shells(&shared, "s", &log, &lost[0].2).is_err());
        let retry = lock(&shared).unwrap().shells_lost();
        assert_eq!(retry[0].2, ["b2"]);
        fs::remove_file(&subs).unwrap();
        fs::create_dir(&subs).unwrap();
        fs::write(subs.join("agent.jsonl"), rows("b2")).unwrap();
        recover_shells(&shared, "s", &log, &retry[0].2).unwrap();
        assert_eq!(lock(&shared).unwrap().shell_targets()[0].2.len(), 2);
        drop(shared);
        fs::remove_dir_all(root).unwrap();
    }

    /// A host just restarted: the session's shell is alive and listed in the store, and
    /// the command is known only to the log. Undoing the search leaves `jobs` at 0, which
    /// is the session showing 等后台 under 要你处理 while its polling loop still runs.
    #[test]
    #[cfg_attr(windows, ignore = "测试直接起 /bin/sh，Windows 上没有")]
    fn a_job_still_running_when_the_host_restarts_stays_a_job() {
        let (mut host, root) = crate::host::tests::fixture();
        let command = "sleep 30; echo restart-4e1a";
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("eval '{command}'")])
            .spawn()
            .unwrap();
        let log = root.join("s.jsonl");
        let rows = [
            serde_json::json!({"message":{"content":[
                {"type":"tool_use","id":"t1","name":"Bash","input":{"command":command}}]}}),
            serde_json::json!({"message":{"content":[
                {"type":"tool_result","tool_use_id":"t1",
                 "content":"Command running in background with ID: b1. Output is"}]}}),
        ]
        .map(|r| r.to_string());
        fs::write(&log, rows.join("\n")).unwrap();
        stored_shells(&mut host, &log, &["b1"]);
        let jobs = |host: &Host| {
            let mut w = host.workspace.clone();
            host.overlay_shells(&mut w);
            w.content["s"].background.unwrap().jobs
        };
        assert!(host.shell_targets().is_empty(), "the restart lost it");
        assert_eq!(jobs(&host), 0);

        let lost = host.shells_lost();
        assert_eq!(lost.len(), 1);
        let (id, path, ids) = &lost[0];
        let shared = Arc::new(Mutex::new(host));
        recover_shells(&shared, id, path, ids).unwrap();
        let host = &mut *lock(&shared).unwrap();
        assert!(host.shells_lost().is_empty(), "read once on success");
        let targets = host.shell_targets();
        let looks: Vec<_> = targets.iter().map(|(_, p, t)| (*p, t.clone())).collect();
        let seen = shells::look(&looks).unwrap();
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_dir_all(&root);
        assert!(host.shell_watch.judge(&targets, &host.workspace, &seen));
        assert_eq!(jobs(host), 1);
    }
    /// The same restart, for a shell a subagent started: Claude Code lists it with the
    /// session's, but only the subagent's log has its command. Undoing the search of those
    /// logs leaves `jobs` at 0: 等后台 under 要你处理 while its tests still run.
    #[test]
    #[cfg_attr(windows, ignore = "测试直接起 /bin/sh，Windows 上没有")]
    fn a_job_a_subagent_started_stays_a_job_when_the_host_restarts() {
        let (mut host, root) = crate::host::tests::fixture();
        let command = "sleep 30; echo subagent-7c2d";
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("eval '{command}'")])
            .spawn()
            .unwrap();
        let log = root.join("s.jsonl");
        fs::write(
            &log,
            "{\"type\":\"user\",\"message\":{\"content\":\"hi\"}}\n",
        )
        .unwrap();
        let subagents = root.join("s/subagents");
        fs::create_dir_all(&subagents).unwrap();
        let rows = [
            serde_json::json!({"message":{"content":[
                {"type":"tool_use","id":"t1","name":"Bash","input":{"command":command}}]}}),
            serde_json::json!({"message":{"content":[
                {"type":"tool_result","tool_use_id":"t1",
                 "content":"Command running in background with ID: b1. Output is"}]}}),
        ]
        .map(|r| r.to_string());
        fs::write(subagents.join("agent-a1.jsonl"), rows.join("\n")).unwrap();
        stored_shells(&mut host, &log, &["b1"]);
        let lost = host.shells_lost();
        let (id, path, ids) = &lost[0];
        let shared = Arc::new(Mutex::new(host));
        recover_shells(&shared, id, path, ids).unwrap();
        let host = &mut *lock(&shared).unwrap();
        assert!(host.shells_lost().is_empty(), "read once on success");
        let targets = host.shell_targets();
        let looks: Vec<_> = targets.iter().map(|(_, p, t)| (*p, t.clone())).collect();
        let seen = shells::look(&looks).unwrap();
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_dir_all(&root);
        host.shell_watch.judge(&targets, &host.workspace, &seen);
        let mut w = host.workspace.clone();
        host.overlay_shells(&mut w);
        assert_eq!(w.content["s"].background.unwrap().jobs, 1);
    }
}
