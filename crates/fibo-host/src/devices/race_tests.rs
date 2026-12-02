//! The host and `fibo remote` change the phones at once: nothing they do may be lost, and
//! a phone unpaired stays unpaired. Workers start together (a barrier, or a pipe between
//! processes) and every assertion is on the end state, so no timing is assumed.
use super::*;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Barrier};

const WORKERS: usize = 8;
const ROUNDS: usize = 10;
const SOCKET_ENV: &str = "MOORING_DEVICES_RACE_SOCKET";
const WORKER_ENV: &str = "MOORING_DEVICES_RACE_WORKER";

struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("kl-race-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn socket(&self) -> PathBuf {
        self.0.join("workbench.sock")
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn kept(worker: usize, round: usize) -> String {
    format!("w{worker}-kept{round}")
}
fn unpaired(worker: usize, round: usize) -> String {
    format!("w{worker}-gone{round}")
}

/// One worker's share: every kind of change, each against what the others are changing.
/// Returns everything that went wrong, so a failure shows all of it and not only the first.
fn churn(socket: &Path, worker: usize) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut removed = HashSet::new();
    for round in 0..ROUNDS {
        let (keep, go) = (kept(worker, round), unpaired(worker, round));
        let step = || -> io::Result<()> {
            add(socket, &keep, Role::View)?;
            add(socket, &go, Role::Full)?;
            set_role(socket, &keep, Role::Answer)?;
            kick(socket, &keep)?;
            remove(socket, &go).map(drop)
        };
        match step() {
            Ok(()) => {
                removed.insert(go);
            }
            Err(e) => wrong.push(format!("{keep}: {:?}: {e}", e.kind())),
        }
        if let Some(back) = load(socket).iter().find(|d| removed.contains(&d.name)) {
            wrong.push(format!("{} 取消配对后又出现了", back.name));
        }
    }
    wrong
}

/// What `WORKERS` finished churns must leave, whichever way they interleaved.
fn assert_settled(socket: &Path) {
    let devices = load(socket);
    let names: HashSet<&str> = devices.iter().map(|d| d.name.as_str()).collect();
    let mut lost = Vec::new();
    for worker in 0..WORKERS {
        for round in 0..ROUNDS {
            let name = kept(worker, round);
            match devices.iter().find(|d| d.name == name) {
                None => lost.push(format!("{name} 丢了")),
                Some(d) if d.role != Role::Answer => lost.push(format!("{name} 的权限丢了")),
                Some(d) if d.kicked == 0 => lost.push(format!("{name} 的断开丢了")),
                Some(_) => (),
            }
            let name = unpaired(worker, round);
            if names.contains(name.as_str()) {
                lost.push(format!("{name} 复活了"));
            }
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
    assert_eq!(devices.len(), WORKERS * ROUNDS, "多出了设备");
    assert_eq!(
        revoked(socket).iter().collect::<HashSet<_>>().len(),
        WORKERS * ROUNDS,
        "撤销名单丢了路由"
    );
    assert_no_temporaries(socket);
}

fn assert_no_temporaries(socket: &Path) {
    let left: Vec<_> = std::fs::read_dir(socket.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .filter(|n| n.to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(left.is_empty(), "留下了临时文件：{left:?}");
}

#[test]
fn threads_changing_the_phones_lose_nothing_and_revive_nothing() {
    let dir = Dir::new();
    let barrier = Arc::new(Barrier::new(WORKERS));
    let workers: Vec<_> = (0..WORKERS)
        .map(|worker| {
            let (socket, barrier) = (dir.socket(), barrier.clone());
            std::thread::spawn(move || {
                barrier.wait();
                churn(&socket, worker)
            })
        })
        .collect();
    let wrong: Vec<String> = workers
        .into_iter()
        .flat_map(|w| w.join().unwrap())
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_settled(&dir.socket());
}

/// Not a test of its own: `processes_changing_the_phones_...` runs this binary on it.
#[test]
#[ignore = "run by processes_changing_the_phones_lose_nothing_and_revive_nothing"]
fn one_writer_process() {
    let (Ok(socket), Ok(worker)) = (std::env::var(SOCKET_ENV), std::env::var(WORKER_ENV)) else {
        return;
    };
    // Written directly: the test harness keeps `println!` to itself until the test ends.
    let mut out = io::stdout();
    writeln!(out, "ready").unwrap();
    out.flush().unwrap();
    // Waits until the parent has every process ready and closes this pipe.
    io::stdin().read_to_end(&mut Vec::new()).unwrap();
    let wrong = churn(Path::new(&socket), worker.parse().unwrap());
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn processes_changing_the_phones_lose_nothing_and_revive_nothing() {
    let dir = Dir::new();
    let mut children: Vec<(Child, BufReader<std::process::ChildStdout>)> = (0..WORKERS)
        .map(|worker| {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "--ignored", "--nocapture"])
                .arg("devices::race_tests::one_writer_process")
                .env(SOCKET_ENV, dir.socket())
                .env(WORKER_ENV, worker.to_string())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let stdout = BufReader::new(child.stdout.take().unwrap());
            (child, stdout)
        })
        .collect();
    for (_, stdout) in &mut children {
        let mut line = String::new();
        while !line.trim_end().ends_with("ready") {
            line.clear();
            assert_ne!(stdout.read_line(&mut line).unwrap(), 0, "写进程没有就绪");
        }
    }
    for (child, _) in &mut children {
        drop(child.stdin.take());
    }
    let mut wrong = Vec::new();
    for (mut child, mut stdout) in children {
        let mut said = String::new();
        stdout.read_to_string(&mut said).unwrap();
        if !child.wait().unwrap().success() {
            wrong.push(said);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_settled(&dir.socket());
}

#[test]
fn retrying_a_revocation_with_its_route_already_on_disk_does_not_duplicate_it() {
    let dir = Dir::new();
    let socket = dir.socket();
    let (device, _) = add(&socket, "unchanged phone", Role::View).unwrap();
    let route = device.route_hash().unwrap();
    // The revocation record reached disk before a failed device-table update.
    std::fs::write(revoked_file(&socket), &route).unwrap();
    assert_eq!(routes(&load(&socket)), std::slice::from_ref(&route));

    assert_eq!(remove(&socket, &device.id).unwrap().id, device.id);
    assert!(load(&socket).is_empty());
    assert_eq!(revoked(&socket), [route]);
}

#[test]
fn preparing_more_revocations_does_not_evict_committed_history_at_capacity() {
    let dir = Dir::new();
    let socket = dir.socket();
    let (removing, _) = add(&socket, "cancelled revoke", Role::View).unwrap();
    let (remaining, _) = add(&socket, "another paired phone", Role::View).unwrap();
    let history: Vec<_> = (0..wire::MAX_ROUTES).map(|n| format!("{n:064x}")).collect();
    let route = removing.route_hash().unwrap();
    let other = remaining.route_hash().unwrap();
    let mut records = history.clone();
    records.push(other);
    records.push(route);
    std::fs::write(revoked_file(&socket), records.join("\n")).unwrap();

    stage_revocations(&socket, &[remaining], &[removing]).unwrap();
    assert_eq!(revoked(&socket), records);
    assert_eq!(
        load(&socket).len(),
        2,
        "the device-table commit was never made"
    );
}

/// Each phone ever added ends up exactly one of paired or revoked, however `clear` and `add`
/// (`--new-code` beside a pairing in the App) fall.
#[test]
fn clearing_beside_pairing_leaves_each_phone_paired_or_revoked() {
    let dir = Dir::new();
    let barrier = Arc::new(Barrier::new(WORKERS));
    let pairing: Vec<_> = (1..WORKERS)
        .map(|worker| {
            let (socket, barrier) = (dir.socket(), barrier.clone());
            std::thread::spawn(move || {
                barrier.wait();
                (0..ROUNDS)
                    .map(|round| add(&socket, &kept(worker, round), Role::View).map(|(d, _)| d))
                    .collect::<io::Result<Vec<Device>>>()
            })
        })
        .collect();
    barrier.wait();
    for _ in 0..ROUNDS {
        clear(&dir.socket()).unwrap();
    }
    let added: Vec<Device> = pairing
        .into_iter()
        .flat_map(|w| w.join().unwrap().unwrap())
        .collect();
    let socket = dir.socket();
    let paired = routes(&load(&socket));
    let gone = revoked(&socket);
    for device in added {
        let hash = device.route_hash().unwrap();
        assert!(
            paired.contains(&hash) != gone.contains(&hash),
            "{} 应当只在已配对或已撤销其中一处",
            device.name
        );
    }
    assert_no_temporaries(&socket);
}

/// The lock does not recognise its own process: a second open file waits like anyone else. This
/// is what keeps the host's threads apart, and why nothing may lock while holding the lock.
#[test]
fn the_lock_excludes_another_open_file_in_this_process_and_is_private() {
    let dir = Dir::new();
    let socket = dir.socket();
    let try_lock = || {
        let other = std::fs::File::open(socket.with_file_name("remote-devices.lock")).unwrap();
        // A whole-file lock also covers the byte reserved by the Windows device lock.
        other.try_lock().is_ok()
    };
    let held = lock(&socket).unwrap();
    assert!(!try_lock(), "持锁时第二个 fd 不该拿到");
    let mut stamp = [0; 32];
    std::fs::File::open(socket.with_file_name("remote-devices.lock"))
        .unwrap()
        .read_exact(&mut stamp)
        .expect("等待方应当能读取持有者标记");
    assert!(stamp.iter().all(u8::is_ascii_hexdigit), "标记应当是 UUID");
    drop(held);
    // Not at once: a process another thread is spawning right now copied the open files, this
    // one too, and the lock lasts until its exec closes that copy (tens of milliseconds
    // under load). Windows can also defer releasing locks after the handle closes.
    let released = std::time::Instant::now();
    while !try_lock() {
        assert!(
            released.elapsed() < std::time::Duration::from_secs(30),
            "放锁后应当能拿到"
        );
        std::thread::yield_now();
    }
    // Windows has no mode bits; who may open the file there is its ACL's business.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(socket.with_file_name("remote-devices.lock"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn a_failed_write_leaves_no_temporary() {
    let dir = Dir::new();
    let socket = dir.socket();
    // A directory where the file goes: the temporary is written, the rename fails.
    std::fs::create_dir(file(&socket)).unwrap();
    assert!(save(&socket, &[]).is_err());
    assert!(file(&socket).is_dir());
    assert_no_temporaries(&socket);
}

/// A process killed between writing and renaming cannot clean up after itself, and what it
/// leaves holds every key, so the next change removes it, and nothing else.
#[test]
fn the_next_change_removes_what_a_killed_write_left_and_nothing_else() {
    let dir = Dir::new();
    let socket = dir.socket();
    let id = "0123456789abcdef0123456789abcdef";
    let abandoned = format!("remote-devices.4242.{id}.tmp");
    let unrelated = [
        "remote-devices.notes.tmp".to_owned(),
        "remote-devices.4242.tmp".to_owned(),
        "remote-devices.4242.short.tmp".to_owned(),
        format!("remote-devices.x.{id}.tmp"),
        format!("remote-devices.4242.{id}.tmp.bak"),
        format!("remote-routes-revoked.4242.{id}.tmp"),
        format!("machine-id.4242.{id}.tmp"),
    ];
    std::fs::write(dir.0.join(&abandoned), "keys").unwrap();
    for name in &unrelated {
        std::fs::write(dir.0.join(name), "other").unwrap();
    }
    let (device, _) = add(&socket, "iPhone", Role::Full).unwrap();
    assert!(!dir.0.join(&abandoned).exists(), "残留的临时文件还在");
    for name in &unrelated {
        assert!(dir.0.join(name).exists(), "{name} 不该被删");
    }
    // Left again, it goes on the way out of a removal too.
    std::fs::write(dir.0.join(&abandoned), "keys").unwrap();
    remove(&socket, &device.id).unwrap();
    assert!(!dir.0.join(&abandoned).exists(), "残留的临时文件还在");
}

/// #128: phones paired at once on a machine without a code yet, `--new-code` run beside
/// them, and every first start asking for the machine's id: each one gets what the others
/// get, none fails on another's temporary, and no retired code is lost.
#[test]
fn first_pairings_at_once_share_one_code_and_one_machine_id() {
    let dir = Dir::new();
    let barrier = Arc::new(Barrier::new(WORKERS));
    let workers: Vec<_> = (0..WORKERS)
        .map(|_| {
            let (socket, barrier) = (dir.socket(), barrier.clone());
            std::thread::spawn(move || {
                barrier.wait();
                let code = machine_code(&socket, false).map(|c| c.text());
                let id = machine(&socket).map(|m| m.id);
                (code, id)
            })
        })
        .collect();
    let got: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
    let codes: HashSet<String> = got
        .iter()
        .map(|(c, _)| c.as_ref().expect("配对码出错").clone())
        .collect();
    let ids: HashSet<String> = got
        .iter()
        .map(|(_, i)| i.as_ref().expect("machine-id 出错").clone())
        .collect();
    assert_eq!(codes.len(), 1, "同时首次配对拿到了不同的码：{codes:?}");
    assert_eq!(ids.len(), 1, "同时首次启动拿到了不同的 id：{ids:?}");
    assert_eq!(
        machine_code(&dir.socket(), false).unwrap().text(),
        *codes.iter().next().unwrap()
    );
    assert_eq!(
        machine(&dir.socket()).unwrap().id,
        *ids.iter().next().unwrap()
    );

    let barrier = Arc::new(Barrier::new(WORKERS));
    let workers: Vec<_> = (0..WORKERS)
        .map(|_| {
            let (socket, barrier) = (dir.socket(), barrier.clone());
            std::thread::spawn(move || {
                barrier.wait();
                machine_code(&socket, true).map(|c| c.text())
            })
        })
        .collect();
    let replaced: Vec<String> = workers
        .into_iter()
        .map(|w| w.join().unwrap().expect("--new-code 出错"))
        .collect();
    // The first code and every replacement but the one kept are retired, none dropped.
    let retired: HashSet<String> = retired(&dir.socket()).into_iter().collect();
    let current = machine_code(&dir.socket(), false).unwrap().text();
    let first = codes.into_iter().next().unwrap();
    for code in replaced.iter().chain([&first]).filter(|c| **c != current) {
        let hash = wire::token_hash(&Code::parse(code).unwrap().token());
        assert!(retired.contains(&hash), "换下的码没进 retired：{code}");
    }
    assert_no_temporaries(&dir.socket());
}

/// #128 item 5: what builds before the fix left under a fixed name (the device list's held
/// every key) goes with the next change.
#[test]
fn fixed_name_temporaries_of_older_builds_are_removed() {
    let dir = Dir::new();
    for name in OLD_TEMPORARIES {
        std::fs::write(dir.0.join(name), "old").unwrap();
    }
    add(&dir.socket(), "iPhone", Role::Full).unwrap();
    for name in OLD_TEMPORARIES {
        assert!(!dir.0.join(name).exists(), "{name} 还在");
    }
}

/// A stopped writer must not leave every later pairing request waiting forever. Releasing
/// the lock after the receive deadline also makes the old blocking implementation fail
/// this test without leaving a hung test thread behind.
#[test]
fn a_stalled_writer_times_out_without_changing_the_device_list() {
    let dir = Dir::new();
    add(&dir.socket(), "kept", Role::View).unwrap();
    let before = std::fs::read(file(&dir.socket())).unwrap();
    let held = lock(&dir.socket()).unwrap();
    let (sent, received) = std::sync::mpsc::channel();
    let socket = dir.socket();
    let writer = std::thread::spawn(move || {
        sent.send(add(&socket, "must not appear", Role::Full).map(|_| ()))
            .unwrap();
    });
    let result = received.recv_timeout(std::time::Duration::from_secs(6));
    drop(held);
    writer.join().unwrap();
    let error = result
        .expect("pairing did not return while the lock was held")
        .expect_err("a pairing without the lock must fail");
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert_eq!(std::fs::read(file(&dir.socket())).unwrap(), before);
    add(&dir.socket(), "after release", Role::Full).unwrap();
    assert_eq!(load(&dir.socket()).len(), 2);
}

/// A lock that keeps changing hands is busy, not stalled: a pairing waits for its turn
/// past the stalled-writer limit. Each holder stamps the lock file; here one holder
/// stamps as the next would, so no gap lets the waiter in early by luck.
#[test]
fn a_lock_changing_hands_past_the_limit_is_waited_for() {
    use std::io::{Seek, SeekFrom};
    let dir = Dir::new();
    let mut held = lock(&dir.socket()).unwrap();
    let socket = dir.socket();
    let waiter = std::thread::spawn(move || add(&socket, "waited", Role::View).map(drop));
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_secs(7) {
        std::thread::sleep(std::time::Duration::from_millis(100));
        held.seek(SeekFrom::Start(0)).unwrap();
        held.write_all(uuid::Uuid::new_v4().simple().to_string().as_bytes())
            .unwrap();
    }
    drop(held);
    waiter
        .join()
        .unwrap()
        .expect("等的是一把一直在换手的锁，不该超时");
    assert_eq!(load(&dir.socket()).len(), 1);
}
