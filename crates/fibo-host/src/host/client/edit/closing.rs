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

/// A conditional close names one terminal. terminal_groups captures the shell
/// first and a distinct foreground group last, if one exists. Windows handles
/// whole trees by the owning shell and has no Unix foreground group.
pub(super) fn owns_foreground(close: &PendingClose, owner: (u32, u64)) -> bool {
    let [plan] = close.plans.as_slice() else {
        return false;
    };
    plan.groups
        .last()
        .is_some_and(|group| group.members.contains(&owner))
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
            // targets still contains this terminal because dispatch failed or
            // its acknowledgement did. The deadline alone is not a receipt.
            if resume_closed_terminal(host, original, None) {
                return Err(io::Error::other(t!("原终端仍在退出，请稍后重试")));
            }
            plans.remove(position);
            return Ok(());
        }
        return dispatch_close(host, original, request);
    }

    // Older records without a saved group cannot authorize a second HUP.
    // A later foreground job may now share that same shell.
    let current_start = inspect::started_micros(target.pid);
    let reused = target
        .started
        .zip(current_start)
        .is_some_and(|(first, current)| first != current);
    let same_start = target.started.is_some() && target.started == current_start;
    let original_exists = same_start || (!reused && process::exists(target.pid as i32));
    if delivery == Delivery::Replay && original_exists {
        return Err(io::Error::other(t!("缺少原进程组记录，无法确认停止")));
    }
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

#[cfg(test)]
mod tests {
    #[test]
    fn replay_keeps_a_failed_stop_pending_until_the_original_job_leaves() {
        use super::*;
        use std::process::{Command, Stdio};

        let (mut host, root) = crate::host::tests::fixture();
        // Stay alive on an open pipe until wait closes it, on every platform.
        let mut command = Command::new("git");
        command
            .args(["hash-object", "--stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null());
        process::no_console(&mut command);
        let (mut child, group) = process::Group::spawn(&mut command).unwrap();
        let pid = child.id();
        let birth = inspect::started_micros(pid).unwrap();
        let id = "original";
        let request = RequestId::fresh();
        let plan = HandedClose {
            terminal: id.into(),
            groups: vec![HandedStopGroup {
                id: pid as i32,
                members: vec![(pid, birth)],
            }],
            deadline_ms: u64::MAX,
        };
        let pending = PendingClose {
            host_instance: host.instance.clone(),
            targets: vec![StopTarget {
                terminal: id.into(),
                pid,
                started: Some(birth),
            }],
            plans: vec![plan.clone()],
        };
        let write = NamedWrite::new(&request, "original close").unwrap();
        // A failed HUP leaves both the target and its armed deadline.
        host.commit_applying(
            host.workspace.clone(),
            Some(AppliedRequest {
                write,
                space: None,
                closing: Some(&pending),
                opening: None,
                outcome_version: None,
            }),
        )
        .unwrap();
        let armed = Arc::new(Closing::new(plan));
        host.closed.insert(id.into(), Arc::clone(&armed));
        let other = NamedWrite::new(&request, "unrelated edit").unwrap();
        assert!(super::super::replay(&mut host, Some(other))
            .unwrap_err()
            .to_string()
            .contains("请求号"));
        let replay = super::super::replay(&mut host, Some(write));
        let kept = host.store.pending_close(&request).unwrap();
        let live = child.try_wait().unwrap().is_none();
        let status = child.wait().unwrap();
        drop((child, group)); // Release the process handle before checking its disappearance.
        assert!(status.success());
        assert!(
            replay.is_err(),
            "the stop failed and the original group still exists"
        );
        assert!(live && Arc::ptr_eq(&armed, &host.closed[id]));
        assert_eq!(kept.unwrap().targets.len(), 1);
        assert!(super::super::replay(&mut host, Some(write))
            .unwrap()
            .is_some());
        assert_eq!(host.store.settled(&request).unwrap(), Some(Ok(())));
        assert!(host.store.pending_close(&request).unwrap().is_none());
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }
}
