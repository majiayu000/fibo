//! What the phone v2 protocol tests share: a host of their own from the test binary
//! (`common::daemon_fixture`) and `fibo remote --stdio` speaking to it.
#![allow(dead_code)]
#[path = "../support/tied.rs"]
pub mod tied;
use fibo_core::{model::*, protocol::*};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use std::{fs, io};
pub use tied::SpawnTied;

/// A host on its own runtime and log roots, from this binary (`daemon_fixture`).
pub struct Host {
    child: tied::Tied,
    pub root: PathBuf,
}
impl Host {
    pub fn start() -> Self {
        Self::start_over(|_| ())
    }
    /// With what `seed` puts under its runtime before it starts: a first walk finds it.
    pub fn start_over(seed: impl FnOnce(&Path)) -> Self {
        let h = Self::start_empty(seed);
        h.call(Request::Edit {
            request: None,
            edit: Edit::AddSpace(Space {
                id: "s".into(),
                name: "Tests".into(),
                // Above no test's folders: a space lets a device read inside it.
                cwd: "/usr".into(),
            }),
        })
        .unwrap();
        h
    }
    pub(super) fn start_empty(seed: impl FnOnce(&Path)) -> Self {
        let root = std::env::temp_dir().join(format!("kl-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&root).unwrap();
        fs::set_permissions(&root, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        seed(&root);
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "common::daemon_fixture",
                "--nocapture",
            ])
            .env("MOORING_FIXTURE_RUNTIME", &root)
            .env("MOORING_CLAUDE_AGENTS", root.join("claude-agents"))
            .env("MOORING_CODEX_CONTROL", root.join("codex-control.sock"))
            .env("GROK_HOME", root.join("grok-home"))
            .env("MOORING_REMOTE_EXE", env!("CARGO_BIN_EXE_fibo"))
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn_tied()
            .unwrap();
        let h = Self { child, root };
        let until = Instant::now() + Duration::from_secs(30);
        while rpc(&h.socket(), &Request::Workspace).is_err() {
            assert!(Instant::now() < until, "host never listened");
            std::thread::sleep(Duration::from_millis(20));
        }
        h
    }
    pub fn socket(&self) -> PathBuf {
        self.root.join("workbench.sock")
    }
    pub fn call(&self, request: Request) -> io::Result<Reply> {
        rpc(&self.socket(), &request)
    }
    pub fn workspace(&self) -> Workspace {
        match self.call(Request::Workspace).unwrap() {
            Reply::Workspace(w) => w,
            x => panic!("{x:?}"),
        }
    }
    pub fn launch(&self, id: &str, cwd: &Path, cmd: &str) {
        self.call(Request::Launch {
            id: id.into(),
            space: "s".into(),
            argv: vec!["/bin/sh".into(), "-c".into(), cmd.into()],
            cwd: cwd.to_string_lossy().into_owned(),
            cols: 100,
            rows: 30,
            scheme: Default::default(),
            colors: None,
            start: None,
        })
        .unwrap();
    }
    pub fn screen(&self, id: &str) -> String {
        match self.call(Request::ReadScreen {
            id: id.into(),
            rows: 30,
        }) {
            Ok(Reply::Text(t)) => t,
            other => format!("{other:?}"),
        }
    }
    pub fn wait_screen(&self, id: &str, text: &str) {
        let until = Instant::now() + Duration::from_secs(20);
        while !self.screen(id).contains(text) {
            assert!(
                Instant::now() < until,
                "{text} never showed: {}",
                self.screen(id)
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    /// A fake Claude in `terminal`, bound by its explicit id, that writes `log` lines and
    /// then runs `script` (sh). Returns the conversation's log path.
    pub fn claude(&self, terminal: &str, cwd: &Path, rows: &[Value], script: &str) -> PathBuf {
        let logs = self.root.join("logs/claude");
        fs::create_dir_all(&logs).unwrap();
        let cli = self.root.join("claude");
        if !cli.exists() {
            std::os::unix::fs::symlink("/bin/sh", &cli).unwrap();
        }
        let id = uuid::Uuid::new_v4().to_string();
        let path = logs.join(format!("{id}.jsonl"));
        let seed = self.root.join(format!("seed-{terminal}"));
        let mut lines = String::new();
        // One time for them all: read per row, it could pass a second between two rows and
        // give the work between them a duration.
        let now = fibo_core::content::now();
        for row in rows {
            let mut row = row.clone();
            row["sessionId"] = id.clone().into();
            if row.get("timestamp").is_none() {
                row["timestamp"] = now.into();
            }
            lines += &format!("{row}\n");
        }
        fs::write(&seed, lines).unwrap();
        let body = format!(
            "LOG={1}; cat {0} > {1}; {script}",
            shell_quote(&seed.to_string_lossy()),
            shell_quote(&path.to_string_lossy()),
        );
        self.launch(
            terminal,
            cwd,
            &format!(
                "exec {} -c {} fixture --session-id {id}",
                shell_quote(&cli.to_string_lossy()),
                shell_quote(&body),
            ),
        );
        let until = Instant::now() + Duration::from_secs(30);
        while self.workspace().current_agent(terminal).is_none() {
            assert!(Instant::now() < until, "explicit ID must bind");
            std::thread::sleep(Duration::from_millis(50));
        }
        path
    }
    /// A fake Codex in `terminal`, bound by the id on its command line, whose rollout holds
    /// `rows` after its `session_meta`. Returns the log path.
    pub fn codex(&self, terminal: &str, cwd: &Path, rows: &[Value], script: &str) -> PathBuf {
        let logs = self.root.join("logs/codex");
        fs::create_dir_all(&logs).unwrap();
        let cli = self.root.join("codex");
        if !cli.exists() {
            std::os::unix::fs::symlink("/bin/sh", &cli).unwrap();
        }
        let id = uuid::Uuid::new_v4().to_string();
        let path = logs.join(format!("rollout-2026-11-05T00-00-00-{id}.jsonl"));
        let meta = json!({"type":"session_meta","timestamp":"2026-11-05T00:00:00Z","payload":{"id":id,"cwd":cwd,"originator":"codex_cli_rs","source":"cli"}});
        let mut lines = format!("{meta}\n");
        for row in rows {
            lines += &format!("{row}\n");
        }
        let seed = self.root.join(format!("seed-{terminal}"));
        fs::write(&seed, lines).unwrap();
        let body = format!(
            "cat {} > {}; {script}",
            shell_quote(&seed.to_string_lossy()),
            shell_quote(&path.to_string_lossy()),
        );
        self.launch(
            terminal,
            cwd,
            &format!(
                "exec {} -c {} resume {id}",
                shell_quote(&cli.to_string_lossy()),
                shell_quote(&body),
            ),
        );
        let until = Instant::now() + Duration::from_secs(30);
        while self.workspace().current_agent(terminal).is_none() {
            assert!(
                Instant::now() < until,
                "the id on its command line must bind"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        path
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        if let Ok(Reply::Workspace(w)) = self.call(Request::Workspace) {
            for t in w.terminals {
                let _ = self.call(Request::Stop { id: t.id });
            }
        }
        self.child.kill_tree();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
#[ignore = "subprocess daemon entry for these tests"]
pub fn daemon_fixture() {
    let root = PathBuf::from(std::env::var_os("MOORING_FIXTURE_RUNTIME").expect("fixture only"));
    let roots = vec![
        (Agent::Codex, root.join("logs/codex")),
        (Agent::Claude, root.join("logs/claude")),
        (Agent::Grok, root.join("grok-home/sessions")),
    ];
    fibo_host::serve_with_roots(&root, roots).unwrap();
}

/// `fibo remote --stdio` on a host, greeted with `hello`.
pub struct Remote {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<Value>,
    n: u64,
    pub hello: Value,
}
impl Remote {
    pub fn open(h: &Host, role: Option<&str>, env: &[(&str, &Path)]) -> Self {
        Self::open_at(&h.root, "phone-1", role, env)
    }
    pub(super) fn open_at(
        runtime: &Path,
        client: &str,
        role: Option<&str>,
        env: &[(&str, &Path)],
    ) -> Self {
        let mut c = Command::new(env!("CARGO_BIN_EXE_fibo"));
        c.args(["remote", "--stdio", "--runtime"]).arg(runtime);
        if let Some(role) = role {
            c.args(["--role", role]);
        }
        for (k, v) in env {
            c.env(k, v);
        }
        let mut child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if tx.send(serde_json::from_str(&line).unwrap()).is_err() {
                    break;
                }
            }
        });
        let mut r = Self {
            child,
            stdin,
            lines,
            n: 0,
            hello: Value::Null,
        };
        r.hello = r.ask(
            json!({ "op": "hello", "version": fibo_remote::protocol::VERSION, "client": client }),
        );
        assert!(r.hello["ok"].is_object(), "{}", r.hello);
        r
    }
    pub fn ask(&mut self, mut v: Value) -> Value {
        self.n += 1;
        v["id"] = self.n.into();
        writeln!(self.stdin, "{v}").unwrap();
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).expect("no reply in time");
            if line["id"] == self.n {
                return line;
            }
        }
    }
    pub fn ok(&mut self, v: Value) -> Value {
        let reply = self.ask(v.clone());
        assert!(reply.get("error").is_none(), "{v} → {reply}");
        reply["ok"].clone()
    }
    pub fn error(&mut self, v: Value) -> String {
        let reply = self.ask(v.clone());
        reply["error"]
            .as_str()
            .unwrap_or_else(|| panic!("{v} should fail: {reply}"))
            .to_owned()
    }
    pub fn scoped(&mut self, mut request: Value) -> Value {
        // The transcript can say "working" before the host has identified the process.
        // Scope a stop from one complete card, before sending the request even once.
        let stop = request["op"] == "stop";
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let list = self.ok(json!({ "op": "list" }));
            let card = (list["terminals"].as_array().unwrap().iter())
                .find(|c| c["id"] == request["terminal"])
                .expect("the fixture's terminal is on the list");
            if stop && card["run"].as_str().is_none_or(str::is_empty) {
                assert!(
                    Instant::now() < until,
                    "no execution identified for {}",
                    request["terminal"]
                );
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            request["session"] = card["session"].clone();
            if stop {
                request["running_turn"] = card["turn"].clone();
                request["run"] = card["run"].clone();
            } else {
                request["turn"] = card["turn"].as_str().unwrap_or_default().into();
            }
            return request;
        }
    }
    pub fn ok_control(&mut self, request: Value) -> Value {
        let request = self.scoped(request);
        self.ok(request)
    }
    pub fn error_control(&mut self, request: Value) -> String {
        let request = self.scoped(request);
        self.error(request)
    }
    pub fn ops(&self) -> Vec<String> {
        serde_json::from_value(self.hello["ok"]["ops"].clone()).unwrap()
    }
}
impl Drop for Remote {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args([
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}
pub fn scratch(h: &Host, name: &str) -> PathBuf {
    let dir = h.root.join(name);
    fs::create_dir_all(&dir).unwrap();
    dir
}

pub trait AddLines {
    fn add_lines(&self, n: usize) -> String;
}
impl AddLines for String {
    fn add_lines(&self, n: usize) -> String {
        (0..n).map(|i| format!("{i}{self}\n")).collect()
    }
}
