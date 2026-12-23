//! A folder this user may not read must not stop the other sessions from being read, nor
//! make what was read under it look deleted.
use super::*;
use std::os::unix::fs::PermissionsExt;

/// `dir` closed to this user until dropped, so the fixture can be removed.
struct Closed(PathBuf);
impl Closed {
    fn new(dir: &Path) -> Option<Self> {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o000)).unwrap();
        let closed = Self(dir.to_owned());
        // Root reads it anyway: nothing to test there.
        fs::read_dir(dir).is_err().then_some(closed)
    }
}
impl Drop for Closed {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
    }
}

fn ids(index: &Index) -> Vec<String> {
    let mut ids: Vec<_> = (index.cached().unwrap().into_iter())
        .map(|t| t.cli_id)
        .collect();
    ids.sort();
    ids
}
fn recover(index: &mut Index, scopes: &[PathBuf]) {
    index.queue_recovery(scopes).unwrap();
    let mut recovery = Recovery::new(index, scopes);
    while !recovery.step(index).unwrap().0 {}
    index.finish_recovery(scopes).unwrap();
}

#[test]
fn the_first_walk_passes_a_closed_folder_and_reads_it_once_opened() {
    let f = Fixture::new();
    let (closed, open) = (f.0.join("logs/a-closed"), f.0.join("logs/b-open"));
    for (dir, id) in [(&closed, "hidden"), (&open, "seen")] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(format!("{id}.jsonl")), line(id)).unwrap();
    }
    let Some(lock) = Closed::new(&closed) else {
        return;
    };
    let mut i = f.index();
    i.initialize().unwrap();
    i.bootstrap().unwrap();
    assert_eq!(ids(&i), ["seen"]);
    assert!(i.recovery_scopes().unwrap().is_empty(), "nothing to repair");

    drop(lock);
    let waiting = i.recovery_scopes().unwrap();
    assert_eq!(waiting, [closed]);
    recover(&mut i, &waiting);
    assert_eq!(ids(&i), ["hidden", "seen"]);
    assert!(i.recovery_scopes().unwrap().is_empty());
}

#[test]
fn a_repair_passes_a_closed_folder_and_keeps_what_was_read_there() {
    let f = Fixture::new();
    let root = f.0.join("logs");
    let closed = root.join("closed");
    fs::create_dir_all(&closed).unwrap();
    fs::write(closed.join("kept.jsonl"), line("kept")).unwrap();
    let mut i = f.index();
    i.initialize().unwrap();
    i.bootstrap().unwrap();
    assert_eq!(ids(&i), ["kept"]);

    let Some(lock) = Closed::new(&closed) else {
        return;
    };
    fs::write(root.join("new.jsonl"), line("new")).unwrap();
    recover(&mut i, std::slice::from_ref(&root));
    assert_eq!(ids(&i), ["kept", "new"]);
    // An event naming a log in there is passed over too.
    i.update_or_set_aside(Agent::Codex, &closed.join("kept.jsonl"))
        .unwrap();
    recover(&mut i, std::slice::from_ref(&closed));
    assert_eq!(ids(&i), ["kept", "new"]);

    drop(lock);
    assert_eq!(i.recovery_scopes().unwrap(), [closed]);
}
