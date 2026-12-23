//! The real program: a host leaves a copy before its build first starts, a spoilt database
//! keeps it from starting, and `fibo backup restore` makes it start again with the user's
//! data and the conversations read again from their logs.
#![cfg(unix)]
#[path = "support/tied.rs"]
mod tied;
use fibo_core::{model::*, protocol::*};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};
use tied::{SpawnTied, Tied};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        // Short: the socket's path has a limit.
        let id = uuid::Uuid::new_v4().simple().to_string();
        let root = std::env::temp_dir().join(format!("kl-{}", &id[..12]));
        fibo_platform::fs::create_private_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let logs = root.join("home/.codex/sessions");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(
            logs.join("rollout-talk.jsonl"),
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"talk\",\"cwd\":\"/tmp\"}}\n",
        )
        .unwrap();
        Self(root)
    }
    fn runtime(&self) -> PathBuf {
        self.0.join("r")
    }
    fn fibo(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fibo"));
        command
            .args(args)
            .arg("--runtime")
            .arg(self.runtime())
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("HOME", self.0.join("home"))
            .env("MOORING_LANG", "en")
            .current_dir(&self.0);
        command
    }
    fn run(&self, args: &[&str]) -> Output {
        self.fibo(args).output().unwrap()
    }
    fn serve(&self) -> Tied {
        self.fibo(&["serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn_tied()
            .unwrap()
    }
    /// The workspace once `ready`, within half a minute.
    fn until(&self, host: &mut Tied, ready: impl Fn(&Workspace) -> bool) -> Workspace {
        let socket = self.runtime().join("workbench.sock");
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            if let Ok(Reply::Workspace(w)) = rpc(&socket, &Request::Workspace) {
                if ready(&w) {
                    return w;
                }
            }
            let log = || std::fs::read_to_string(self.runtime().join("host.log"));
            assert!(host.try_wait().unwrap().is_none(), "ended: {:?}", log());
            assert!(Instant::now() < end, "not ready: {:?}", log());
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn text(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}
fn talked(w: &Workspace) -> bool {
    w.agent_sessions.iter().any(|s| s.cli_session_id == "talk")
}
fn broken(runtime: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(runtime).unwrap();
    entries
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().contains("workbench.broken-"))
        .collect()
}

#[test]
fn a_host_that_cannot_open_its_database_starts_from_the_copy_made_before_it() {
    let f = Fixture::new();
    let mut host = f.serve();
    f.until(&mut host, talked);
    let space = Edit::AddSpace(Space {
        id: "mine".into(),
        name: "Mine".into(),
        cwd: "/tmp".into(),
    });
    let socket = f.runtime().join("workbench.sock");
    rpc(
        &socket,
        &Request::Edit {
            request: Some(RequestId::fresh()),
            edit: space,
        },
    )
    .unwrap();
    drop(host);
    // The build before this one is not known: this start copies first.
    let mut host = f.serve();
    f.until(&mut host, |w| !w.spaces.is_empty());
    let listed = text(&f.run(&["backup"]));
    let name = (listed.split_whitespace())
        .find(|word| word.ends_with("-build.sqlite"))
        .unwrap_or_else(|| panic!("{listed}"))
        .to_owned();
    let refused = f.run(&["backup", "restore", &name]);
    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(text(&refused).contains("still running"), "{refused:?}");
    drop(host);

    for side in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(f.runtime().join(format!("workbench.sqlite{side}")));
    }
    std::fs::write(f.runtime().join("workbench.sqlite"), "spoilt").unwrap();
    let mut failing = f.serve();
    let end = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = failing.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < end, "started on a spoilt database");
        std::thread::sleep(Duration::from_millis(30));
    };
    assert!(!status.success());
    drop(failing);

    let restored = f.run(&["backup", "restore", &name]);
    assert!(restored.status.success(), "{}", text(&restored));
    let kept = broken(&f.runtime());
    assert_eq!(std::fs::read(&kept[0]).unwrap(), b"spoilt");
    let mut host = f.serve();
    let w = f.until(&mut host, talked);
    assert_eq!(w.spaces[0].name, "Mine");
}
