//! Exercise the desktop request path in disposable repositories only. The trash
//! destination is explicitly injected at the final host write, never by a client.
#![cfg(any(target_os = "macos", target_os = "linux"))]
use super::*;
use crate::host::client::dispatch;
use crate::host::tests::{fixture, session};
use fibo_core::content::{Content, Source, Turn};
use fibo_core::model::{Agent, ProcessState, Terminal};
use fibo_core::protocol::{Reply, Request};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs as disk;
use std::sync::Arc;

struct Repo {
    shared: Shared,
    runtime: PathBuf,
    root: PathBuf,
    trash: PathBuf,
}

const BEFORE: &str = "old\nunchanged\n";
const AFTER: &str = "agent\nunchanged\n";

impl Repo {
    fn new() -> Self {
        let (mut host, runtime) = fixture();
        let runtime = runtime.canonicalize().unwrap();
        let root = runtime.join("work");
        let trash = runtime.join("trash");
        disk::create_dir(&root).unwrap();
        disk::create_dir(&trash).unwrap();
        host.workspace.terminals.push(Terminal {
            id: "term".into(),
            space: "space".into(),
            argv: vec![],
            cwd: root.to_string_lossy().into_owned(),
            pid: Some(1),
            state: ProcessState::Running,
            exit_code: None,
            error: None,
        });
        let repo = Self {
            shared: Arc::new(Mutex::new(host)),
            runtime,
            root,
            trash,
        };
        repo.git(&["init", "-q", "-b", "fixture"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        for path in ["a", "b", "c"] {
            repo.write(path, BEFORE);
        }
        repo.git(&["add", "a", "b", "c"]);
        repo.git(&["commit", "-qm", "base"]);
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        let result = fibo_core::git::command(&self.root)
            .args([
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "user.name=Fixture",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=no-hooks",
            ])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.runtime.join("no-config"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            (result.status.code(), result.stderr),
            (Some(0), vec![]),
            "{args:?}"
        );
        String::from_utf8(result.stdout).unwrap()
    }

    fn write(&self, path: &str, contents: &str) {
        disk::write(self.root.join(path), contents).unwrap();
    }

    fn state(&self, path: &str) -> State {
        worktree::inspect(&self.root, path, LIMIT).unwrap()
    }

    fn index(&self) -> Vec<u8> {
        disk::read(self.root.join(".git/index")).unwrap()
    }

    fn verify(&self, all: &[(&str, &str)], status: &str, index: &[u8]) {
        let files: BTreeMap<_, _> = disk::read_dir(&self.root)
            .unwrap()
            .map(Result::unwrap)
            .filter(|e| e.file_name() != ".git")
            .map(|e| {
                (
                    e.file_name().into_string().unwrap(),
                    disk::read_to_string(e.path()).unwrap(),
                )
            })
            .collect();
        let expected = all
            .iter()
            .map(|(path, data)| (path.to_string(), data.to_string()))
            .collect();
        assert_eq!(
            (
                files,
                self.git(&["status", "--porcelain", "-z"]),
                self.index()
            ),
            (expected, status.to_owned(), index.to_vec())
        );
    }

    fn target(&self, path: &str) -> Target {
        let Reply::GitReview { diff, proofs } = dispatch(
            &self.shared,
            Request::GitReview {
                terminal: "term".into(),
            },
        )
        .unwrap() else {
            panic!("wrong reply")
        };
        let index = diff
            .files
            .iter()
            .position(|file| file.path == path)
            .unwrap();
        Target::Git {
            terminal: "term".into(),
            root: diff.cwd,
            path: path.into(),
            review: proofs[index].clone().unwrap(),
        }
    }

    fn preview(&self, target: Target) -> io::Result<Report> {
        match dispatch(&self.shared, Request::Revert(Action::Preview(target)))? {
            Reply::Revert(report) => Ok(report),
            other => panic!("unexpected reply: {other:?}"),
        }
    }

    fn apply(&self, ticket: &str, undo: bool) -> io::Result<Report> {
        spend(&self.shared, ticket.to_owned(), undo, Some(&self.trash))
    }

    fn attach(&self, agent: Agent, events: &[Value]) -> Target {
        let path = self.runtime.join("transcript.jsonl");
        let body: String = events.iter().map(|event| format!("{event}\n")).collect();
        disk::write(&path, body).unwrap();
        let inode = fs::file_id(&path, &disk::metadata(&path).unwrap())
            .unwrap()
            .inode;
        let mut s = session("s", 20, Some("term"), true);
        s.runtime = agent;
        s.cwd = self.root.to_string_lossy().into_owned();
        s.transcript = path.to_string_lossy().into_owned();
        let card = Content {
            turn: Turn::Completed,
            turn_started: 10,
            turn_key: "key".into(),
            turn_start_source: Some(Source {
                path: s.transcript.clone(),
                inode,
                offset: 0,
            }),
            updated: 20,
            ..Default::default()
        };
        {
            let mut host = lock(&self.shared).unwrap();
            host.workspace.agent_sessions = vec![s.into()];
            host.workspace.content.insert("s".into(), Arc::new(card));
        }
        let Reply::TurnChanges(turn) = dispatch(
            &self.shared,
            Request::TurnChanges {
                session: "s".into(),
            },
        )
        .unwrap() else {
            panic!("wrong turn reply")
        };
        let shown: BTreeMap<_, _> = turn.files.iter().map(|f| (&f.path, &f.lines)).collect();
        Target::Turn {
            session: "s".into(),
            key: "key".into(),
            log: turn.log,
            record_digest: turn.record_digest.unwrap(),
            shown: review_id(&shown),
        }
    }

    fn codex(&self, changes: Value) -> Target {
        self.attach(Agent::Codex, &[
            json!({"type":"event_msg","timestamp":10,"payload":{"type":"task_started","turn_id":"key"}}),
            json!({"type":"event_msg","timestamp":11,"payload":{"type":"item_completed","item":{
                "type":"FileChange","status":"completed","changes":changes}}}),
            json!({"type":"event_msg","timestamp":20,"payload":{"type":"task_complete"}}),
        ])
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = disk::remove_dir_all(&self.runtime);
    }
}

fn update() -> Value {
    json!({"type":"update","move_path":null,"unified_diff":"@@ -1 +1 @@\n-old\n+agent\n"})
}

fn files(rows: &[(&str, Status)]) -> Vec<Outcome> {
    rows.iter()
        .map(|(path, status)| Outcome {
            path: path.to_string(),
            status: status.clone(),
        })
        .collect()
}

/// Tickets are independently random. Validate their complete format, UUID
/// version and variant as well as every row before using that exact ticket.
fn ticket(report: Report, rows: &[(&str, Status)]) -> String {
    let id = report.ticket.unwrap();
    let uuid = Uuid::parse_str(&id).unwrap();
    assert_eq!(
        (
            uuid.to_string(),
            uuid.get_version_num(),
            uuid.get_variant(),
            report.files
        ),
        (id.clone(), 4, uuid::Variant::RFC4122, files(rows))
    );
    id
}
fn done(rows: &[(&str, Status)]) -> Report {
    Report {
        ticket: None,
        files: files(rows),
    }
}

#[test]
fn a_shell_edit_can_be_reviewed_reverted_and_undone_without_touching_the_index() {
    let r = Repo::new();
    let index = r.index();
    let stages = r.git(&["ls-files", "--stage", "-z"]);
    let shell = std::process::Command::new("sed")
        .args(["s/old/agent/"])
        .arg(r.root.join("a"))
        .output()
        .unwrap();
    assert_eq!(
        (shell.status.code(), shell.stderr, &shell.stdout[..]),
        (Some(0), vec![], AFTER.as_bytes())
    );
    disk::write(r.root.join("a"), shell.stdout).unwrap();
    let before = r.state("a");
    let first = ticket(r.preview(r.target("a")).unwrap(), &[("a", Status::Restore)]);
    assert_eq!(r.state("a"), before);
    let undo = ticket(r.apply(&first, false).unwrap(), &[("a", Status::Restored)]);
    // The window immediately reloads its diff, even after removing its last
    // change. A read with autoRefreshIndex on would rewrite the stat cache.
    let reloaded = dispatch(
        &r.shared,
        Request::GitChanges {
            terminal: "term".into(),
        },
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(reloaded).unwrap(),
        json!({"GitChanges":{
            "cwd":r.root,"branch":"fixture","files":[],"added":0,"removed":0,"truncated":false,"checks":[]
        }})
    );
    assert_eq!(r.git(&["ls-files", "--stage", "-z"]), stages);
    assert_eq!(
        r.state("a").image.unwrap().contents,
        Contents {
            bytes: BEFORE.as_bytes().to_vec(),
            mode: before.image.as_ref().unwrap().contents.mode,
            attributes: before.image.as_ref().unwrap().contents.attributes.clone(),
        }
    );
    r.verify(&[("a", BEFORE), ("b", BEFORE), ("c", BEFORE)], "", &index);
    assert_eq!(
        r.apply(&first, false).unwrap_err().to_string(),
        t!("确认已失效，请重新打开改动面板")
    );
    assert_eq!(
        r.apply(&undo, true).unwrap(),
        done(&[("a", Status::Undone)])
    );
    assert_eq!(r.git(&["ls-files", "--stage", "-z"]), stages);
    assert_eq!(
        r.state("a").image.unwrap().contents,
        before.image.unwrap().contents
    );
    r.verify(
        &[("a", AFTER), ("b", BEFORE), ("c", BEFORE)],
        " M a\0",
        &index,
    );
    assert_eq!(
        r.apply(&undo, true).unwrap_err().to_string(),
        t!("确认已失效，请重新打开改动面板")
    );
}

#[test]
fn a_three_file_turn_replays_exactly_and_restores_all_three_on_undo() {
    let r = Repo::new();
    let index = r.index();
    for path in ["a", "b", "c"] {
        r.write(path, AFTER);
    }
    let target = r.codex(json!({"a":update(),"b":update(),"c":update()}));
    let preview = ticket(
        r.preview(target).unwrap(),
        &[
            ("a", Status::Restore),
            ("b", Status::Restore),
            ("c", Status::Restore),
        ],
    );
    let undo = ticket(
        r.apply(&preview, false).unwrap(),
        &[
            ("a", Status::Restored),
            ("b", Status::Restored),
            ("c", Status::Restored),
        ],
    );
    r.verify(&[("a", BEFORE), ("b", BEFORE), ("c", BEFORE)], "", &index);
    assert_eq!(
        r.apply(&undo, true).unwrap(),
        done(&[
            ("a", Status::Undone),
            ("b", Status::Undone),
            ("c", Status::Undone)
        ])
    );
    r.verify(
        &[("a", AFTER), ("b", AFTER), ("c", AFTER)],
        " M a\0 M b\0 M c\0",
        &index,
    );
}

#[test]
fn edits_outside_hunks_before_preview_and_after_confirmation_are_untouched() {
    let r = Repo::new();
    let index = r.index();
    for path in ["a", "b", "c"] {
        r.write(path, AFTER);
    }
    let target = r.codex(json!({"a":update(),"b":update(),"c":update()}));
    r.write("a", "agent\nmanual\n");
    let a = r.state("a");
    let preview = ticket(
        r.preview(target).unwrap(),
        &[
            ("a", Status::Conflict),
            ("b", Status::Restore),
            ("c", Status::Restore),
        ],
    );
    r.write("b", "agent\nlater\n");
    let b = r.state("b");
    let undo = ticket(
        r.apply(&preview, false).unwrap(),
        &[
            ("a", Status::Conflict),
            ("b", Status::Conflict),
            ("c", Status::Restored),
        ],
    );
    r.write("c", "manual during undo\n");
    let c = r.state("c");
    assert_eq!(
        r.apply(&undo, true).unwrap(),
        done(&[("c", Status::Conflict)])
    );
    assert_eq!((r.state("a"), r.state("b"), r.state("c")), (a, b, c));
    r.verify(
        &[
            ("a", "agent\nmanual\n"),
            ("b", "agent\nlater\n"),
            ("c", "manual during undo\n"),
        ],
        " M a\0 M b\0 M c\0",
        &index,
    );
}

#[test]
fn a_creation_goes_to_trash_and_a_same_name_arrival_keeps_its_identity() {
    let r = Repo::new();
    let index = r.index();
    r.write("new.txt", "from the tool\n");
    let target = r.codex(json!({"new.txt":{"type":"add","content":"from the tool\n"}}));
    let preview = ticket(r.preview(target).unwrap(), &[("new.txt", Status::Trash)]);
    let undo = ticket(
        r.apply(&preview, false).unwrap(),
        &[("new.txt", Status::Trashed)],
    );
    r.verify(&[("a", BEFORE), ("b", BEFORE), ("c", BEFORE)], "", &index);
    let moved: Vec<_> = disk::read_dir(&r.trash)
        .unwrap()
        .map(|entry| disk::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert_eq!(moved, ["from the tool\n"]);
    assert_eq!(
        r.apply(&undo, true).unwrap(),
        done(&[("new.txt", Status::Undone)])
    );
    let again = ticket(
        r.preview(r.target("new.txt")).unwrap(),
        &[("new.txt", Status::Trash)],
    );
    let undo = ticket(
        r.apply(&again, false).unwrap(),
        &[("new.txt", Status::Trashed)],
    );
    r.write("new.txt", "new owner\n");
    let new_owner = r.state("new.txt");
    assert_eq!(
        r.apply(&undo, true).unwrap(),
        done(&[("new.txt", Status::Conflict)])
    );
    assert_eq!(r.state("new.txt"), new_owner);
    r.verify(
        &[
            ("a", BEFORE),
            ("b", BEFORE),
            ("c", BEFORE),
            ("new.txt", "new owner\n"),
        ],
        "?? new.txt\0",
        &index,
    );
}

#[test]
fn a_logged_original_keeps_uncommitted_work_from_before_the_turn_visible_in_git() {
    let r = Repo::new();
    let index = r.index();
    r.write("a", "agent\npre-existing\n");
    let target = r.attach(Agent::Claude, &[
        json!({"type":"user","timestamp":10,"uuid":"key","message":{"content":"go"}}),
        json!({"type":"user","timestamp":11,"toolUseResult":{"filePath":"a","originalFile":"old\npre-existing\n",
        "structuredPatch":[{"oldStart":1,"oldLines":1,"newStart":1,"newLines":1,"lines":["-old","+agent"]}]}}),
        json!({"type":"system","timestamp":20,"subtype":"stop"}),
    ]);
    let preview = ticket(r.preview(target).unwrap(), &[("a", Status::Restore)]);
    let undo = ticket(
        r.apply(&preview, false).unwrap(),
        &[("a", Status::Restored)],
    );
    r.verify(
        &[("a", "old\npre-existing\n"), ("b", BEFORE), ("c", BEFORE)],
        " M a\0",
        &index,
    );
    assert_eq!(r.git(&["diff", "--numstat"]), "1\t1\ta\n");
    assert_eq!(
        r.apply(&undo, true).unwrap(),
        done(&[("a", Status::Undone)])
    );
    r.verify(
        &[("a", "agent\npre-existing\n"), ("b", BEFORE), ("c", BEFORE)],
        " M a\0",
        &index,
    );
}

#[test]
fn staged_and_mixed_changes_never_get_a_confirmation() {
    let r = Repo::new();
    r.write("a", AFTER);
    r.write("b", AFTER);
    r.git(&["add", "a", "b"]);
    r.write("b", "another change\n");
    let index = r.index();
    let a = r.state("a");
    let b = r.state("b");
    for name in ["a", "b"] {
        assert_eq!(
            r.preview(r.target(name)).unwrap(),
            done(&[(name, Status::Staged)])
        );
    }
    assert_eq!((r.state("a"), r.state("b")), (a, b));
    r.verify(
        &[("a", AFTER), ("b", "another change\n"), ("c", BEFORE)],
        "M  a\0MM b\0",
        &index,
    );
}

#[test]
fn forged_paths_stale_patches_new_branches_and_changed_directories_are_refused() {
    let r = Repo::new();
    let index = r.index();
    r.write("a", AFTER);
    let seen = r.target("a");
    let stale = t!("会话、目录或文件已变化，请重新打开改动面板");
    for path in ["../outside", ".git/HEAD", "/absolute"] {
        let mut forged = seen.clone();
        if let Target::Git { path: p, .. } = &mut forged {
            *p = path.into();
        }
        assert_eq!(r.preview(forged).unwrap_err().to_string(), stale);
    }
    r.write("a", "changed after display\n");
    let manual = r.state("a");
    assert_eq!(r.preview(seen).unwrap_err().to_string(), stale);
    let current = r.target("a");
    let preview = ticket(
        r.preview(current.clone()).unwrap(),
        &[("a", Status::Restore)],
    );
    r.git(&["branch", "-m", "renamed-fixture"]);
    assert_eq!(r.preview(current).unwrap_err().to_string(), stale);
    assert_eq!(r.apply(&preview, false).unwrap_err().to_string(), stale);
    let preview = ticket(r.preview(r.target("a")).unwrap(), &[("a", Status::Restore)]);
    lock(&r.shared).unwrap().workspace.terminals[0].cwd = r.runtime.to_string_lossy().into_owned();
    assert_eq!(r.apply(&preview, false).unwrap_err().to_string(), stale);
    assert_eq!(r.state("a"), manual);
    r.verify(
        &[
            ("a", "changed after display\n"),
            ("b", BEFORE),
            ("c", BEFORE),
        ],
        " M a\0",
        &index,
    );
}

#[test]
fn a_same_name_replacement_cannot_be_trashed_or_unlinked_by_a_previous_ticket() {
    let r = Repo::new();
    let index = r.index();
    r.write("new", "unchanged bytes\n");
    let preview = ticket(
        r.preview(r.target("new")).unwrap(),
        &[("new", Status::Trash)],
    );
    r.write("replacement", "unchanged bytes\n");
    disk::rename(r.root.join("replacement"), r.root.join("new")).unwrap();
    let owner = r.state("new");
    assert_eq!(
        r.apply(&preview, false).unwrap(),
        done(&[("new", Status::Conflict)])
    );
    assert_eq!(r.state("new"), owner);
    let trash: Vec<_> = disk::read_dir(&r.trash)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(trash, Vec::<std::ffi::OsString>::new());
    r.verify(
        &[
            ("a", BEFORE),
            ("b", BEFORE),
            ("c", BEFORE),
            ("new", "unchanged bytes\n"),
        ],
        "?? new\0",
        &index,
    );
}

#[test]
fn a_damaged_private_backup_stops_the_entire_turn_before_any_write() {
    let r = Repo::new();
    let index = r.index();
    r.write("a", AFTER);
    r.write("b", AFTER);
    let previous = (r.state("a"), r.state("b"));
    let target = r.codex(json!({"a":update(),"b":update()}));
    let preview = ticket(
        r.preview(target).unwrap(),
        &[("a", Status::Restore), ("b", Status::Restore)],
    );
    disk::write(r.runtime.join("reverted"), "other data").unwrap();
    assert_eq!(
        r.apply(&preview, false).unwrap_err().to_string(),
        "runtime must be an owned, non-symlink 0700 directory"
    );
    assert_eq!(
        disk::read_to_string(r.runtime.join("reverted")).unwrap(),
        "other data"
    );
    assert_eq!((r.state("a"), r.state("b")), previous);
    r.verify(
        &[("a", AFTER), ("b", AFTER), ("c", BEFORE)],
        " M a\0 M b\0",
        &index,
    );
}

#[test]
fn partial_tail_replaced_logs_and_older_cards_cannot_grant_a_ticket() {
    let r = Repo::new();
    let index = r.index();
    let incomplete = t!("这一轮的编辑记录不完整，无法安全还原");
    let stale = t!("会话、目录或文件已变化，请重新打开改动面板");
    r.write("a", AFTER);
    let original = r.state("a");
    let target = r.codex(json!({"a":update()}));
    let change = |f: fn(&mut Content)| {
        let mut host = lock(&r.shared).unwrap();
        f(Arc::make_mut(host.workspace.content.get_mut("s").unwrap()));
    };
    change(|card| card.partial_history = true);
    assert_eq!(
        r.preview(target.clone()).unwrap_err().to_string(),
        incomplete
    );
    change(|card| {
        card.partial_history = false;
        card.turn_start_source = None;
    });
    assert_eq!(r.preview(target).unwrap_err().to_string(), incomplete);
    let target = r.codex(json!({"a":update()}));
    let mut omitted = target.clone();
    if let Target::Turn { shown, .. } = &mut omitted {
        *shown = String::new();
    }
    assert_eq!(r.preview(omitted).unwrap_err().to_string(), incomplete);
    let preview = ticket(
        r.preview(target.clone()).unwrap(),
        &[("a", Status::Restore)],
    );
    let log = r.runtime.join("transcript.jsonl");
    let old = r.runtime.join("old-log");
    disk::rename(&log, &old).unwrap();
    disk::copy(&old, &log).unwrap();
    assert_eq!(r.apply(&preview, false).unwrap_err().to_string(), stale);
    assert_eq!(r.preview(target).unwrap_err().to_string(), incomplete);
    let target = r.codex(json!({"a":update()}));
    let preview = ticket(
        r.preview(target.clone()).unwrap(),
        &[("a", Status::Restore)],
    );
    change(|card| card.turn = Turn::Running);
    assert_eq!(r.apply(&preview, false).unwrap_err().to_string(), stale);
    change(|card| card.turn = Turn::Completed);
    let mut bytes = disk::read(&log).unwrap();
    bytes.pop();
    disk::write(&log, bytes).unwrap();
    assert_eq!(r.preview(target).unwrap_err().to_string(), incomplete);
    assert_eq!(r.state("a"), original);
    r.verify(
        &[("a", AFTER), ("b", BEFORE), ("c", BEFORE)],
        " M a\0",
        &index,
    );
}

#[test]
fn a_deleted_file_is_restored_exclusively_and_can_be_reverted_back_to_absent() {
    let r = Repo::new();
    let index = r.index();
    disk::remove_file(r.root.join("a")).unwrap();
    let preview = ticket(r.preview(r.target("a")).unwrap(), &[("a", Status::Restore)]);
    let undo = ticket(
        r.apply(&preview, false).unwrap(),
        &[("a", Status::Restored)],
    );
    r.verify(&[("a", BEFORE), ("b", BEFORE), ("c", BEFORE)], "", &index);
    assert_eq!(
        r.apply(&undo, true).unwrap(),
        done(&[("a", Status::Undone)])
    );
    r.verify(&[("b", BEFORE), ("c", BEFORE)], " D a\0", &index);
}

#[test]
fn modes_renames_and_later_text_diffs_keep_their_exact_paths_and_index() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new();
    r.git(&["config", "core.filemode", "true"]);
    r.git(&["mv", "a", "renamed"]);
    disk::set_permissions(r.root.join("b"), disk::Permissions::from_mode(0o755)).unwrap();
    r.write("c", AFTER);
    let index = r.index();
    let stages = r.git(&["ls-files", "--stage", "-z"]);
    let before = (r.state("a"), r.state("renamed"), r.state("b"), r.state("c"));
    let view = dispatch(
        &r.shared,
        Request::GitChanges {
            terminal: "term".into(),
        },
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(view).unwrap(),
        json!({"GitChanges":{
            "cwd":r.root, "branch":"fixture", "files":[
                {"path":"b","status":"M","added":0,"removed":0,"patch":"","truncated":false},
                {"path":"c","status":"M","added":1,"removed":1,"patch":"@@ -1,2 +1,2 @@\n-old\n+agent\n unchanged\n","truncated":false},
                {"path":"renamed","status":"R","added":0,"removed":0,"patch":"","truncated":false}],
            "added":1,"removed":1,"truncated":false,"checks":[]
        }})
    );
    assert_eq!(
        r.preview(r.target("b")).unwrap(),
        done(&[("b", Status::Unsupported)])
    );
    assert_eq!(
        r.preview(r.target("renamed")).unwrap(),
        done(&[("renamed", Status::Staged)])
    );
    let mut removed = r.target("renamed");
    if let Target::Git { path, .. } = &mut removed {
        *path = "a".into();
    }
    assert_eq!(r.preview(removed).unwrap(), done(&[("a", Status::Staged)]));
    assert_eq!(
        (r.state("a"), r.state("renamed"), r.state("b"), r.state("c")),
        before
    );
    assert_eq!(
        (r.git(&["ls-files", "--stage", "-z"]), r.index()),
        (stages, index)
    );
}

#[test]
fn same_inode_rewrite_of_a_claude_original_cannot_change_the_presented_turn() {
    let r = Repo::new();
    r.write("a", AFTER);
    let events = |old: &str| {
        [
            json!({"type":"user","timestamp":10,"uuid":"key","message":{"content":"go"}}),
            json!({"type":"user","timestamp":11,"toolUseResult":{"filePath":"a",
            "originalFile":format!("{old}\nunchanged\n"),
            "structuredPatch":[{"oldStart":1,"oldLines":1,"newStart":1,"newLines":1,
                "lines":[format!("-{old}"),"+agent"]}]}}),
            json!({"type":"system","timestamp":20,"subtype":"stop"}),
        ]
    };
    let old = r.attach(Agent::Claude, &events("old"));
    let log = r.runtime.join("transcript.jsonl");
    let before = disk::metadata(&log).unwrap();
    let file = r.state("a");
    let rewritten: String = events("bad").iter().map(|e| format!("{e}\n")).collect();
    disk::write(&log, &rewritten).unwrap();
    let after = disk::metadata(&log).unwrap();
    assert_eq!(
        (
            fs::file_id(&log, &after).unwrap(),
            after.len(),
            disk::read_to_string(&log).unwrap()
        ),
        (fs::file_id(&log, &before).unwrap(), before.len(), rewritten)
    );
    assert_eq!(
        r.preview(old).unwrap_err().to_string(),
        t!("会话、目录或文件已变化，请重新打开改动面板")
    );
    assert_eq!(r.state("a"), file);
}

#[path = "recovery_tests.rs"]
mod recovery;
