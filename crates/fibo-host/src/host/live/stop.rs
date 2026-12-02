//! Graceful stop, with a transferable deadline for a pane that was closed.
use super::*;
use fibo_platform::{inspect, process};
use std::time::{SystemTime, UNIX_EPOCH};

/// Long enough for an Agent to save its conversation on hangup.
pub(super) const HANGUP_GRACE: Duration = Duration::from_secs(5);

struct Group {
    id: i32,
    members: Vec<(u32, u64)>,
}

pub(in crate::host) struct Closing {
    pub handed: HandedClose,
    cancelled: AtomicBool,
}

impl Closing {
    pub fn new(handed: HandedClose) -> Self {
        Self {
            handed,
            cancelled: AtomicBool::new(false),
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

struct CloseGuard {
    host: std::sync::Weak<Mutex<Host>>,
    state: Arc<Closing>,
}

/// Hang up a terminal's shell and foreground group. Whatever remains after the
/// grace period is killed. An already drained terminal has nothing to stop.
pub(in crate::host) fn stop_terminal(terminal: &LiveTerminal) -> io::Result<()> {
    stop_terminal_guarded(terminal, process::hang_up_group, None)
}

#[cfg(test)]
pub(super) fn stop_terminal_with(
    terminal: &LiveTerminal,
    hang_up: impl Fn(i32) -> io::Result<()>,
) -> io::Result<()> {
    stop_terminal_guarded(terminal, hang_up, None)
}

pub(in crate::host) fn stop_closed_terminal(
    host: &mut Host,
    id: &str,
    terminal: &LiveTerminal,
    started_micros: Option<u64>,
) -> io::Result<()> {
    let deadline_ms = now_ms().saturating_add(HANGUP_GRACE.as_millis() as u64);
    let guard = close_guard(
        host,
        id,
        HandedClose {
            started_micros,
            deadline_ms,
        },
    );
    stop_terminal_guarded(terminal, process::hang_up_group, Some(guard))
}

pub(in crate::host) fn resume_closed_terminal(
    host: &mut Host,
    id: &str,
    pid: u32,
    closing: HandedClose,
) -> io::Result<()> {
    let Some(started) = closing.started_micros else {
        return Ok(());
    };
    if host.workspace.terminal_tab(id).is_some() {
        return Ok(());
    }
    let Some(terminal) = host.terminals.get(id).cloned() else {
        return Ok(());
    };
    if let Some((shell, groups)) = terminal_groups(&terminal)? {
        // Validate the shell after reading the group membership. A reused PID
        // cannot turn those readings into evidence about the original terminal.
        if inspect::started_micros(pid) == Some(started) {
            let guard = close_guard(host, id, closing);
            // The previous host already sent the hangup. Continue only its kill timer.
            queue_kill(&terminal, shell, groups, Some(guard));
        }
    }
    Ok(())
}

fn close_guard(host: &mut Host, id: &str, closing: HandedClose) -> CloseGuard {
    let state = Arc::new(Closing::new(closing));
    if let Some(previous) = host.closed.insert(id.to_owned(), Arc::clone(&state)) {
        previous.cancel();
    }
    CloseGuard {
        host: host.myself.clone(),
        state,
    }
}

fn stop_terminal_guarded(
    terminal: &LiveTerminal,
    hang_up: impl Fn(i32) -> io::Result<()>,
    close: Option<CloseGuard>,
) -> io::Result<()> {
    let Some((shell, groups)) = terminal_groups(terminal)? else {
        return Ok(());
    };
    let mut error = None;
    for group in &groups {
        if let Err(e) = hang_up(group.id) {
            error.get_or_insert(e);
        }
    }
    queue_kill(terminal, shell, groups, close);
    error.map_or(Ok(()), Err)
}

fn terminal_groups(terminal: &LiveTerminal) -> io::Result<Option<(i32, Vec<Group>)>> {
    let live = lock(terminal)?;
    if live.exited && live.drained {
        return Ok(None);
    }
    let shell = live.pid as i32;
    let foreground = live
        .master
        .foreground_group()
        .filter(|&group| group != shell);
    drop(live);
    let groups = std::iter::once(shell)
        .chain(foreground)
        .map(|id| Group {
            id,
            members: process::group_members(id)
                .into_iter()
                .filter_map(|pid| inspect::started_micros(pid).map(|at| (pid, at)))
                .collect(),
        })
        .collect();
    Ok(Some((shell, groups)))
}

fn queue_kill(terminal: &LiveTerminal, shell: i32, groups: Vec<Group>, close: Option<CloseGuard>) {
    let delay = close.as_ref().map_or(HANGUP_GRACE, |guard| {
        let remaining = guard.state.handed.deadline_ms.saturating_sub(now_ms());
        Duration::from_millis(remaining).min(HANGUP_GRACE)
    });
    let weak = Arc::downgrade(terminal);
    thread::spawn(move || {
        thread::sleep(delay);
        // Keep re-placement (or a second close after that) from racing the old timer.
        let shared = close.as_ref().and_then(|guard| guard.host.upgrade());
        let host = shared.as_ref().and_then(|shared| lock(shared).ok());
        if let Some(guard) = &close {
            if host.is_none() || guard.state.cancelled.load(Ordering::Relaxed) {
                return;
            }
        }
        let terminal = weak.upgrade();
        let live = terminal.as_ref().and_then(|terminal| lock(terminal).ok());
        for group in groups {
            // HUP can end the leader and detach the PTY while a child survives.
            // Match an original member even when the group leader has gone.
            let same_group = has_original_member(group.id, &group.members);
            let still_attached = live.as_ref().is_some_and(|live| {
                (group.id == shell && !live.exited)
                    || Some(group.id) == live.master.foreground_group()
            });
            if same_group || (close.is_none() && still_attached) {
                if let Err(e) = process::kill_group(group.id) {
                    eprintln!("kill closed terminal's group {}: {e}", group.id);
                }
            }
        }
    });
}

pub(super) fn has_original_member(group: i32, members: &[(u32, u64)]) -> bool {
    process::group_members(group).into_iter().any(|pid| {
        members
            .iter()
            .any(|&(original, at)| pid == original && inspect::started_micros(pid) == Some(at))
    })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}
