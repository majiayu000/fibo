//! Conversations a CLI runs outside any terminal (Claude Code's daemon: `claude --bg`,
//! `/fork`): the window lists them with the rest and opens one with the CLI's attach
//! command. Each CLI that runs such jobs names a registry directory whose entries come and
//! go with them (`Adapter::background_registry`); this looks at its file names and the jobs'
//! pids every few seconds and asks the CLI (`Adapter::background_jobs`) only when they
//! changed, so nothing runs while nothing changes.
use super::{lock, HostWorker, Shared, WorkerHealth};
use fibo_core::model::{Agent, BackgroundJob};
use std::{collections::BTreeSet, path::PathBuf, sync::Arc, thread, time::Duration};

const EVERY: Duration = Duration::from_secs(5);

pub(super) fn start(shared: &Shared, roots: &[(Agent, PathBuf)]) {
    let registries: Vec<(Agent, PathBuf)> = (roots.iter())
        .filter_map(|(agent, root)| {
            let registry = crate::agents::adapter(*agent).background_registry(root)?;
            Some((*agent, registry))
        })
        .collect();
    if registries.is_empty() {
        return;
    }
    let weak = Arc::downgrade(shared);
    let mut health = WorkerHealth::new(shared, HostWorker::BackgroundJobs);
    thread::spawn(move || {
        let mut seen: Option<BTreeSet<(usize, String)>> = None;
        let mut pids: Vec<u32> = vec![];
        loop {
            let listing = listing(&registries);
            let ended = (pids.iter()).any(|&p| !fibo_platform::process::exists(p as i32));
            if seen.as_ref() != Some(&listing) || ended {
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                let result = ask(&registries).and_then(|(jobs, live)| {
                    pids = live;
                    publish(&shared, jobs)
                });
                // Waits for the next change rather than asking again every few seconds.
                if let Err(e) = health.observe(result) {
                    eprintln!("background jobs: {e}");
                }
                seen = Some(listing);
            } else if weak.strong_count() == 0 {
                return;
            }
            thread::sleep(EVERY);
        }
    });
}

/// Each registry's file names.
fn listing(registries: &[(Agent, PathBuf)]) -> BTreeSet<(usize, String)> {
    let mut out = BTreeSet::new();
    for (i, (_, dir)) in registries.iter().enumerate() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        out.extend(entries.filter_map(|e| Some((i, e.ok()?.file_name().into_string().ok()?))));
    }
    out
}

fn ask(registries: &[(Agent, PathBuf)]) -> std::io::Result<(Vec<BackgroundJob>, Vec<u32>)> {
    let (mut jobs, mut pids) = (vec![], vec![]);
    for (agent, registry) in registries {
        for (cli_session_id, id, pid) in crate::agents::adapter(*agent).background_jobs(registry)? {
            pids.extend(pid);
            jobs.push(BackgroundJob {
                runtime: *agent,
                cli_session_id,
                id,
            });
        }
    }
    jobs.sort_by(|a, b| {
        (a.runtime.key(), &a.cli_session_id).cmp(&(b.runtime.key(), &b.cli_session_id))
    });
    Ok((jobs, pids))
}

fn publish(shared: &Shared, jobs: Vec<BackgroundJob>) -> std::io::Result<()> {
    let mut host = lock(shared)?;
    if host.workspace.background_jobs == jobs {
        return Ok(());
    }
    host.workspace.background_jobs = jobs;
    host.bump_overlay_revision()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_conversation_appears_and_leaves_even_if_saving_would_fail() {
        let (mut host, root) = super::super::tests::fixture();
        let before = host.workspace.revision;
        host.store.refuse_next_commit();
        let shared = Arc::new(std::sync::Mutex::new(host));
        let jobs = vec![BackgroundJob {
            runtime: Agent::Claude,
            cli_session_id: "s".into(),
            id: "job".into(),
        }];
        publish(&shared, jobs.clone()).unwrap();
        publish(&shared, jobs.clone()).unwrap();
        {
            let host = lock(&shared).unwrap();
            assert_eq!(host.snapshot().background_jobs, jobs);
            assert_eq!(host.workspace.revision, before + 1);
        }
        publish(&shared, vec![]).unwrap();
        let host = lock(&shared).unwrap();
        assert!(host.snapshot().background_jobs.is_empty());
        assert_eq!(host.workspace.revision, before + 2);
        assert!(host.recognition.workspace_write_error.is_none());
        drop(host);
        drop(shared);
        std::fs::remove_dir_all(root).unwrap();
    }
}
