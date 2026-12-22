use super::*;
use std::path::PathBuf;

struct Db {
    dir: PathBuf,
}
impl Drop for Db {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
impl Db {
    fn empty() -> Self {
        let dir = std::env::temp_dir().join(format!("fibo-reclaim-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    /// A WAL database from before new workspaces enabled incremental vacuum.
    fn new() -> Self {
        let db = Self::empty();
        db.open()
            .execute_batch(
                "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
                 CREATE TABLE rows(id INTEGER PRIMARY KEY, text TEXT NOT NULL);",
            )
            .unwrap();
        db
    }
    fn open(&self) -> Connection {
        let c = Connection::open(self.dir.join("workbench.sqlite")).unwrap();
        c.busy_timeout(Duration::from_secs(5)).unwrap();
        c
    }
    /// About `mb` megabytes of rows written, then deleted: what a re-read session leaves.
    fn churn(&self, db: &Connection, mb: usize) {
        let tx = db.unchecked_transaction().unwrap();
        for n in 0..mb * 64 {
            tx.execute(
                "INSERT INTO rows(text) VALUES(?1)",
                [format!("{n}{}", "x".repeat(16 * 1024))],
            )
            .unwrap();
        }
        tx.commit().unwrap();
        db.execute("DELETE FROM rows", []).unwrap();
    }
    fn free(&self, db: &Connection) -> i64 {
        pragma(db, "freelist_count").unwrap()
    }
    fn size(&self, db: &Connection) -> u64 {
        db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        std::fs::metadata(self.dir.join("workbench.sqlite"))
            .unwrap()
            .len()
    }
}

#[test]
fn the_first_maintenance_pass_never_rewrites_a_fresh_workspace() {
    let fresh = Db::empty();
    let (host, _) = super::super::Store::open(&fresh.dir).unwrap();
    let db = fresh.open();
    assert_eq!(reclaim(&db).unwrap(), Reclaimed::Nothing);
    assert_eq!(pragma(&db, "auto_vacuum").unwrap(), INCREMENTAL);
    drop(host);

    // A populated pre-versioning database still waits for the background pass.
    let old = Db::new();
    let (_host, _) = super::super::Store::open(&old.dir).unwrap();
    let db = old.open();
    assert_eq!(pragma(&db, "auto_vacuum").unwrap(), 0);
    assert_eq!(reclaim(&db).unwrap(), Reclaimed::Converted);
}

#[test]
fn a_database_from_before_is_switched_once_and_shrinks() {
    let d = Db::new();
    let db = d.open();
    d.churn(&db, 20);
    assert!(d.free(&db) > 4000, "the deleted rows stay as free pages");
    let before = d.size(&db);
    assert!(before > 20 << 20, "and the file keeps their size: {before}");

    assert_eq!(reclaim(&db).unwrap(), Reclaimed::Converted);
    assert_eq!(pragma(&db, "auto_vacuum").unwrap(), INCREMENTAL);
    assert_eq!(d.free(&db), 0);
    assert!(d.size(&db) < 1 << 20, "the file gave the space back");
    // Converted once: the next pass has nothing to do.
    assert_eq!(reclaim(&db).unwrap(), Reclaimed::Nothing);
}

#[test]
fn later_deletes_are_handed_back_without_another_vacuum() {
    let d = Db::new();
    let db = d.open();
    reclaim(&db).unwrap();
    d.churn(&db, 20);
    let free = d.free(&db);
    assert!(free > 4000);

    let Reclaimed::Pages(handed) = reclaim(&db).unwrap() else {
        panic!("expected pages handed back");
    };
    assert!(handed >= free - KEEP_FREE, "{handed} of {free}");
    assert!(d.free(&db) < KEEP_FREE);
    assert!(d.size(&db) < 12 << 20);
}

/// One step is a whole step: a pass over 300 000 free pages must not move one per pause.
#[test]
fn one_step_hands_back_a_full_step_of_pages() {
    let d = Db::new();
    let db = d.open();
    reclaim(&db).unwrap();
    d.churn(&db, 10);
    let free = d.free(&db);
    assert!(free > STEP);
    step(&db).unwrap();
    assert_eq!(d.free(&db), free - STEP);
}

#[test]
fn a_few_free_pages_are_left_for_the_next_inserts() {
    let d = Db::new();
    let db = d.open();
    reclaim(&db).unwrap();
    d.churn(&db, 2);
    assert!(d.free(&db) > 0);
    assert_eq!(reclaim(&db).unwrap(), Reclaimed::Nothing);
}

/// The host keeps its own connections open, with cached statements and readers in flight:
/// the pass works alongside them and they keep working after it.
#[test]
fn the_hosts_open_connections_keep_working() {
    let d = Db::new();
    let host = d.open();
    d.churn(&host, 10);
    host.prepare_cached("INSERT INTO rows(text) VALUES(?1)")
        .unwrap()
        .execute(["before"])
        .unwrap();
    let reader = d.open();
    let read = reader.unchecked_transaction().unwrap();
    let seen: i64 = read
        .query_row("SELECT count(*) FROM rows", [], |r| r.get(0))
        .unwrap();

    let pass = d.open();
    assert_eq!(reclaim(&pass).unwrap(), Reclaimed::Converted);

    // The reader's snapshot still reads, and so does the database after it lets go.
    let again: i64 = read
        .query_row("SELECT count(*) FROM rows", [], |r| r.get(0))
        .unwrap();
    assert_eq!(again, seen);
    drop(read);
    host.prepare_cached("INSERT INTO rows(text) VALUES(?1)")
        .unwrap()
        .execute(["after"])
        .unwrap();
    let texts: Vec<String> = host
        .prepare("SELECT text FROM rows ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(texts, ["before", "after"]);
}

fn wal_size(d: &Db) -> u64 {
    std::fs::metadata(d.dir.join("workbench.sqlite-wal")).map_or(0, |m| m.len())
}

/// The whole pass over a database an older build filled with tool output, the host's own
/// connection still open on it: the output, the pages it took and the write-ahead log go.
#[test]
fn a_pass_shrinks_a_database_full_of_tool_output() {
    let d = Db::empty();
    let index = crate::log_index::Index::open(&d.dir, vec![]).unwrap();
    let db = d.open();
    reclaim(&db).unwrap();
    let tx = db.unchecked_transaction().unwrap();
    for n in 0..5000 {
        tx.execute(
            "INSERT INTO session_records VALUES('log',1,?1,0,10,'tool_result',?2,'c',0)",
            rusqlite::params![n, "x".repeat(8192)],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    assert!(wal_size(&d) > 2 * KEEP_WAL, "one large transaction");

    pass(&d.dir).unwrap();
    assert_eq!(wal_size(&d), 0);
    let file = std::fs::metadata(d.dir.join("workbench.sqlite")).unwrap();
    assert!(file.len() < 12 << 20, "{} bytes left", file.len());
    let rows: i64 = db
        .query_row("SELECT count(*) FROM session_records", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 5000);
    drop((index, db));
}

/// A reader in the middle of the write-ahead log keeps it: the pass gives up at once instead
/// of holding the host's writes back until the reader is done, and the next one cuts it.
#[test]
fn a_reader_keeps_the_write_ahead_log_without_a_wait() {
    let d = Db::new();
    let db = d.open();
    let reader = d.open();
    d.churn(&db, 1);
    let read = reader.unchecked_transaction().unwrap();
    read.query_row("SELECT count(*) FROM rows", [], |_| Ok(()))
        .unwrap();
    d.churn(&db, 1);

    let began = std::time::Instant::now();
    assert!(!cut_wal(&db).unwrap());
    assert!(began.elapsed() < BUSY, "waited {:?}", began.elapsed());
    assert!(wal_size(&d) > 0);
    d.open().execute("DELETE FROM rows", []).unwrap();

    drop(read);
    assert!(cut_wal(&db).unwrap());
    assert_eq!(wal_size(&d), 0);
}
