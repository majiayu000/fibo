//! Capture original shutdown groups before the layout commits. A resend with a
//! saved plan continues its deadline without guessing whether HUP already went out.
use super::*;
use crate::store::{PendingClose, StopTarget};
use fibo_platform::{inspect, process};

pub(super) fn capture(host: &Host, ids: &[String]) -> io::Result<Option<PendingClose>> {
    let mut targets = Vec::new();
    let mut plans = Vec::new();
    for id in ids {
        if let Some(terminal) = host.terminals.get(id) {
            let pid = lock(terminal)?.pid;
            let started = inspect::started_micros(pid);
            if let Some(plan) = prepare_close(id, terminal, started)? {
                plans.push(plan);
            }
            targets.push(StopTarget {
                terminal: id.clone(),
                pid,
                started,
            });
        }
    }
    Ok((!targets.is_empty()).then(|| PendingClose {
        host_instance: host.instance.clone(),
        targets,
        plans,
    }))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Delivery {
    First,
    Replay,
}

pub(super) fn finish(
    host: &mut Host,
    mut closing: PendingClose,
    request: Option<&RequestId>,
    delivery: Delivery,
) -> io::Result<()> {
    let mut error = None;
    closing.targets.retain(|target| {
        if let Err(e) = stop_original(
            host,
            &closing.host_instance,
            target,
            &mut closing.plans,
            delivery,
            request,
        ) {
            error.get_or_insert(e);
            true
        } else {
            false
        }
    });
    release_ended(host);
    if let Some(request) = request {
        host.store
            .close_progress(request, &closing)
            .map_err(|e| io::Error::other(t!("画面已关闭，终端停止进度未确认：{e}", e)))?;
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
    delivery: Delivery,
    request: Option<&RequestId>,
) -> io::Result<()> {
    let id = &target.terminal;
    let plan = plans.iter().position(|plan| &plan.terminal == id);
    if host.workspace.terminal_tab(id).is_some() {
        // Re-placement overrides this close, even when the user has already re-opened
        // a different terminal at the same location.
        if let Some(position) = plan {
            plans.remove(position);
        }
        if let Some(state) = host.closed.remove(id) {
            state.cancel();
        }
        return Ok(());
    }
    if let Some(position) = plan {
        let original = plans[position].clone();
        if delivery == Delivery::Replay {
            let armed = host
                .closed
                .get(id)
                .is_some_and(|state| state.armed() && state.handed == original);
            if !armed && !resume_closed_terminal(host, original, None) {
                plans.remove(position);
            }
            return Ok(());
        }
        return dispatch_close(host, original, request);
    }

    // Older unresolved receipts only held the owning shell. Reclaim it only
    // if its original identity can still be checked by this host.
    let current_start = inspect::started_micros(target.pid);
    let reused = target
        .started
        .zip(current_start)
        .is_some_and(|(first, current)| first != current);
    let same_start = target.started.is_some() && target.started == current_start;
    let original_exists = same_start || (!reused && process::exists(target.pid as i32));
    if let Some(terminal) = host.terminals.get(id).cloned() {
        let same_host =
            host.instance == instance && !reused && (target.started.is_none() || !original_exists);
        let same_live = lock(&terminal)?.pid == target.pid && (same_start || same_host);
        if same_live {
            if let Some(plan) = prepare_close(id, &terminal, target.started)? {
                let result = dispatch_close(host, plan.clone(), None);
                plans.push(plan);
                return result;
            }
            if !original_exists {
                mark_ended_close(host, id);
                return Ok(());
            }
        }
    }
    if !original_exists {
        return Ok(());
    }
    Err(io::Error::other(t!("原终端未连接，无法确认停止")))
}
