//! Asks an account whether its usage limit is open again. Both CLIs answer without a model
//! and at no cost, over the network, so this runs only when something is due to be sent.
//! Not knowing is an error, never a yes.
use fibo_core::plugin_command::{self, Failed, Leftovers, Run};
use fibo_core::quota::{Quota, Window};
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// Codex answers in under 2 seconds, and Claude Code in 6 to 20.
const CODEX_WAIT: Duration = Duration::from_secs(40);
const CLAUDE_WAIT: Duration = Duration::from_secs(90);

#[derive(Clone, Debug)]
pub struct Reading {
    pub quota: Quota,
    /// The provider's own yes or no, when it gives one.
    pub allowed: Option<bool>,
}

pub struct Limits {
    /// The variable that moves the CLI's own directory, and that directory under home.
    variable: &'static str,
    default: &'static str,
    /// The directory in it that transcripts are under.
    kept: &'static str,
    /// Asks as the account signed in there; None: the default directory.
    pub read: fn(Option<&Path>, u64) -> io::Result<Reading>,
}
pub(super) static CODEX: Limits = Limits {
    variable: "CODEX_HOME",
    default: ".codex",
    kept: "sessions",
    read: codex,
};
pub(super) static CLAUDE: Limits = Limits {
    variable: "CLAUDE_CONFIG_DIR",
    default: ".claude",
    kept: "projects",
    read: claude,
};
impl Limits {
    /// The CLI's own directory a transcript is in, when it is not the default one:
    /// `<home>/sessions/2026/12/22/rollout-….jsonl`, `<home>/projects/<folder>/<id>.jsonl`.
    pub fn home(&self, transcript: &Path) -> Option<PathBuf> {
        let home = (transcript.ancestors())
            .find(|p| p.file_name().is_some_and(|n| n == self.kept))
            .and_then(Path::parent)?;
        // Naming the default one is not the same to Claude Code: its sign-in is kept apart.
        let default = fibo_platform::dirs::home().map(|h| h.join(self.default));
        (Some(home) != default.as_deref() || std::env::var_os(self.variable).is_some())
            .then(|| home.to_owned())
    }
}

/// Where a CLI is. On Windows npm installs `codex.cmd`, which a bare name does not find, and
/// beside it a `codex` for sh that Windows cannot run: so that one comes last.
pub(super) fn program(name: &str, dirs: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    dirs.into_iter().find_map(|dir| {
        ["exe", "cmd", ""]
            .iter()
            .map(|ext| dir.join(name).with_extension(ext))
            .find(|file| file.is_file())
    })
}

struct Server(Child);
impl Drop for Server {
    /// Its input closing ends it; one that stays is stopped.
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if !matches!(self.0.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `codex app-server` of its own over stdio: the shared daemon may not be running, and one
/// that is may belong to another account. It leaves without answering once its input closes,
/// so that stays open until the answer is here.
fn codex(home: Option<&Path>, now: u64) -> io::Result<Reading> {
    let path = plugin_command::path();
    let program = program("codex", std::env::split_paths(path))
        .ok_or_else(|| io::Error::other("no codex command on PATH"))?;
    let mut command = Command::new(program);
    command
        .arg("app-server")
        .env("PATH", path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    fibo_platform::process::no_console(&mut command);
    if let Some(home) = home {
        command.env("CODEX_HOME", home);
    }
    ask_codex(command, CODEX_WAIT, now)
}

fn ask_codex(mut command: Command, wait: Duration, now: u64) -> io::Result<Reading> {
    let mut server = Server(command.spawn()?);
    let asks = [
        json!({"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "fibo", "version": env!("CARGO_PKG_VERSION")}}}),
        json!({"method": "initialized"}),
        json!({"id": 2, "method": "account/rateLimits/read"}),
    ];
    let stdin = server.0.stdin.as_mut().expect("piped");
    for ask in asks {
        writeln!(stdin, "{ask}")?;
    }
    stdin.flush()?;
    let out = BufReader::new(server.0.stdout.take().expect("piped"));
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let answer = (out.lines().map_while(Result::ok))
            .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
            .find(|v| v["id"] == 2);
        let _ = tx.send(answer);
    });
    let answer = rx
        .recv_timeout(wait)
        .map_err(|_| io::Error::other("codex app-server did not answer in time"))?
        .ok_or_else(|| io::Error::other("codex app-server left without an answer"))?;
    if !answer["error"].is_null() {
        return Err(io::Error::other(format!("codex: {}", answer["error"])));
    }
    codex_reading(&answer["result"], now)
        .ok_or_else(|| io::Error::other("codex answered without any limits"))
}

fn codex_reading(result: &Value, now: u64) -> Option<Reading> {
    let limits = &result["rateLimits"];
    let windows: Vec<Window> = (["primary", "secondary"].iter())
        .filter_map(|key| {
            let w = &limits[*key];
            Some(Window {
                minutes: u32::try_from(w["windowDurationMins"].as_u64()?).ok()?,
                used: w["usedPercent"].as_f64()?.round().clamp(0., 999.) as u16,
                resets_at: w["resetsAt"].as_u64().unwrap_or(0),
                name: String::new(),
            })
        })
        .collect();
    let allowed = result["ordinaryUsageAllowed"].as_bool();
    // An older Codex says neither yes nor no; a limit it names as reached is a no.
    let allowed = allowed.or((!limits["rateLimitReachedType"].is_null()).then_some(false));
    (allowed.is_some() || !windows.is_empty()).then(|| Reading {
        quota: Quota {
            at: now,
            windows,
            ..Default::default()
        },
        allowed,
    })
}

/// `claude -p /usage` through this program's own subcommand: reading it needs variables
/// removed from the process, which a host full of threads cannot do for itself.
fn claude(home: Option<&Path>, now: u64) -> io::Result<Reading> {
    let program = std::env::current_exe()?;
    let env = (home.iter())
        .map(|h| ("CLAUDE_CONFIG_DIR".to_owned(), h.display().to_string()))
        .collect();
    let done = plugin_command::run(Run {
        program: program.into_os_string(),
        args: ["claude-quota", "now"].map(Into::into).to_vec(),
        cwd: None,
        env,
        stdin: None,
        timeout: CLAUDE_WAIT,
        keep: 256 * 1024,
        leftovers: Leftovers::End,
    })
    .map_err(|e| {
        io::Error::other(match e {
            Failed::Start(why) => why,
            Failed::TimedOut => "claude /usage did not answer in time".into(),
        })
    })?;
    if !done.status.success() {
        return Err(io::Error::other(done.said()));
    }
    claude_reading(&serde_json::from_slice(&done.stdout)?, now)
        .ok_or_else(|| io::Error::other("claude /usage answered without any limits"))
}

fn claude_reading(doc: &Value, now: u64) -> Option<Reading> {
    let window = |w: &Value, minutes, name: &str| {
        Some(Window {
            minutes,
            used: w["used"].as_f64()?.round().clamp(0., 999.) as u16,
            resets_at: w["resets_at"].as_u64().unwrap_or(0),
            name: name.into(),
        })
    };
    let windows: Vec<Window> = (window(&doc["session"], 300, "").into_iter())
        .chain(window(&doc["week"], 10_080, ""))
        .chain(
            (doc["models"].as_array().into_iter().flatten())
                .filter_map(|m| window(m, 10_080, m["name"].as_str()?)),
        )
        .collect();
    (!windows.is_empty()).then(|| Reading {
        quota: Quota {
            at: now,
            windows,
            ..Default::default()
        },
        allowed: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::quota_limit::{room, Room};

    /// What codex-cli 0.179.0 answered on 2026-12-22, and what an older one leaves out.
    #[test]
    fn codex_says_yes_or_no_itself_and_an_older_one_by_its_windows() {
        let answer = |allowed: Value, used: u32, reached: Value| {
            json!({"ordinaryUsageAllowed": allowed, "rateLimits": {
                "limitId": "codex", "secondary": null, "rateLimitReachedType": reached,
                "primary": {"usedPercent": used, "windowDurationMins": 10080, "resetsAt": 9_000}}})
        };
        let said = |v: Value| {
            let r = codex_reading(&v, 1_000).unwrap();
            room(&r.quota, r.allowed, "", 1_000)
        };
        assert_eq!(said(answer(true.into(), 72, Value::Null)), Room::Open);
        assert_eq!(
            said(answer(false.into(), 100, Value::Null)),
            Room::Spent(Some(9_000))
        );
        assert_eq!(said(answer(Value::Null, 72, Value::Null)), Room::Open);
        assert_eq!(
            said(answer(Value::Null, 94, "primary".into())),
            Room::Spent(None)
        );
        // Nothing in it that says either way is not a yes.
        assert!(codex_reading(&json!({"rateLimits": {"primary": null}}), 1).is_none());
        assert!(codex_reading(&Value::Null, 1).is_none());
    }

    #[test]
    fn claude_windows_keep_a_models_own_week_apart() {
        let doc = json!({"at": 5, "near": true, "session": {"used": 19.0, "resets_at": 8_000},
            "week": {"used": 99.0, "resets_at": 9_000},
            "models": [{"name": "Fable", "used": 100.0, "resets_at": 9_000}]});
        let r = claude_reading(&doc, 1_000).unwrap();
        let hit = |error| room(&r.quota, r.allowed, error, 1_000);
        assert_eq!(hit("You've hit your 5-hour limit"), Room::Open);
        assert_eq!(hit("You've hit your Fable limit"), Room::Spent(Some(9_000)));
        // Signed out or on an API key: no windows, so not known.
        assert!(claude_reading(&json!({"at": 5}), 1).is_none());
    }

    #[test]
    fn a_cli_is_found_by_the_name_windows_can_run() {
        let root = std::env::temp_dir().join(format!("kl-cli-{}", uuid::Uuid::new_v4()));
        let (none, npm) = (root.join("none"), root.join("npm"));
        std::fs::create_dir_all(&none).unwrap();
        std::fs::create_dir_all(&npm).unwrap();
        let find = || program("codex", [none.clone(), npm.clone()]);
        assert_eq!(find(), None);
        std::fs::write(npm.join("codex"), "").unwrap();
        assert_eq!(find(), Some(npm.join("codex")));
        std::fs::write(npm.join("codex.cmd"), "").unwrap();
        assert_eq!(find(), Some(npm.join("codex.cmd")));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Not a test of its own: this binary run again as the Codex `FIBO_TEST_CODEX` describes.
    #[test]
    fn plays_codex() {
        let Some(answer) = std::env::var_os("FIBO_TEST_CODEX") else {
            return;
        };
        let mut asked = std::io::stdin().lines();
        for _ in 0..3 {
            asked.next().unwrap().unwrap();
        }
        // The test harness left its own line unfinished.
        println!("\n{}", answer.to_str().unwrap());
        if answer != "leaves" {
            // Until its input closes.
            asked.for_each(drop);
        }
        std::process::exit(0);
    }

    #[test]
    fn a_codex_that_leaves_or_hangs_is_not_known() {
        let run = |answer: &str, wait| {
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.args([
                "--exact",
                "agents::limits::tests::plays_codex",
                "--nocapture",
            ])
            .env("FIBO_TEST_CODEX", answer)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
            ask_codex(c, Duration::from_millis(wait), 1).map_err(|e| e.to_string())
        };
        // Answers after a notification, and only while its input is still open.
        let yes = "{\"method\":\"x\"}\n{\"id\":2,\"result\":{\"ordinaryUsageAllowed\":true}}";
        assert_eq!(run(yes, 30_000).unwrap().allowed, Some(true));
        let why = |answer, wait| run(answer, wait).unwrap_err();
        assert!(why("leaves", 30_000).contains("left without"));
        assert!(why("{\"id\":2,\"error\":{\"code\":-1}}", 30_000).contains("-1"));
        assert!(why("says nothing of use", 1_500).contains("in time"));
    }
}
