//! A click in the window requests a plan, never a write. The host resolves
//! the terminal, log and repository, and alone owns each short-lived ticket.
//! Confirmation and undo repeat those checks and compare whole files.
use super::{lock, Shared};
use fibo_core::protocol::revert::{review_id, Action, Outcome, Report, Status, Target};
use fibo_core::turn_diff::restore::{reverse, Restore};
use fibo_platform::fs::{
    self,
    worktree::{self, Contents, State},
};
use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use uuid::Uuid;

mod backup;
pub(super) mod git_review;
mod repository;
mod transcript;
use repository::{Blob, Repository};
use transcript::{Record, Stamp, TurnLog};

const LIMIT: usize = 4 << 20;
const MAX_PLAN: usize = 16 << 20;
const MAX_FILES: usize = 256;
const EXPIRES: Duration = Duration::from_secs(15 * 60);

fn incomplete() -> io::Error {
    io::Error::other(t!("这一轮的编辑记录不完整，无法安全还原"))
}
fn stale() -> io::Error {
    io::Error::other(t!("会话、目录或文件已变化，请重新打开改动面板"))
}
fn expired() -> io::Error {
    io::Error::other(t!("确认已失效，请重新打开改动面板"))
}

#[derive(PartialEq, Eq)]
struct Binding {
    instance: String,
    runtime: PathBuf,
    cwd: PathBuf,
    session: Option<String>,
    terminal: Option<String>,
    log: Option<TurnLog>,
}

impl Binding {
    fn read(shared: &Shared, target: &Target) -> io::Result<Self> {
        let host = lock(shared)?;
        let runtime = host
            .store
            .startup_connection()
            .path()
            .map(Path::new)
            .and_then(Path::parent)
            .ok_or_else(stale)?
            .to_path_buf();
        let instance = host.instance.clone();
        match target {
            Target::Git { terminal, .. } => {
                let w = &host.workspace;
                let term = w
                    .terminals
                    .iter()
                    .find(|t| t.id == *terminal)
                    .ok_or_else(|| io::Error::other(t!("终端不存在")))?;
                Ok(Self {
                    instance,
                    runtime,
                    cwd: w.terminal_cwd(term).into(),
                    session: w.current_agent(terminal).map(|s| s.id.clone()),
                    terminal: Some(terminal.clone()),
                    log: None,
                })
            }
            Target::Turn {
                session,
                key,
                log,
                record_digest,
                shown,
            } => {
                // Include live screen overlays: a new prompt may already be running
                // before its opening record has reached the index.
                let w = host.snapshot();
                let s = w
                    .agent_sessions
                    .iter()
                    .find(|s| s.id == *session)
                    .ok_or_else(stale)?;
                let card = w.content.get(session).ok_or_else(incomplete)?;
                if crate::agents::edit_marker(s.runtime).is_none() || card.partial_history {
                    return Err(incomplete());
                }
                if w.current_turn(session) != Some(key.as_str())
                    || card.ended_turn().is_none()
                    || s.terminal
                        .as_deref()
                        .and_then(|t| w.current_agent(t))
                        .is_some_and(|owner| owner.id != *session)
                    || !fibo_core::status::can_complete_review(&w, s, fibo_core::content::now())
                {
                    return Err(stale());
                }
                let source = card.turn_start_source.clone().ok_or_else(incomplete)?;
                if source.path != s.transcript || source.inode != *log {
                    return Err(stale());
                }
                Ok(Self {
                    instance,
                    runtime,
                    cwd: s.cwd.clone().into(),
                    session: s
                        .terminal
                        .as_deref()
                        .and_then(|t| w.current_agent(t))
                        .map(|owner| owner.id.clone()),
                    terminal: s.terminal.clone(),
                    log: Some(TurnLog {
                        agent: s.runtime,
                        source,
                        key: key.clone(),
                        shown: shown.clone(),
                        record_digest: *record_digest,
                    }),
                })
            }
        }
    }
}

struct Change {
    path: String,
    baseline: Option<Blob>,
    expected: State,
    next: Option<Contents>,
}

impl Change {
    fn bytes(&self) -> usize {
        self.expected
            .image
            .as_ref()
            .map_or(0, |image| image.contents.bytes.len())
            + self.next.as_ref().map_or(0, |c| c.bytes.len())
    }

    fn plan(repo: &Repository, path: &str, record: Option<&Record>) -> Result<Self, Status> {
        let expected =
            worktree::inspect(&repo.root, path, LIMIT).map_err(|_| Status::Unsupported)?;
        let baseline = repo.baseline(path)?;
        let original = baseline.as_ref().map(|b| repo.bytes(b)).transpose()?;
        let current = expected.image.as_ref().map(|image| &image.contents);
        if let Some(c) = current {
            if c.bytes.contains(&0)
                || std::str::from_utf8(&c.bytes).is_err()
                || baseline
                    .as_ref()
                    .is_some_and(|b| (c.mode & 0o111 != 0) != b.executable)
            {
                return Err(Status::Unsupported);
            }
        }
        if baseline.is_none() && !repo.untracked(path)? {
            return Err(Status::Conflict);
        }
        let next = match record {
            Some(record) => {
                let bytes = current.ok_or(Status::Conflict)?;
                let from_git = original
                    .as_deref()
                    .and_then(|b| std::str::from_utf8(b).ok());
                let before = record.original.as_deref().or(from_git);
                if before.is_some_and(|s| s.len() > LIMIT) {
                    return Err(Status::Unsupported);
                }
                let now = std::str::from_utf8(&bytes.bytes).map_err(|_| Status::Unsupported)?;
                match reverse(before, &record.edits, now) {
                    Some(Restore::Replace(text)) => Some(Contents {
                        bytes: text.as_bytes().to_vec(),
                        mode: bytes.mode,
                        attributes: bytes.attributes.clone(),
                    }),
                    Some(Restore::Trash) if baseline.is_none() => None,
                    Some(Restore::Unchanged) => return Err(Status::Unchanged),
                    _ => return Err(Status::Conflict),
                }
            }
            None => match (original, current) {
                (Some(bytes), Some(c)) => {
                    if c.bytes == bytes {
                        return Err(Status::Unchanged);
                    }
                    Some(Contents {
                        bytes,
                        mode: c.mode,
                        attributes: c.attributes.clone(),
                    })
                }
                (Some(bytes), None) => Some(Contents {
                    bytes,
                    attributes: None,
                    mode: if baseline.as_ref().is_some_and(|b| b.executable) {
                        0o755
                    } else {
                        0o644
                    },
                }),
                (None, Some(_)) => None,
                (None, None) => return Err(Status::Conflict),
            },
        };
        Ok(Self {
            path: path.to_owned(),
            baseline,
            expected,
            next,
        })
    }

    fn live(&self, repo: &Repository) -> Result<(), Status> {
        if repo.baseline(&self.path)? != self.baseline
            || (self.baseline.is_none()
                && self.expected.image.is_some()
                && !repo.untracked(&self.path)?)
            || worktree::inspect(&repo.root, &self.path, LIMIT)
                .ok()
                .as_ref()
                != Some(&self.expected)
        {
            return Err(Status::Conflict);
        }
        Ok(())
    }
}

struct Plan {
    target: Target,
    binding: Binding,
    repo: Repository,
    stamp: Option<Stamp>,
    files: Vec<Outcome>,
    changes: Vec<Change>,
}

impl Plan {
    fn preview(shared: &Shared, target: Target) -> io::Result<Self> {
        if !worktree::SUPPORTED {
            return Err(io::Error::other(t!(
                "这台电脑暂不支持安全还原，请在终端中处理"
            )));
        }
        let binding = Binding::read(shared, &target)?;
        let repo = Repository::open(&binding.cwd)?;
        let mut plan = Self {
            target,
            binding,
            repo,
            stamp: None,
            files: Vec::new(),
            changes: Vec::new(),
        };
        match &plan.target {
            Target::Git {
                root, path, review, ..
            } => {
                if Path::new(root) != plan.repo.root || !worktree::valid_path(path) {
                    return Err(stale());
                }
                let change = Change::plan(&plan.repo, path, None);
                if let Ok(candidate) = &change {
                    let diff = crate::git_changes::read(&plan.repo.root)?.ok_or_else(stale)?;
                    let file = diff
                        .files
                        .iter()
                        .find(|file| file.path == *path)
                        .ok_or_else(stale)?;
                    if Path::new(&diff.cwd) != plan.repo.root
                        || git_review::fingerprint(&diff.branch, file, &candidate.expected)
                            != *review
                        || file.truncated
                        || !matches!(file.status.as_str(), "?" | "M" | "D")
                    {
                        return Err(stale());
                    }
                }
                plan.record(path.clone(), change)?;
            }
            Target::Turn { .. } => {
                let log = plan.binding.log.as_ref().ok_or_else(incomplete)?;
                let (stamp, records) = transcript::read(log, &plan.binding.cwd)?;
                plan.stamp = Some(stamp);
                if records.len() > MAX_FILES {
                    return Err(incomplete());
                }
                let cwd = fs::canonical(&plan.binding.cwd)?;
                for (path, record) in records {
                    // Absolute transcript names may already use the real spelling of a
                    // symlinked working directory. Never canonicalize a file through a link.
                    let raw = Path::new(&path);
                    let normalized = raw
                        .strip_prefix(&plan.binding.cwd)
                        .map(|p| cwd.join(p))
                        .unwrap_or_else(|_| raw.to_path_buf());
                    let relative = normalized
                        .strip_prefix(&plan.repo.root)
                        .ok()
                        .and_then(Path::to_str);
                    let Some(relative) = relative.filter(|p| worktree::valid_path(p)) else {
                        plan.record(path, Err(Status::Unsupported))?;
                        continue;
                    };
                    let change = Change::plan(&plan.repo, relative, Some(&record));
                    plan.record(relative.to_owned(), change)?;
                }
            }
        }
        plan.check(shared, true)?;
        Ok(plan)
    }

    fn record(&mut self, path: String, change: Result<Change, Status>) -> io::Result<()> {
        if self.files.iter().any(|f| f.path == path) {
            return Err(incomplete());
        }
        let status = match change {
            Ok(change) => {
                if self.bytes() + change.bytes() > MAX_PLAN {
                    return Err(io::Error::other(t!(
                        "改动太大，无法安全备份，请在终端中处理"
                    )));
                }
                let trash = change.next.is_none();
                self.changes.push(change);
                if trash {
                    Status::Trash
                } else {
                    Status::Restore
                }
            }
            Err(status) => status,
        };
        self.files.push(Outcome { path, status });
        Ok(())
    }

    fn bytes(&self) -> usize {
        self.changes.iter().map(Change::bytes).sum()
    }

    fn check(&self, shared: &Shared, check_bytes: bool) -> io::Result<()> {
        if self.binding != Binding::read(shared, &self.target)?
            || self.repo != Repository::open(&self.binding.cwd)?
            || self
                .binding
                .log
                .as_ref()
                .zip(self.stamp.as_ref())
                .is_some_and(|(log, stamp)| !transcript::unchanged(log, stamp, check_bytes))
        {
            return Err(stale());
        }
        Ok(())
    }

    fn apply(self, shared: &Shared, undo: bool, trash: Option<&Path>) -> io::Result<Report> {
        self.apply_checked(shared, undo, trash, |_| Ok(()), || Ok(()))
    }

    fn apply_checked(
        mut self,
        shared: &Shared,
        undo: bool,
        trash: Option<&Path>,
        after_backup: impl FnOnce(&Path) -> io::Result<()>,
        before_discard: impl Fn() -> io::Result<()>,
    ) -> io::Result<Report> {
        self.check(shared, true)?;
        if !undo {
            self.backup(after_backup)?;
        }
        let mut reverse = Vec::new();
        for change in std::mem::take(&mut self.changes) {
            let check = change
                .live(&self.repo)
                .and_then(|()| self.check(shared, false).map_err(|_| Status::Conflict));
            let result = check.and_then(|()| {
                worktree::install(
                    &self.repo.root,
                    &change.path,
                    &change.expected,
                    change.next.as_ref(),
                    trash,
                    &before_discard,
                )
                .map_err(|error| Status::Failed(error.to_string()))
            });
            let status = match result {
                Ok(installed) => {
                    // A verified replacement remains undoable even if disposal
                    // of the displaced file or final mode persistence failed.
                    let mut notes = Vec::new();
                    if let Some(path) = installed.retained {
                        notes.push(t!("原件保留在 {path}", path = path.display()));
                    }
                    if let Some(error) = installed.permission_error {
                        notes.push(t!("请检查文件权限（{error}）", error));
                    }
                    let warning = (!notes.is_empty()).then(|| notes.join(" · "));
                    if undo {
                        warning.map_or(Status::Undone, Status::UndoneWithWarning)
                    } else {
                        let trashed = change.next.is_none();
                        reverse.push(Change {
                            path: change.path.clone(),
                            baseline: change.baseline,
                            expected: installed.state,
                            next: change.expected.image.map(|s| s.contents),
                        });
                        if trashed {
                            Status::Trashed
                        } else {
                            warning.map_or(Status::Restored, Status::RestoredWithWarning)
                        }
                    }
                }
                Err(status) => status,
            };
            if let Some(row) = self.files.iter_mut().find(|row| row.path == change.path) {
                row.status = status;
            }
        }
        let files = self.files.clone();
        self.changes = reverse;
        self.files.retain(|row| {
            matches!(
                row.status,
                Status::Restored | Status::Trashed | Status::RestoredWithWarning(_)
            )
        });
        Ok(Report {
            files,
            ticket: keep(self, true),
        })
    }
}

struct Ticket {
    id: String,
    issued: Instant,
    undo: bool,
    plan: Plan,
}

// Per-process, bounded, and never in a workspace snapshot. A host restart
// invalidates pending confirmations. Backups remain in that host's runtime.
static TICKETS: Mutex<VecDeque<Ticket>> = Mutex::new(VecDeque::new());
static WRITER: Mutex<()> = Mutex::new(());

fn keep(plan: Plan, undo: bool) -> Option<String> {
    if plan.changes.is_empty() {
        return None;
    }
    let id = Uuid::new_v4().to_string();
    let mut tickets = TICKETS.lock().unwrap_or_else(|e| e.into_inner());
    tickets.retain(|t| t.issued.elapsed() < EXPIRES);
    while tickets.len() >= 32
        || tickets.iter().map(|t| t.plan.bytes()).sum::<usize>() + plan.bytes() > 4 * MAX_PLAN
    {
        tickets.pop_front();
    }
    tickets.push_back(Ticket {
        id: id.clone(),
        issued: Instant::now(),
        undo,
        plan,
    });
    Some(id)
}

fn spend(shared: &Shared, id: String, undo: bool, trash: Option<&Path>) -> io::Result<Report> {
    let _writer = lock(&WRITER)?;
    let plan = {
        let mut tickets = lock(&TICKETS)?;
        let index = tickets
            .iter()
            .position(|t| t.id == id && t.undo == undo && t.issued.elapsed() < EXPIRES)
            .ok_or_else(expired)?;
        tickets.remove(index).ok_or_else(expired)?.plan
    };
    plan.apply(shared, undo, trash)
}

pub(super) fn run(shared: &Shared, action: Action) -> io::Result<Report> {
    match action {
        Action::Preview(target) => {
            let plan = Plan::preview(shared, target)?;
            let files = plan.files.clone();
            Ok(Report {
                files,
                ticket: keep(plan, false),
            })
        }
        Action::Confirm(id) => spend(shared, id, false, None),
        Action::Undo(id) => spend(shared, id, true, None),
    }
}

#[cfg(test)]
mod tests;
