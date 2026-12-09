//! File events that come while the host walks the log folders: the first walk of a new
//! runtime, the check of every root after a start, or a gap in the events. Left queued, they
//! waited for the whole walk, 30 to 90 seconds on a machine with 38k logs: the first
//! `fibo run codex` after a start was tied to its conversation only then (v0.1.6 RC2:
//! 29.69 s), and a queue of 16 that filled meanwhile made the next batch walk every root
//! again. Read between steps, their files are indexed and tied at once. The batches stay for
//! the loop, which still owns the checkpoint and what an event says to look through.
use super::*;
use fibo_platform::file_watch::{Batch, Watch};

pub(in crate::host) struct Live<'a> {
    watch: &'a Watch,
    /// The batches read so far, for the loop.
    read: &'a mut Vec<Batch>,
    /// Where the loop's checkpoint is: a walk not finished must not move it.
    checkpoint: u64,
}

impl<'a> Live<'a> {
    pub(in crate::host) fn new(
        watch: &'a Watch,
        read: &'a mut Vec<Batch>,
        checkpoint: u64,
    ) -> Self {
        Self {
            watch,
            read,
            checkpoint,
        }
    }
    /// Indexes and ties the files of whatever the watch queued since the last call.
    pub(super) fn read(
        &mut self,
        shared: &Shared,
        index: &mut crate::log_index::Index,
        association: &mut Association,
    ) -> io::Result<()> {
        let mut paths = std::collections::BTreeSet::new();
        while let Ok(batch) = self.watch.rx.try_recv() {
            let changed = batch
                .events
                .iter()
                .filter(|e| e.flags & flag::HISTORY_DONE == 0);
            paths.extend(changed.map(|e| e.path.clone()));
            self.read.push(batch);
        }
        if paths.is_empty() {
            return Ok(());
        }
        let transcripts = index.update_many(paths, self.checkpoint)?;
        association.apply(shared, index, &transcripts)?;
        // As the loop does: a shared daemon keeps an unbound thread's log open, and its
        // prompt, which ties it, reaches no event until it is followed.
        follow_associated(shared, index, association, self.watch)
    }
}

/// The batches a walk read, as one for the loop to handle as if it had just come.
pub(super) fn take(read: &mut Vec<Batch>) -> Option<Batch> {
    (!read.is_empty()).then(|| Batch {
        events: read.drain(..).flat_map(|b| b.events).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::model::Agent;

    fn log(path: &std::path::Path, id: &str) {
        let meta = format!(
            "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"/tmp\"}}}}"
        );
        fs::write(path, meta + "\n").unwrap();
    }

    /// v0.1.6 RC2: the first `fibo run codex` after the host started was tied to its
    /// conversation 29.69 s later, once the walk of every log folder ended. A log written
    /// outside the folders a walk looks at must be indexed before that walk ends, and its
    /// batch kept for the loop. Taking `live.read` out of `recover_logs` or `bootstrap_with`
    /// fails this.
    #[test]
    fn a_log_written_while_a_walk_runs_does_not_wait_for_it() {
        let root = std::env::temp_dir().join(format!("kl-live-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("logs/a")).unwrap();
        fs::create_dir_all(root.join("logs/b")).unwrap();
        let root = root.canonicalize().unwrap();
        let logs = root.join("logs");
        log(&logs.join("a/old.jsonl"), "old");
        let mut index =
            crate::log_index::Index::open(&root, vec![(Agent::Codex, logs.clone())]).unwrap();
        let (checkpoint, _) = index.initialize_subscription().unwrap();
        let shared = super::super::recognition_tests::shared_host(&root, &index);
        let watch = Watch::start(std::slice::from_ref(&logs), Watch::current_id()).unwrap();
        let mut association = Association::default();
        let mut read = Vec::new();
        let cli_ids = |index: &crate::log_index::Index| {
            let cached = index.cached().unwrap();
            let mut ids: Vec<_> = cached.into_iter().map(|t| t.cli_id).collect();
            ids.sort();
            ids
        };

        // The first walk of a new runtime.
        log(&logs.join("b/first.jsonl"), "first");
        watch.notifier().file(logs.join("b/first.jsonl"));
        let live = Some(Live::new(&watch, &mut read, checkpoint));
        load_log_index_after_watch(&shared, &mut index, &mut association, &[], false, live)
            .unwrap();
        assert!(take(&mut read).is_some(), "read while it walked");

        // A walk of `a` alone, while a log in `b` is written.
        log(&logs.join("b/new.jsonl"), "new");
        watch.notifier().file(logs.join("b/new.jsonl"));
        let live = Some(Live::new(&watch, &mut read, checkpoint));
        let scopes = [logs.join("a")];
        let walk = LogRecovery::EventGap;
        let failed = recover_logs(&shared, &mut index, &mut association, &scopes, walk, live);
        assert!(failed.unwrap().is_none());
        assert_eq!(cli_ids(&index), ["first", "new", "old"]);
        assert!(take(&mut read).is_some(), "read while it walked");
        // Every handle on the index first: Windows keeps an open file from being removed.
        drop((watch, shared, index));
        let _ = fs::remove_dir_all(root);
    }
}
