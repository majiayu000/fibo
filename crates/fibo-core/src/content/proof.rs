//! What a card's mechanical records prove, and which of them it keeps.
use super::{Content, Evidence};

/// Records a card keeps.
const RECORDS: usize = 16;

/// The latest run of one test command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRun<'a> {
    pub record: &'a Evidence,
    pub command: &'a str,
    /// The counts its output gave, empty when it gave none.
    pub counts: &'a str,
    /// The session changed a file after it ran, so it says nothing about the files now.
    pub stale: bool,
}

/// A record behind 「做成了」.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof<'a> {
    pub record: &'a Evidence,
    /// See `TestRun::stale`; always false for a file change or a commit.
    pub stale: bool,
}
impl Proof<'_> {
    /// `text`, saying so when files changed after the test: the phone's words for it too.
    pub fn say(&self, text: String) -> String {
        if self.stale {
            t!("{check}，之后又改过", check = text)
        } else {
            text
        }
    }
}

impl Content {
    /// Whether `record` belongs to the turn this card shows. With no turn start seen there is
    /// nothing to tell turns apart by, and every record counts.
    fn in_this_turn(&self, record: &Evidence) -> bool {
        match self.turn_start_source.as_ref() {
            Some(start)
                if start.path == record.source.path && start.inode == record.source.inode =>
            {
                record.source.offset > start.offset
            }
            // Older cards and hook-only starts cannot place two events in the same second.
            _ => self.turn_started == 0 || record.at > self.turn_started,
        }
    }

    /// Failed verification records from the turn this card shows.
    pub fn failed_tests(&self) -> impl DoubleEndedIterator<Item = &Evidence> {
        self.evidence.iter().filter(|record| {
            record.kind == "test"
                && record.exit_code.is_some_and(|code| code != 0)
                && self.in_this_turn(record)
        })
    }

    /// What the conversation last tested, whichever turn ran it: newest first, one per command.
    pub fn test_runs(&self) -> Vec<TestRun<'_>> {
        let edited = self.files.iter().map(|t| t.at).max().unwrap_or(0);
        let mut out: Vec<TestRun> = Vec::new();
        for record in self.evidence.iter().rev().filter(|e| e.kind == "test") {
            // `command：counts`, or `command（exit 0，未捕获计数）`.
            let (command, counts) = match record.summary.split_once('：') {
                Some(parts) => parts,
                None => (record.summary.split('（').next().unwrap_or_default(), ""),
            };
            if !out.iter().any(|run| run.command == command) {
                out.push(TestRun {
                    record,
                    command,
                    counts,
                    stale: record.at < edited,
                });
            }
        }
        out
    }

    /// 「做成了」: what this turn's records prove, newest first. A test counts by its latest
    /// run, so a pass is gone once the same command failed.
    pub fn proofs(&self) -> Vec<Proof<'_>> {
        let runs = self.test_runs();
        (self.evidence.iter().rev())
            .filter(|e| e.proves() && self.in_this_turn(e))
            .filter_map(|record| {
                let stale = if record.kind == "test" {
                    let run = runs.iter().find(|r| std::ptr::eq(r.record, record))?;
                    run.stale
                } else {
                    false
                };
                Some(Proof { record, stale })
            })
            .collect()
    }

    /// Adds a record, dropping one when the card is full. Commands go first, or a dozen of
    /// them would push out the test that failed before; then earlier turns' records, then this
    /// turn's file changes (`files` lists those anyway). The newest always stays: `doing`
    /// reads it.
    pub fn keep_evidence(&mut self, record: Evidence) {
        self.evidence.push(record);
        while self.evidence.len() > RECORDS {
            let older = &self.evidence[..self.evidence.len() - 1];
            let drop = (older.iter().enumerate())
                .min_by_key(|(_, e)| match e.kind.as_str() {
                    _ if !e.attachable() => 0,
                    _ if !self.in_this_turn(e) => 1,
                    "file" => 2,
                    _ => 3,
                })
                .map_or(0, |(i, _)| i);
            self.evidence.remove(drop);
        }
    }
}

#[cfg(test)]
#[path = "proof_tests.rs"]
mod tests;
