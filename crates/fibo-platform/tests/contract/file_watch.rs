use fibo_platform::file_watch::{Batch, Watch, flag, normalized};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn start(roots: &[PathBuf], since: u64) -> Option<Watch> {
    Some(Watch::start(roots, since).unwrap())
}

fn dir(name: &str) -> PathBuf {
    normalized(&crate::scratch(name)).unwrap()
}

/// Waits for the batch that `found` likes, and says what came meanwhile if none does.
fn wait(watch: &Watch, what: &str, mut found: impl FnMut(&Batch) -> bool) {
    let until = Instant::now() + Duration::from_secs(15);
    let mut seen = vec![];
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match watch.rx.recv_timeout(left) {
            Ok(batch) => {
                if found(&batch) {
                    return;
                }
                seen.extend(batch.events);
            }
            Err(_) => panic!("{what}; saw {seen:?}"),
        }
    }
}

fn is(batch: &Batch, path: &Path) -> bool {
    batch.events.iter().any(|e| e.path == path)
}

fn wait_after_restart(watch: &Watch, root: &Path, offline_file: &Path) {
    // macOS history can end without the offline event or a scan flag. The caller
    // reconciles its roots in that case. Other backends still owe a scan request.
    if !Watch::needs_startup_reconciliation() {
        wait(
            watch,
            "the change was neither replayed nor asked for",
            |b| {
                b.events.iter().any(|event| {
                    event.path == offline_file
                        || (event.path == root && event.flags & flag::SCAN != 0)
                })
            },
        );
    }
    let live = root.join("after-restart.jsonl");
    std::fs::write(&live, "live\n").unwrap();
    wait(watch, "the restarted watch missed a new live write", |b| {
        is(b, &live)
    });
}

/// Long enough for a stream that just started to be listening: FSEvents' start is not a
/// promise that the next write is seen as new, only that it is seen.
fn settle() {
    std::thread::sleep(Duration::from_millis(300));
}

#[test]
fn a_new_file_under_a_root_is_reported() {
    let root = dir("watch-new-file");
    let Some(watch) = start(std::slice::from_ref(&root), Watch::current_id()) else {
        return;
    };
    settle();
    let file = root.join("one.jsonl");
    std::fs::write(&file, "x\n").unwrap();
    wait(&watch, "the new file was not reported", |b| is(b, &file));
}

#[test]
fn a_file_in_a_new_directory_is_found() {
    let root = dir("watch-new-dir");
    let Some(watch) = start(std::slice::from_ref(&root), Watch::current_id()) else {
        return;
    };
    settle();
    let sub = root.join("a/b");
    std::fs::create_dir_all(&sub).unwrap();
    let file = sub.join("one.jsonl");
    std::fs::write(&file, "x\n").unwrap();
    // The directory's own event is enough: it means looking through it.
    let a = root.join("a");
    wait(&watch, "the new directory was not reported", |b| {
        b.events
            .iter()
            .any(|e| e.path == file || (e.path.starts_with(&a) && e.flags & flag::IS_DIR != 0))
    });
    // And from now on changes below it are seen too.
    settle();
    let second = sub.join("two.jsonl");
    std::fs::write(&second, "x\n").unwrap();
    wait(&watch, "a file below it was not reported", |b| {
        is(b, &second)
    });
}

#[test]
fn a_root_that_appears_later_is_watched() {
    let base = dir("watch-later");
    let root = base.join("not/yet");
    let Some(watch) = start(std::slice::from_ref(&root), Watch::current_id()) else {
        return;
    };
    settle();
    std::fs::create_dir_all(&root).unwrap();
    wait(&watch, "the root's arrival was not reported", |b| {
        b.events.iter().any(|e| e.path.starts_with(&root))
    });
    settle();
    let file = root.join("one.jsonl");
    std::fs::write(&file, "x\n").unwrap();
    wait(&watch, "a file in it was not reported", |b| is(b, &file));
}

#[test]
fn what_is_beside_a_root_is_not_reported() {
    let base = dir("watch-beside");
    let root = base.join("logs");
    std::fs::create_dir_all(&root).unwrap();
    let Some(watch) = start(std::slice::from_ref(&root), Watch::current_id()) else {
        return;
    };
    settle();
    let beside = base.join("elsewhere.db");
    std::fs::write(&beside, "x").unwrap();
    let file = root.join("one.jsonl");
    std::fs::write(&file, "x\n").unwrap();
    wait(&watch, "the file in the root was not reported", |b| {
        assert!(!is(b, &beside), "reported a file outside the root");
        is(b, &file)
    });
}

#[test]
fn a_followed_file_reports_an_append_while_its_writer_keeps_it_open() {
    let root = dir("watch-follow");
    let file = root.join("one.jsonl");
    let mut writer = std::fs::File::create(&file).unwrap();
    let Some(watch) = start(std::slice::from_ref(&root), Watch::current_id()) else {
        return;
    };
    assert_eq!(
        watch.follow(std::slice::from_ref(&file)).unwrap(),
        vec![file.clone()]
    );
    assert_eq!(
        watch.follow(std::slice::from_ref(&file)).unwrap(),
        Vec::<PathBuf>::new(),
        "followed already"
    );
    // A file that is not there is no failure, and not followed.
    let absent = root.join("absent.jsonl");
    assert_eq!(
        watch.follow(&[file.clone(), absent]).unwrap(),
        Vec::<PathBuf>::new()
    );
    // Whatever creating it queued is not the answer.
    settle();
    while watch.rx.try_recv().is_ok() {}
    writer.write_all(b"x\n").unwrap();
    writer.flush().unwrap();
    wait(&watch, "the append was not reported", |b| is(b, &file));
    drop(writer);
}

#[test]
fn watching_resumes_after_an_offline_change() {
    let root = dir("watch-restart");
    let Some(watch) = start(std::slice::from_ref(&root), Watch::current_id()) else {
        return;
    };
    settle();
    let first = root.join("one.jsonl");
    std::fs::write(&first, "x\n").unwrap();
    let mut checkpoint = 0;
    wait(&watch, "the first file was not reported", |b| {
        for e in &b.events {
            checkpoint = checkpoint.max(e.id);
        }
        is(b, &first)
    });
    drop(watch);
    let second = root.join("two.jsonl");
    std::fs::write(&second, "x\n").unwrap();
    let watch = start(std::slice::from_ref(&root), checkpoint).unwrap();
    wait_after_restart(&watch, &root, &second);
}

#[test]
fn starting_from_now_does_not_ask_for_a_look() {
    let root = dir("watch-from-now");
    let Some(watch) = start(std::slice::from_ref(&root), Watch::current_id()) else {
        return;
    };
    settle();
    let file = root.join("one.jsonl");
    std::fs::write(&file, "x\n").unwrap();
    wait(&watch, "the file was not reported", |b| {
        for e in &b.events {
            assert_eq!(e.flags & flag::SCAN, 0, "{e:?}");
        }
        is(b, &file)
    });
}

#[test]
fn a_root_that_goes_away_says_so() {
    let base = dir("watch-root-gone");
    let root = base.join("logs");
    std::fs::create_dir_all(&root).unwrap();
    let Some(watch) = start(std::slice::from_ref(&root), Watch::current_id()) else {
        return;
    };
    settle();
    std::fs::rename(&root, base.join("moved")).unwrap();
    wait(&watch, "the root's move was not reported", |b| {
        b.events.iter().any(|e| e.flags & flag::ROOT_CHANGED != 0)
    });
}

#[test]
fn the_same_checkpoint_can_be_used_twice() {
    let root = dir("watch-now-twice");
    let now = Watch::current_id();
    let Some(first) = start(std::slice::from_ref(&root), now) else {
        return;
    };
    settle();
    drop(first);
    let file = root.join("while-away.jsonl");
    std::fs::write(&file, "x\n").unwrap();
    let watch = start(std::slice::from_ref(&root), now).unwrap();
    wait_after_restart(&watch, &root, &file);
}

#[test]
fn the_notifier_reports_a_file_as_if_it_changed() {
    let root = dir("watch-notifier");
    let Some(watch) = start(std::slice::from_ref(&root), Watch::current_id()) else {
        return;
    };
    let file = root.join("told.jsonl");
    watch.notifier().file(file.clone());
    wait(&watch, "the notifier's file was not reported", |b| {
        is(b, &file)
    });
}

/// One log that cannot be opened (written by `sudo claude`, say) leaves the others followed.
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_opened_does_not_keep_the_others_from_being_followed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("fibo-follow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let (closed, open) = (dir.join("closed"), dir.join("open"));
    std::fs::write(&closed, "a").unwrap();
    std::fs::write(&open, "a").unwrap();
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
    let watch = Watch::start(std::slice::from_ref(&dir), Watch::current_id()).unwrap();
    let added = watch.follow(&[closed, open.clone()]).unwrap();
    assert!(added.contains(&open), "{added:?}");
    drop(watch);
    std::fs::remove_dir_all(dir).unwrap();
}
