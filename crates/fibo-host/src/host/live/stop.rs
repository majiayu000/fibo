//! Graceful stop, with a transferable deadline for a pane that was closed.
use super::*;
use fibo_platform::{inspect, process};
use std::time::{SystemTime, UNIX_EPOCH};

/// Long enough for an Agent to save its conversation on hangup.
pub(super) const HANGUP_GRACE: Duration = Duration::from_secs(5);

pub(in crate::host) struct Closing {
    pub handed: HandedClose,
    armed: AtomicBool,
    request: std::sync::OnceLock<RequestId>,
}

impl Closing {
    pub fn new(handed: HandedClose) -> Self {
        let armed = handed.groups.iter().any(|group| !group.members.is_empty());
        Self {
            handed,
            armed: AtomicBool::new(armed),
            request: std::sync::OnceLock::new(),
        }
    }

    pub fn armed(&self) -> bool {
        self.armed.load(Ordering::Relaxed)
    }

    pub fn request(&self) -> Option<&RequestId> {
        self.request.get()
    }

    pub fn bind_request(&self, request: &RequestId) {
        let _ = self.request.set(request.clone());
    }

    pub fn cancel(&self) {
        self.armed.store(false, Ordering::Relaxed);
    }
}

/// Hang up a terminal's shell and foreground group. Whatever remains after the
/// grace period is killed. An already drained terminal has nothing to stop.
pub(in crate::host) fn stop_terminal(terminal: &LiveTerminal) -> io::Result<()> {
    stop_terminal_with(terminal, process::hang_up_group)
}

pub(super) fn stop_terminal_with(
    terminal: &LiveTerminal,
    hang_up: impl Fn(i32) -> io::Result<()>,
) -> io::Result<()> {
    let Some((shell, groups)) = terminal_groups(terminal)? else {
        return Ok(());
    };
    lock(terminal)?.hung_up = true;
    let result = hang_up_groups(&groups, |group| hang_up(group.id));
    let weak = Arc::downgrade(terminal);
    thread::spawn(move || {
        thread::sleep(HANGUP_GRACE);
        let terminal = weak.upgrade();
        let live = terminal.as_ref().and_then(|terminal| lock(terminal).ok());
        for group in groups {
            let still_attached = live.as_ref().is_some_and(|live| {
                (group.id == shell && !live.exited)
                    || Some(group.id) == live.master.foreground_group()
            });
            if still_attached || has_original_member(group.id, &group.members) {
                force_stop(group.id);
            }
        }
    });
    result
}

pub(in crate::host) fn prepare_close(
    id: &str,
    terminal: &LiveTerminal,
    started_micros: Option<u64>,
) -> io::Result<Option<HandedClose>> {
    let Some(expected) = started_micros else {
        return Ok(None);
    };
    let Some((shell, groups)) = terminal_groups(terminal)? else {
        return Ok(None);
    };
    let pid = shell as u32;
    // A shell may leave during the scan, but its original birth must have
    // anchored the snapshot before the rest of the group can be stopped.
    let anchored = groups
        .iter()
        .any(|group| group.id == shell && group.members.contains(&(pid, expected)));
    if !anchored || inspect::started_micros(pid).is_some_and(|current| current != expected) {
        return Err(io::Error::other(t!("原终端未连接，无法确认停止")));
    }
    let plan = HandedClose {
        terminal: id.into(),
        groups,
        deadline_ms: close_deadline(),
    };
    Ok(plan
        .groups
        .iter()
        .any(|group| !group.members.is_empty())
        .then_some(plan))
}

pub(in crate::host) fn dispatch_close(
    host: &mut Host,
    closing: HandedClose,
    request: Option<&RequestId>,
) -> io::Result<()> {
    if let Some(terminal) = host.terminals.get(&closing.terminal) {
        lock(terminal)?.hung_up = true;
    }
    // The sender waits a full grace period from HUP. On restart the conservative
    // deadline saved with the layout is the only clock that survived.
    let outcome = hang_up_groups(&closing.groups, |group| {
        if has_original_member(group.id, &group.members) {
            process::hang_up_group(group.id)
        } else {
            Ok(())
        }
    });
    arm_close(host, closing, request, HANGUP_GRACE);
    outcome
}

pub(in crate::host) fn mark_ended_close(host: &mut Host, id: &str) {
    host.closed.entry(id.into()).or_insert_with(|| {
        Arc::new(Closing::new(HandedClose {
            terminal: id.into(),
            groups: vec![],
            deadline_ms: 0,
        }))
    });
}

fn close_deadline() -> u64 {
    now_ms().saturating_add(HANGUP_GRACE.as_millis() as u64)
}

pub(in crate::host) fn resume_closed_terminal(
    host: &mut Host,
    closing: HandedClose,
    request: Option<&RequestId>,
) -> bool {
    let eligible = host.workspace.terminal_tab(&closing.terminal).is_none()
        && closing
            .groups
            .iter()
            .any(|group| has_original_member(group.id, &group.members));
    if eligible {
        // A retry can arrive while the original timer is still armed. Do not
        // replace it or restart the grace period.
        if let Some(state) = host
            .closed
            .get(&closing.terminal)
            .filter(|state| state.armed() && state.handed == closing)
        {
            if let Some(request) = request {
                state.bind_request(request);
            }
            return true;
        }
        // HUP may already have gone out. Resume only the recorded deadline.
        let remaining = closing.deadline_ms.saturating_sub(now_ms());
        let delay = Duration::from_millis(remaining).min(HANGUP_GRACE);
        arm_close(host, closing, request, delay);
        return true;
    }
    if let Some(request) = request {
        if let Err(error) = host.store.forget_close_plan(request, &closing) {
            log::warn!("discard inactive close timer: {error}");
        }
    }
    false
}

fn arm_close(host: &mut Host, closing: HandedClose, request: Option<&RequestId>, delay: Duration) {
    let id = closing.terminal.clone();
    let state = Arc::new(Closing::new(closing));
    if let Some(request) = request {
        state.bind_request(request);
    }
    if let Some(previous) = host.closed.insert(id, Arc::clone(&state)) {
        previous.cancel();
    }
    if !state.armed() {
        return;
    }
    let shared = host.myself.clone();
    thread::spawn(move || {
        thread::sleep(delay);
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let Ok(mut host) = lock(&shared) else {
            return;
        };
        // Re-placement and a newer close both cancel the old timer under this lock.
        if state.armed() {
            for group in &state.handed.groups {
                if has_original_member(group.id, &group.members) {
                    force_stop(group.id);
                }
            }
            if let Some(request) = state.request() {
                if let Err(error) = host.store.forget_close_plan(request, &state.handed) {
                    log::warn!("finish close timer: {error}");
                }
            }
            state.cancel();
            release_ended(&mut host);
        }
    });
}

fn terminal_groups(terminal: &LiveTerminal) -> io::Result<Option<(i32, Vec<HandedStopGroup>)>> {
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
        .map(|id| HandedStopGroup {
            id,
            members: process::group_members(id)
                .into_iter()
                .filter_map(|pid| inspect::started_micros(pid).map(|at| (pid, at)))
                .collect(),
        })
        .collect();
    Ok(Some((shell, groups)))
}

pub(super) fn hang_up_groups(
    groups: &[HandedStopGroup],
    hang_up: impl Fn(&HandedStopGroup) -> io::Result<()>,
) -> io::Result<()> {
    let mut error = None;
    for group in groups {
        match hang_up(group) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && !still_there(group) => (),
            Err(e) => {
                error.get_or_insert(e);
            }
            Ok(()) => (),
        }
    }
    error.map_or(Ok(()), Err)
}

fn force_stop(group: i32) {
    if let Err(e) = process::kill_group(group) {
        log::warn!("kill closed terminal's group {group}: {e}");
    }
}

/// macOS answers EPERM, not ESRCH, for a group whose members have all exited but one is
/// not reaped yet: the foreground job, once its hung up shell takes the terminal with it.
/// A live member whose birth cannot be read (`sudo`, another account) counts as there.
fn still_there(group: &HandedStopGroup) -> bool {
    process::group_members(group.id).into_iter().any(|pid| {
        inspect::started_micros(pid).map_or_else(
            || process::in_group(pid, group.id),
            |at| group.members.contains(&(pid, at)),
        )
    })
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
