//! What each agent is doing beyond its log: recognition status pushed to viewers,
//! process refresh, registry watch, quiet-screen questions, official status and the
//! probe after a submission.
use super::*;
use fibo_platform::local;

pub(super) fn recognition_status(host: &Host) -> RecognitionStatus {
    let mut status = host.recognition.clone();
    let (ps, lsof) = crate::recognition::probe_counts();
    status.metrics.ps_spawns = ps;
    status.metrics.lsof_spawns = lsof;
    status.brief = true;
    status.brief_all = true;
    status
}
pub(super) fn publish_recognition(
    shared: &Shared,
    index: &crate::log_index::Index,
    phase: RecognitionPhase,
    detail: &str,
    scopes: &[std::path::PathBuf],
) -> io::Result<()> {
    let unread = index.unread()?;
    let mut host = lock(shared)?;
    let scope_names = scopes
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let changed = host.recognition.phase != phase
        || host.recognition.detail != detail
        || host.recognition.scopes != scope_names
        || host.recognition.unread_logs != unread;
    host.recognition.phase = phase;
    host.recognition.detail = detail.into();
    host.recognition.scopes = scope_names;
    host.recognition.unread_logs = unread;
    host.recognition.metrics.directories = index.counts.directories;
    host.recognition.metrics.log_opens = index.counts.opens;
    host.recognition.metrics.log_bytes = index.counts.bytes;
    host.recognition.metrics.index_writes = index.counts.writes;
    if changed {
        let payload = Arc::new(
            serde_json::to_vec(&Reply::Recognition(recognition_status(&host)))
                .map_err(io::Error::other)?,
        );
        offer_recognition(&mut host, payload);
    }
    Ok(())
}
/// Queues a status for every window. Each status is a whole snapshot, so a window that
/// falls behind is marked lagged and later sent the current one; cutting it would show
/// 「后台连接断开」 for a window that is only busy. Only a window that left is dropped.
pub(super) fn offer_recognition(host: &mut Host, payload: Arc<Vec<u8>>) {
    host.recognition_subscribers
        .retain(|_, subscriber| subscriber.offer((CONTROL, payload.clone())));
}
/// The status a lagged window needs, taken under the host lock with its stale queue
/// emptied: those statuses are older than this one.
fn resync_recognition(
    shared: &Shared,
    connection: u64,
    rx: &std::sync::mpsc::Receiver<Frame>,
) -> io::Result<Arc<Vec<u8>>> {
    let host = lock(shared)?;
    while rx.try_recv().is_ok() {}
    if let Some(s) = host.recognition_subscribers.get(&connection) {
        s.lagged.store(false, Ordering::Release);
    }
    let mut status = recognition_status(&host);
    status.workspace_revision = host.workspace.revision;
    Ok(Arc::new(
        serde_json::to_vec(&Reply::Recognition(status)).map_err(io::Error::other)?,
    ))
}
pub(super) fn watch_recognition(
    mut stream: local::Stream,
    shared: Shared,
    connection: u64,
) -> io::Result<()> {
    // A window that stops reading for a while is marked lagged, not cut by the
    // connection's write timeout; one that goes away fails the write at once.
    stream.set_write_timeout(None)?;
    let (tx, rx) = sync_channel::<Frame>(16);
    let lagged = Arc::<AtomicBool>::default();
    {
        let mut host = lock(&shared)?;
        let payload = Arc::new(
            serde_json::to_vec(&Reply::Recognition(recognition_status(&host)))
                .map_err(io::Error::other)?,
        );
        tx.send((CONTROL, payload)).map_err(io::Error::other)?;
        host.recognition_subscribers.insert(
            connection,
            Subscriber {
                tx,
                socket: stream.try_clone()?,
                lagged: Arc::clone(&lagged),
            },
        );
    }
    let mut writer = stream.try_clone()?;
    let weak = Arc::downgrade(&shared);
    thread::spawn(move || {
        while let Ok((kind, bytes)) = rx.recv() {
            if write_frame(&mut writer, kind, &bytes).is_err() {
                break;
            }
            if lagged.load(Ordering::Acquire) {
                let Some(shared) = weak.upgrade() else { break };
                let Ok(current) = resync_recognition(&shared, connection, &rx) else {
                    break;
                };
                if write_frame(&mut writer, CONTROL, &current).is_err() {
                    break;
                }
            }
        }
        let _ = writer.shutdown(std::net::Shutdown::Both);
    });
    // A blocked read observes client disconnect without a heartbeat/timer.
    let result = read_frame(&mut stream);
    lock(&shared)?.recognition_subscribers.remove(&connection);
    let _ = stream.shutdown(std::net::Shutdown::Both);
    result.map(|_| ())
}

pub(super) fn refresh_agents(
    shared: &Shared,
    transcripts: &[crate::recognition::Transcript],
) -> io::Result<()> {
    let (workspace, watched) = {
        let host = lock(shared)?;
        let watched: std::collections::HashSet<String> = host
            .agent_pids
            .values()
            .map(|p| p.session.clone())
            .collect();
        (host.workspace.clone(), watched)
    };
    let mut processes = crate::recognition::processes(&workspace)?;
    crate::recognition::name_by_pid(&workspace, &mut processes, &watched);
    let files = crate::recognition::open_transcripts(&workspace, &processes)?;
    let mut host = lock(shared)?;
    let mut next = host.workspace.clone();
    crate::recognition::reconcile(&mut next, transcripts, &processes, &files)?;
    // A conversation this host resumed in a terminal is the one its CLI runs there, once
    // that CLI shows its input.
    let shown = super::launch_probe::shown(&host);
    let argv = |pid| fibo_platform::inspect::argv(pid).unwrap_or_default();
    let live = crate::recognition::launched::Live {
        shown: &shown,
        argv: &argv,
    };
    let scan = crate::recognition::launched::resume(&mut next, transcripts, &processes, &live);
    let mut new_starts = Vec::new();
    for crate::recognition::launched::ResumeOwner {
        pid,
        terminal,
        shadowed,
    } in scan.owners
    {
        let Some(start) = host.workspace.agent_starts.get(&terminal).cloned() else {
            continue;
        };
        match host.started_clis.entry(pid) {
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                if entry.get().owns(&terminal, &start) {
                    entry.get_mut().shadowed = shadowed;
                }
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(super::launch_probe::StartedCli {
                    terminal,
                    start,
                    shadowed,
                });
                new_starts.push(pid);
            }
        }
    }
    for terminal in scan.absent {
        let Some(start) = next.agent_starts.get(&terminal) else {
            continue;
        };
        // The process snapshot must be for the same saved pair, rather than for
        // a new attempt made while the scan ran. A live watch handles its own exit.
        if workspace.agent_starts.get(&terminal) == Some(start)
            && super::launch_probe::shows_another(&workspace, &terminal, start)
            && !host
                .started_clis
                .values()
                .any(|owner| owner.owns(&terminal, start))
        {
            next.agent_starts.remove(&terminal);
        }
    }
    crate::recognition::record_launch(&mut next, &processes);
    if next.agent_sessions != host.workspace.agent_sessions
        || next.agent_launch != host.workspace.agent_launch
        || next.agent_starts != host.workspace.agent_starts
    {
        host.commit(next)?;
    }
    let observed = host.observe_processes(&processes, &files);
    for pid in new_starts {
        // A nested CLI can keep an exact resume process out of the UI's process
        // watches. Its exit still ends the start, without making it a UI target.
        if !host.started_clis.contains_key(&pid)
            || host.agent_pids.contains_key(&pid)
            || host.unbound_pids.contains_key(&pid)
            || host.unrecorded_pids.contains_key(&pid)
        {
            continue;
        }
        if let Some(exits) = &host.exits {
            match exits.watch(pid) {
                Ok(true) => (),
                Ok(false) => host.agent_exited(pid)?,
                Err(error) => {
                    host.started_clis.remove(&pid);
                    return Err(error);
                }
            }
        }
    }
    observed
}
/// A process found before its CLI registered it stays unidentified until something else
/// changes; the registry changing is that moment. Event-driven, like the log watch.
pub(super) fn watch_registries(shared: &Shared, roots: &[(Agent, std::path::PathBuf)]) {
    let paths: Vec<_> = roots
        .iter()
        .filter_map(|(agent, root)| crate::agents::adapter(*agent).registry(root))
        .collect();
    if paths.is_empty() {
        return;
    }
    // Reopening a watcher does not prove it delivered an event, and receiving
    // an event does not prove the corresponding identification succeeded.
    let mut opening = WorkerHealth::new(shared, HostWorker::RegistryWatch);
    let mut events = WorkerHealth::new(shared, HostWorker::RegistryEvents);
    let mut refresh = WorkerHealth::new(shared, HostWorker::RegistryRefresh);
    let shared = shared.clone();
    thread::spawn(move || {
        let mut retry = SUBSCRIPTION_RETRY_MIN;
        loop {
            let started = Instant::now();
            let result = (|| -> io::Result<()> {
                let watch = opening.observe(fibo_platform::file_watch::Watch::start(
                    &paths,
                    fibo_platform::file_watch::Watch::current_id(),
                ))?;
                loop {
                    events.observe(watch.rx.recv().map_err(io::Error::other))?;
                    // One identification per burst; a continuous writer cannot extend it.
                    let deadline = std::time::Instant::now() + Duration::from_millis(200);
                    for _ in 0..63 {
                        let left = deadline.saturating_duration_since(std::time::Instant::now());
                        if watch.rx.recv_timeout(left).is_err() {
                            break;
                        }
                    }
                    // A failed identification waits for the next registry change; only a
                    // broken watch restarts this thread's loop.
                    if let Err(error) = refresh.observe(refresh_registered(&shared)) {
                        log::warn!("Agent registry refresh failed: {error}");
                    }
                }
            })();
            let Err(error) = result else { return };
            if started.elapsed() > SUBSCRIPTION_RETRY_MAX {
                retry = SUBSCRIPTION_RETRY_MIN;
            }
            log::warn!("Agent registry watch stopped, retrying in {retry:?}: {error}");
            thread::sleep(retry);
            retry = (retry * 2).min(SUBSCRIPTION_RETRY_MAX);
        }
    });
}
pub(super) fn refresh_registered(shared: &Shared) -> io::Result<()> {
    let transcripts = {
        let host = lock(shared)?;
        if host
            .workspace
            .terminals
            .iter()
            .all(|t| t.state != ProcessState::Running)
        {
            return Ok(());
        }
        host.transcripts.clone()
    };
    refresh_agents(shared, &all_transcripts(&transcripts)?)
}
/// Every known transcript, read after the host lock is let go.
pub(super) fn all_transcripts(
    reader: &Mutex<crate::log_index::Index>,
) -> io::Result<Vec<crate::recognition::Transcript>> {
    reader
        .lock()
        .map_err(|_| io::Error::other("transcript reader lock poisoned"))?
        .cached()
}
pub(super) const SCREEN_QUIET: Duration = Duration::from_secs(1);
/// How often a screen with output flowing is read for a working line.
pub(super) const SCREEN_BUSY_EVERY: Duration = Duration::from_secs(1);
/// A fresh hook-reported dialog is not vetoed by the screen yet: it may still be drawing.
pub(super) const RECONCILE_HOLD: Duration = Duration::from_secs(5);
/// At most one `claude agents --json` per session in this window.
pub(super) const RECONCILE_EVERY: Duration = Duration::from_secs(5);
/// How often a subagent's dialog on a parent is looked at again. Neither log has to move for
/// it to end (`CHILD_FRESH`), and its screen need not change, so nothing else would ask.
pub(super) const CHILD_DIALOG_EVERY: u64 = 30;
/// Menus the user opens appear right after a keystroke; an agent's question does not.
pub(super) const INPUT_SETTLE: Duration = Duration::from_secs(3);

/// The screen was read, then the user answered before this check took the host's lock: the
/// question it shows is already answered, so it may not be set waiting again. Input clears
/// the wait before its acknowledgement, and the screen still shows the prompt until the CLI
/// redraws, so without this a busy machine put an answered approval back (CI, 11-19).
pub(super) fn answered_since(waiting: bool, answered: Option<Instant>, read_at: Instant) -> bool {
    waiting && answered.is_some_and(|at| at >= read_at)
}

impl Host {
    /// A process probe (including after handoff) may be the only observation of an
    /// idle pane. Later a banner can appear or disappear without changing its title.
    pub(super) fn read_title_hint(
        &mut self,
        id: &str,
        runtime: Agent,
        settled: Option<&str>,
    ) -> io::Result<bool> {
        let adapter = crate::agents::adapter(runtime);
        let hint = if let Some(live) = self.terminals.get(id) {
            let live = lock(live)?;
            let screen;
            let tail = match (adapter.cloud_title(&live.title), settled) {
                (None, Some(_)) => return Ok(false),
                (None, None) => "",
                // A spinner changes many times per second. It also supersedes a
                // previous turn's banner that hasn't scrolled away yet.
                (Some(_), _) if adapter.title_busy(&live.title) == Some(true) => "",
                (Some(_), Some(tail)) => tail,
                (Some(_), None) => {
                    screen = live.vt.tail_text(usize::from(live.rows))?;
                    &screen
                }
            };
            adapter.title_status(&live.title, tail)
        } else {
            adapter.title_status("", "")
        };
        Ok(hint.is_some_and(|hint| self.hint(id, hint)))
    }
}

/// Returns when to look again, if the user typed too recently to attribute the prompt.
pub(super) fn check_screen_wait(
    terminal: &LiveTerminal,
    shared: &Shared,
    id: &str,
) -> io::Result<Option<Instant>> {
    // The same PTY may have been rebound while the screen rules ran.
    let binding = |host: &Host| {
        host.workspace.current_agent(id).map(|s| {
            (
                s.id.clone(),
                host.workspace.current_turn(&s.id).map(str::to_owned),
                host.run_token(id).map(str::to_owned),
                s.runtime,
            )
        })
    };
    let host = lock(shared)?;
    if !host
        .terminals
        .get(id)
        .is_some_and(|t| Arc::ptr_eq(t, terminal))
    {
        return Ok(None);
    }
    let original = binding(&host);
    drop(host);
    let (tail, input_at, read_at) = {
        let live = lock(terminal)?;
        if live.exited {
            return Ok(None);
        }
        let tail = live.vt.tail_text(usize::from(live.rows))?;
        (tail, live.input_at, Instant::now())
    };
    let agent = original.as_ref().map(|(_, _, _, runtime)| *runtime);
    let rules = agent.map_or_else(
        crate::screen_rules::default_rules,
        crate::screen_rules::rules,
    );
    let mut seen = crate::screen_rules::explain(rules, &tail);
    let settle = input_at.map(|at| at + INPUT_SETTLE);
    if let Some(settle) =
        settle.filter(|at| agent.is_some() && seen.waiting() && *at > Instant::now())
    {
        // A different live Codex follow-up after navigation cannot be the
        // previous frame. Don't hide the next question for three seconds.
        let next_question = wait::async_prompt(&seen)
            && !seen.display_only()
            && lock(shared)?
                .waits
                .get(id)
                .and_then(|w| w.hidden.as_deref())
                .is_some_and(|old| Some(old) != seen.question());
        if !next_question {
            return Ok(Some(settle));
        }
    }
    if seen.approval().is_some() || crate::screen_plan::requires_context(&seen) {
        let context = lock(terminal)?.vt.tail_text(400)?;
        approval::bind_context(&mut seen, &context)?;
    }
    let mut host = lock(shared)?;
    if !host
        .terminals
        .get(id)
        .is_some_and(|t| Arc::ptr_eq(t, terminal))
    {
        return Ok(None);
    }
    if original != binding(&host) || host.waits.get(id).is_some_and(|w| w.changed > read_at) {
        return Ok(Some(Instant::now() + SCREEN_QUIET));
    }
    host.read_first_asks(id, &tail)?;
    if agent.is_none() {
        if let Some(&runtime) = host.recognition.terminal_agents.get(id) {
            if host.read_title_hint(id, runtime, Some(&tail))? {
                host.publish_status()?;
            }
        }
        if !host.screen_waits.get(id).is_some_and(|e| e.waiting()) {
            return Ok(None);
        }
    }
    if answered_since(
        seen.waiting(),
        host.screen_answered.get(id).copied(),
        read_at,
    ) {
        return Ok(Some(Instant::now() + INPUT_SETTLE));
    }
    // The last frame of a finished turn has no working line; it is read here, once still.
    host.screen_busy(id, &tail)?;
    host.screen_background(id, &tail)?;
    let seen = host.workspace.current_agent(id).is_some().then_some(seen);
    let veto = !seen.as_ref().is_some_and(|e| e.waiting());
    if let Some(seen) = &seen {
        let before = host.screen_waits.get(id).and_then(|e| e.question());
        wait_log::waiting(before, id, host.workspace.current_agent(id), seen, &tail);
    }
    let approval = seen.as_ref().is_some_and(|s| s.blocks_chat_input());
    host.set_screen_wait(id, seen)?;
    host.http_ask_read(shared, id, approval)?;
    if !veto {
        return Ok(None);
    }
    // A dialog the hooks or the log reported but the screen no longer shows, or a prompt
    // the log never recorded or never answered (taken back with Esc): ask the CLI.
    let Some(session) = host.workspace.current_agent(id).cloned() else {
        return Ok(None);
    };
    // A spinning title or a ticking working line is a turn that runs: nothing to ask.
    let still = !host.title_busy.contains_key(id) && !host.screen_busy.contains_key(id);
    use crate::content::prompt_unread as prompt;
    let held = match host.workspace.content.get(&session.id) {
        Some(c) if c.turn == fibo_core::content::Turn::Waiting => {
            c.signal_at + RECONCILE_HOLD.as_secs()
        }
        Some(c) if prompt::prompt_unread(c) => c.signal_at + prompt::PROMPT_UNREAD_HOLD,
        Some(c) if still && prompt::prompt_unanswered(c) => prompt::ask_after(c),
        _ => return Ok(None),
    };
    let now = fibo_core::content::now();
    if held > now {
        return Ok(Some(Instant::now() + Duration::from_secs(held - now)));
    }
    Ok(host.reconcile(shared, vec![session]))
}

impl Host {
    /// The process a session's CLI runs as, to ask that CLI about it. Evidence names it
    /// (`agent_pids`); until then, the only process of that CLI in its pane. A host that
    /// just took over checks each bound pane's screen before it has asked a bare `claude`
    /// which conversation it runs, and an idle one draws nothing to be checked again.
    pub(super) fn cli_pid(&self, s: &AgentSession) -> Option<u32> {
        let named = self.agent_pids.iter().find(|(_, p)| p.session == s.id);
        named.map(|(pid, _)| *pid).or_else(|| {
            let terminal = s.terminal.as_ref()?;
            let shell = self
                .workspace
                .terminals
                .iter()
                .find(|t| &t.id == terminal)?
                .pid?;
            crate::recognition::pane_cli(shell, s.runtime)
                .filter(|pid| !self.agent_pids.contains_key(pid))
        })
    }
}

pub(super) fn apply_official(
    shared: &Shared,
    index: &crate::log_index::Index,
    due: &[(AgentSession, Option<u32>)],
) -> io::Result<()> {
    // Only CLIs whose adapter has an official status ask; the others rely on logs and screens.
    let mut found: Vec<(&AgentSession, crate::content::Official)> = Vec::new();
    let mut errors = Vec::new();
    // Each CLI's last outcome, shown in the app's recognition notice until one succeeds.
    let mut outcomes: Vec<(&str, Option<String>)> = Vec::new();
    for agent in Agent::all() {
        let mine: Vec<_> = due.iter().filter(|(s, _)| s.runtime == agent).collect();
        if mine.is_empty() {
            continue;
        }
        let Some((asked, result)) = crate::agents::adapter(agent).official(&mine) else {
            continue;
        };
        match result {
            Ok(statuses) => {
                found.extend(
                    statuses
                        .into_iter()
                        .filter_map(|(i, status)| Some((&mine.get(i).copied()?.0, status))),
                );
                outcomes.push((agent.key(), None));
            }
            Err(e) => {
                errors.push(format!("{asked}: {e}"));
                outcomes.push((agent.key(), Some(e.to_string())));
            }
        }
    }
    let mut prev_content: HashMap<&str, Option<Arc<Content>>> = {
        let mut host = lock(shared)?;
        let before = host.recognition.official.clone();
        for (cli, error) in outcomes {
            match error {
                Some(e) => host.recognition.official.insert(
                    cli.into(),
                    format!("{cli} 官方状态查询不可用，已改为只看日志和画面：{e}"),
                ),
                None => host.recognition.official.remove(cli),
            };
        }
        if host.recognition.official != before {
            host.publish_status()?;
        }
        due.iter()
            .map(|(s, _)| (s.id.as_str(), host.workspace.content.get(&s.id).cloned()))
            .collect()
    };
    let mut cards: Vec<(&AgentSession, Option<Content>)> = Vec::new();
    for (session, _) in due {
        let status = found
            .iter()
            .find(|(s, _)| s.id == session.id)
            .map(|(_, status)| status);
        let polled = index.official(
            session.runtime,
            &session.cli_session_id,
            &session.transcript,
            status,
        )?;
        if !polled {
            continue;
        }
        let card = index.card_for(
            session.runtime,
            &session.cli_session_id,
            &session.transcript,
        )?;
        cards.push((session, card));
    }
    if !cards.is_empty() {
        for attempt in 0..3 {
            let mut host = lock(shared)?;
            if attempt < 2 {
                let mut stale = Vec::new();
                for (i, (session, _)) in cards.iter().enumerate() {
                    let now_content = host.workspace.content.get(&session.id).cloned();
                    let changed = prev_content
                        .get(session.id.as_str())
                        .is_some_and(|prev| match (prev, &now_content) {
                            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                            (None, None) => false,
                            _ => true,
                        });
                    if changed {
                        stale.push((i, now_content));
                    }
                }
                if !stale.is_empty() {
                    drop(host);
                    for (i, now_content) in stale {
                        let session = cards[i].0;
                        cards[i].1 = index.card_for(
                            session.runtime,
                            &session.cli_session_id,
                            &session.transcript,
                        )?;
                        prev_content.insert(session.id.as_str(), now_content);
                    }
                    continue;
                }
            }
            let mut next = host.workspace.clone();
            let mut changed = false;
            for (session, card) in cards {
                if !next.agent_sessions.iter().any(|current| {
                    current.id == session.id && current.transcript == session.transcript
                }) {
                    continue;
                }
                if let Some(card) = card {
                    changed = true;
                    next.content
                        .insert(session.id.clone(), std::sync::Arc::new(card));
                }
            }
            if changed {
                host.commit(next)?;
            }
            break;
        }
    }
    match errors.is_empty() {
        true => Ok(()),
        false => Err(io::Error::other(errors.join("; "))),
    }
}

/// An Enter reached this terminal: remember when (screen recognition pairs a new
/// conversation with the latest ones) and look for the Agent it may have started.
pub(super) fn record_submission(shared: &Shared, terminal: &str) -> io::Result<()> {
    {
        let mut host = lock(shared)?;
        // Enter at a shell prompt can start a CLI. It cannot also be a prompt to
        // that CLI, even if another pane in this folder just submitted a turn.
        let pending = host.recognition.terminal_agents.get(terminal).copied();
        if pending.is_some() || host.workspace.current_agent(terminal).is_some() {
            note_submission(&mut host, terminal);
        }
        // A shared writer may still hold this unbound pane's idle log open.
        // Wake the watch to register it even without a directory event.
        if pending.is_some_and(|agent| crate::agents::adapter(agent).outside_pty()) {
            if let Some(events) = &host.log_events {
                events.file(std::path::PathBuf::new());
            }
        }
    }
    probe_after_submission(shared, terminal)
}

pub(super) fn note_submission(host: &mut Host, terminal: &str) {
    let submits = host.submits.entry(terminal.to_owned()).or_default();
    submits.push_back(fibo_core::content::now());
    if submits.len() > 8 {
        submits.pop_front();
    }
}

pub(super) fn probe_after_submission(shared: &Shared, terminal: &str) -> io::Result<()> {
    let mut host = lock(shared)?;
    if host.workspace.current_agent(terminal).is_some()
        || !host.input_probes.insert(terminal.into())
    {
        return Ok(());
    }
    let shared = shared.clone();
    let terminal = terminal.to_owned();
    thread::spawn(move || {
        // One startup grace after user Enter, not periodic process or filesystem polling.
        thread::sleep(Duration::from_millis(500));
        let result = (|| -> io::Result<()> {
            let transcripts = {
                let mut host = lock(&shared)?;
                host.input_probes.remove(&terminal);
                if host.workspace.current_agent(&terminal).is_some() {
                    return Ok(());
                }
                host.transcripts.clone()
            };
            refresh_agents(&shared, &all_transcripts(&transcripts)?)?;
            Ok(())
        })();
        if let Err(e) = result {
            log::info!("Agent startup identification: {e}");
        }
    });
    Ok(())
}

#[cfg(test)]
#[path = "status_answer_tests.rs"]
mod answer_tests;
