//! A close first removes the layout. Its receipt stays pending until each original
//! PTY has gone away or accepted the host's normal shutdown path.
use super::*;
use crate::store::{PendingClose, StopTarget};
use fibo_platform::{inspect, process};

pub(super) fn capture(host: &Host, ids: &[String]) -> io::Result<Option<PendingClose>> {
    let mut targets = Vec::new();
    for id in ids {
        if let Some(terminal) = host.terminals.get(id) {
            let live = lock(terminal)?;
            targets.push(StopTarget {
                terminal: id.clone(),
                pid: live.pid,
                started: inspect::started_micros(live.pid),
            });
        }
    }
    Ok((!targets.is_empty()).then(|| PendingClose {
        host_instance: host.instance.clone(),
        targets,
        plans: vec![],
    }))
}

pub(super) fn finish(
    host: &mut Host,
    mut closing: PendingClose,
    request: Option<&RequestId>,
) -> io::Result<()> {
    if closing.targets.is_empty() {
        return Ok(());
    }
    let mut error = None;
    closing.targets.retain(|target| {
        if let Err(e) = stop_original(host, &closing.host_instance, target, &mut closing.plans) {
            error.get_or_insert(e);
            true
        } else {
            false
        }
    });
    release_ended(host);
    if let Some(request) = request {
        host.store.close_progress(request, &closing)?;
        for plan in &closing.plans {
            if let Some(state) = host
                .closed
                .get(&plan.terminal)
                .filter(|state| state.handed == *plan)
            {
                state.bind_request(request);
            }
        }
    }
    if let Some(e) = error {
        return Err(io::Error::other(t!("画面已关闭，终端停止还未完成：{e}", e)));
    }
    Ok(())
}

fn stop_original(
    host: &mut Host,
    instance: &str,
    target: &StopTarget,
    plans: &mut Vec<HandedClose>,
) -> io::Result<()> {
    let current_start = inspect::started_micros(target.pid);
    let reused = target
        .started
        .zip(current_start)
        .is_some_and(|(first, current)| first != current);
    let same_start = target.started.is_some() && target.started == current_start;
    let original_exists = same_start || (!reused && process::exists(target.pid as i32));
    if let Some(terminal) = host.terminals.get(&target.terminal).cloned() {
        let same_host =
            host.instance == instance && !reused && (target.started.is_none() || !original_exists);
        let same_live = lock(&terminal)?.pid == target.pid && (same_start || same_host);
        if same_live {
            // A deliberate re-placement supersedes this close. A lost reply must
            // not stop the original shell after the user has recovered the pane.
            if host.workspace.terminal_tab(&target.terminal).is_none() {
                let before = host.closed.get(&target.terminal).cloned();
                let result =
                    stop_closed_terminal(host, &target.terminal, &terminal, target.started);
                if let Some(state) = host.closed.get(&target.terminal).filter(|state| {
                    state.armed()
                        && before
                            .as_ref()
                            .is_none_or(|prior| !Arc::ptr_eq(prior, state))
                }) {
                    plans.retain(|plan| plan.terminal != target.terminal);
                    plans.push(state.handed.clone());
                }
                return result;
            }
            if let Some(closing) = host.closed.remove(&target.terminal) {
                closing.cancel();
            }
            return Ok(());
        }
    }
    if !original_exists {
        return Ok(());
    }
    Err(io::Error::other(t!("原终端未连接，无法确认停止")))
}
