//! Conversations a CLI runs outside any terminal (Claude Code's daemon: `claude --bg`,
//! `/fork`): the window lists them with the rest and opens one with the CLI's attach
//! command. Each CLI that runs such jobs names a registry directory whose entries come and
//! go with them (`Adapter::background_registry`); this looks at its file names and the jobs'
//! pids every few seconds. It asks the CLI on changes or after a failed observation.
use super::{lock, HostWorker, Shared, WorkerHealth};
use fibo_core::model::{Agent, BackgroundJob};
use std::{
    collections::BTreeSet, ffi::OsString, io, path::PathBuf, sync::Arc, thread, time::Duration,
};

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
        let mut watch = Watch::default();
        while let Some(shared) = weak.upgrade() {
            watch.check(&shared, &registries, &mut health);
            drop(shared);
            thread::sleep(EVERY);
        }
    });
}

#[derive(Default)]
struct Watch {
    seen: Vec<BTreeSet<OsString>>,
    pids: Vec<u32>,
    retry: bool,
}

impl Watch {
    fn check(
        &mut self,
        shared: &Shared,
        registries: &[(Agent, PathBuf)],
        health: &mut WorkerHealth,
    ) {
        let result = listing(registries, &self.seen).and_then(|names| {
            if !self.retry
                && self.seen == names
                && self
                    .pids
                    .iter()
                    .all(|&p| fibo_platform::process::exists(p as i32))
            {
                return Ok(());
            }
            let (jobs, live) = ask(registries, &names)?;
            publish(shared, jobs)?;
            self.seen = names;
            self.pids = live;
            Ok(())
        });
        // Leave the previous jobs intact and use the next regular observation to retry.
        // WorkerHealth announces the second failure and subsequent recovery.
        if let Err(e) = health.observe(result) {
            if !self.retry {
                log::warn!("background jobs: {e}");
            }
            self.retry = true;
        } else {
            self.retry = false;
        }
    }
}

/// A CLI may never have created a registry. Losing a populated one is not a confirmed
/// empty read, and neither is a failed directory entry.
fn listing(
    registries: &[(Agent, PathBuf)],
    seen: &[BTreeSet<OsString>],
) -> io::Result<Vec<BTreeSet<OsString>>> {
    registries
        .iter()
        .enumerate()
        .map(|(i, (_, dir))| match std::fs::read_dir(dir) {
            Ok(entries) => entries.map(|entry| Ok(entry?.file_name())).collect(),
            Err(e)
                if e.kind() == io::ErrorKind::NotFound
                    && seen.get(i).is_none_or(BTreeSet::is_empty) =>
            {
                Ok(BTreeSet::new())
            }
            Err(e) => Err(e),
        })
        .collect()
}

fn ask(
    registries: &[(Agent, PathBuf)],
    names: &[BTreeSet<OsString>],
) -> io::Result<(Vec<BackgroundJob>, Vec<u32>)> {
    let (mut jobs, mut pids) = (vec![], vec![]);
    for ((agent, registry), files) in registries.iter().zip(names) {
        if files.is_empty() {
            continue;
        }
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

fn publish(shared: &Shared, jobs: Vec<BackgroundJob>) -> io::Result<()> {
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

    #[test]
    fn an_unreadable_registry_keeps_the_last_jobs_until_a_confirmed_empty_read() {
        let (host, root) = super::super::tests::fixture();
        let shared = Arc::new(std::sync::Mutex::new(host));
        let mut health = WorkerHealth::new(&shared, HostWorker::BackgroundJobs);
        let registry = root.join("sessions");
        let dirs = [(Agent::Claude, registry.clone())];
        let mut watch = Watch::default();
        watch.check(&shared, &dirs, &mut health);
        assert!(!watch.retry, "the CLI has never created this directory");

        let jobs = vec![BackgroundJob {
            runtime: Agent::Claude,
            cli_session_id: "s".into(),
            id: "job".into(),
        }];
        publish(&shared, jobs.clone()).unwrap();
        watch.seen[0].insert("session.json".into());
        let revision = lock(&shared).unwrap().workspace.revision;
        let failed = || {
            lock(&shared)
                .unwrap()
                .recognition
                .failed_workers
                .contains(&HostWorker::BackgroundJobs)
        };
        std::fs::write(&registry, "not a directory").unwrap();
        watch.check(&shared, &dirs, &mut health);
        assert!(watch.retry && !failed());
        std::fs::remove_file(&registry).unwrap();
        watch.check(&shared, &dirs, &mut health);
        assert!(failed(), "a previously populated directory disappeared");
        assert_eq!(lock(&shared).unwrap().workspace.background_jobs, jobs);
        assert_eq!(lock(&shared).unwrap().workspace.revision, revision);

        std::fs::create_dir(&registry).unwrap();
        watch.check(&shared, &dirs, &mut health);
        assert!(!failed());
        assert!(lock(&shared).unwrap().workspace.background_jobs.is_empty());
        assert_eq!(lock(&shared).unwrap().workspace.revision, revision + 1);
        drop(shared);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failed_query_retries_on_unchanged_files_and_idles_after_success() {
        use std::fs;
        let (host, root) = super::super::tests::fixture();
        // Only this child uses the fake CLI. No sleep: drive the watcher's regular ticks.
        if std::env::var_os("FIBO_TEST_BG_CHILD").is_none() {
            let cli = root.join(if cfg!(windows) {
                "fixture-cli.cmd"
            } else {
                "fixture-cli"
            });
            #[cfg(windows)]
            fs::write(&cli, "@echo call>>calls\r\n@type answer\r\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::write(&cli, "#!/bin/sh\necho call >> calls\ncat answer\n").unwrap();
                fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).unwrap();
            }
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", thread::current().name().unwrap(), "--nocapture"])
                .current_dir(&root)
                .env("FIBO_TEST_BG_CHILD", "1")
                .env("MOORING_CLAUDE_AGENTS", cli)
                .output()
                .unwrap();
            let ran = root.join("calls").exists();
            drop(host);
            fs::remove_dir_all(root).unwrap();
            assert!(
                ran && child.status.success(),
                "{}",
                String::from_utf8_lossy(&child.stderr)
            );
            return;
        }
        let shared = Arc::new(std::sync::Mutex::new(host));
        let mut health = WorkerHealth::new(&shared, HostWorker::BackgroundJobs);
        let dirs = [(Agent::Claude, root.join("sessions"))];
        fs::create_dir(&dirs[0].1).unwrap();
        let mut watch = Watch::default();
        let mut tick = || watch.check(&shared, &dirs, &mut health);
        tick();
        assert!(
            !std::path::Path::new("calls").exists(),
            "no CLI for an empty directory"
        );
        fs::write(dirs[0].1.join("fixture.json"), "{}").unwrap();
        tick();
        tick();
        let failed = || {
            lock(&shared)
                .unwrap()
                .recognition
                .failed_workers
                .contains(&HostWorker::BackgroundJobs)
        };
        assert!(failed());
        fs::write(
            "answer",
            r#"[{"kind":"background", "sessionId":"s", "id":"job"}]"#,
        )
        .unwrap();
        tick();
        assert!(!failed());
        assert_eq!(
            lock(&shared).unwrap().workspace.background_jobs[0].id,
            "job"
        );
        tick();
        tick();
        assert_eq!(fs::read_to_string("calls").unwrap().lines().count(), 3);
        drop(shared);
        fs::remove_dir_all(root).unwrap();
    }
}
