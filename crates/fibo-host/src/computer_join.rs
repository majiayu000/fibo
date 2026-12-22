//! `fibo remote join` (docs/decisions/2026-11-27-computers-over-relay.md): the computer that
//! looks keeps the pairing link, readable only by this user, and adds the machine it names
//! to its `machines.json`. The command does it, and so does the host when another computer
//! that already controls this one asks it to look back (`Request::RemoteJoin`, 「也配反方向」).
use fibo_remote::link::Link;
use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long the ssh try at join waits for the machine before keeping only the relay.
const SSH_TRY_SECONDS: &str = "5";
/// The whole try, for a machine that lets ssh in and then never answers. The window that
/// asked for the join takes its pairing back when no reply comes in `ATTEMPT_TIMEOUT`, so
/// this ends first and leaves the reply time to travel.
const SSH_TRY: Duration = Duration::from_secs(7);
const _: () = assert!(SSH_TRY.as_secs() + 3 <= fibo_core::delivery::ATTEMPT_TIMEOUT.as_secs());

/// What `join` did to the machine it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Joined {
    /// New, reached through the relay only: ssh did not reach it.
    Relay,
    /// New, or already reached by ssh: both ways now, the faster taken (`auto`).
    Both,
    /// It was already reached through the relay; only its pairing changed.
    Again,
}

/// Where the link to the machine called `host` in machines.json is kept.
pub fn link_file(host: &str) -> io::Result<PathBuf> {
    let dir = fibo_core::agent::config_dir()
        .ok_or_else(|| io::Error::other(t!("找不到配置目录")))?
        .join("relay-links");
    if host.is_empty()
        || host.starts_with('-')
        || !host
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.@".contains(c))
    {
        return Err(io::Error::other(t!(
            "电脑名只能有字母、数字和 - _ . @：{host}",
            host
        )));
    }
    Ok(dir.join(format!("{host}.link")))
}

/// Keeps `text`'s link under `name` (else the name it carries) and adds that machine to
/// machines.json. A machine new here is tried over ssh first, by that name in the user's
/// ssh config: one that answers as the paired machine gets both ways.
pub fn join(text: &str, name: Option<&str>) -> io::Result<(String, Joined)> {
    let link = Link::parse(text).map_err(|e| io::Error::other(t!("配对链接不对：{e}", e)))?;
    let host = name
        .map(str::to_owned)
        .unwrap_or_else(|| link.name.clone())
        .trim()
        .replace(' ', "-");
    let file = link_file(&host)?;
    fibo_platform::fs::create_private_dir(file.parent().expect("a folder"))?;
    fibo_platform::fs::write_private(&file, link.text().as_bytes())?;
    let machines = fibo_core::agent::config_dir()
        .ok_or_else(|| io::Error::other(t!("找不到配置目录")))?
        .join("machines.json");
    let known = listed(&machines, &host)?;
    let ssh = !known && ssh_reaches(&host, &link.machine);
    let joined = write_machine(&machines, &host, ssh)?;
    Ok((host, joined))
}

/// What `fibo remote join` prints: what it did, and that pairing goes one way.
pub fn told(host: &str, joined: Joined) -> String {
    let done = match joined {
        Joined::Both => t!(
            "{host} 现在有两条路：ssh 和中继，自动选快的。设置 › 手机与远程里可以改成只走一条",
            host
        ),
        Joined::Relay => t!(
            "已加上「{host}」：经中继连过去（这台 ssh 连不上它，就只走中继）。打开 Fibo 窗口就能在侧栏看到它",
            host
        ),
        Joined::Again => t!(
            "已换上「{host}」的新配对，开着的窗口会跟着换",
            host
        ),
    };
    // Pairing is one way on purpose (docs/decisions/2026-11-27-computers-over-relay.md).
    let one_way = t!(
        "这台能看「{host}」，「{host}」还看不了这台。要它也看这台：设置 › 手机与远程 › 其他电脑里，在「{host}」那一行点「也配反方向」",
        host
    );
    format!("{done}\n{one_way}")
}

/// Whether machines.json already lists `host`; a file that cannot be read is an error.
fn listed(file: &Path, host: &str) -> io::Result<bool> {
    Ok(read_list(file)?.iter().any(|m| m["host"] == host))
}

fn read_list(file: &Path) -> io::Result<Vec<Value>> {
    match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
            io::Error::other(t!("{display} 格式不对：{e}", display = file.display(), e))
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e),
    }
}

/// Whether `ssh <host>` answers, without asking anything, as the machine `machine` (its
/// Fibo runtime's `machine-id`). Another machine under the same name, a password prompt,
/// an unknown host key or an old Fibo there all count as no.
fn ssh_reaches(host: &str, machine: &str) -> bool {
    if machine.is_empty() || host.starts_with('-') {
        return false;
    }
    let script = "for d in fibo-workbench mooring-workbench keepline-workbench; do \
                  f=\"$HOME/.local/share/$d/machine-id\"; [ -s \"$f\" ] && { cat \"$f\"; exit 0; }; done";
    let mut command = Command::new("ssh");
    command
        .args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            &format!("ConnectTimeout={SSH_TRY_SECONDS}"),
            "-o",
            "ControlPath=none",
            "--",
            host,
            script,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    fibo_platform::process::no_console(&mut command);
    answer_within(command, SSH_TRY).is_some_and(|said| answers_as(&said, machine))
}

/// What `command` printed, if it ended well within `wait`; one still running then is killed.
fn answer_within(mut command: Command, wait: Duration) -> Option<Vec<u8>> {
    let mut child = command.stdout(Stdio::piped()).spawn().ok()?;
    let until = Instant::now() + wait;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut said = Vec::new();
                io::Read::read_to_end(&mut child.stdout.take()?, &mut said).ok()?;
                return status.success().then_some(said);
            }
            Ok(None) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn answers_as(stdout: &[u8], machine: &str) -> bool {
    !machine.is_empty() && String::from_utf8_lossy(stdout).trim() == machine
}

/// Adds `host` to machines.json, keeping what else it says; a file that cannot be read is
/// left as it is. One already reached by ssh keeps ssh and gets both ways (`auto`,
/// docs/multi-machine/routes.md), and so does a new one `ssh` reached at join.
fn write_machine(file: &Path, host: &str, ssh: bool) -> io::Result<Joined> {
    let _lock = fibo_core::agent::lock_machine_list(file)?;
    let mut list = read_list(file)?;
    let joined = match list.iter_mut().find(|m| m["host"] == host) {
        Some(m) if m["via"] != "relay" => {
            m["auto"] = true.into();
            Joined::Both
        }
        Some(_) => Joined::Again,
        // `via: ssh` with `auto`, so an older Fibo reading the file takes the faster way.
        None if ssh => {
            list.push(serde_json::json!({ "host": host, "auto": true }));
            Joined::Both
        }
        None => {
            list.push(serde_json::json!({ "host": host, "via": "relay" }));
            Joined::Relay
        }
    };
    fibo_platform::fs::write_atomic(file, &serde_json::to_vec_pretty(&list)?)?;
    Ok(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_joins_keep_every_machine() {
        let dir = std::env::temp_dir().join(format!("fibo-join-{}", uuid::Uuid::new_v4()));
        let file = dir.join("machines.json");
        let ready = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for n in 0..4 {
                let (file, ready) = (&file, &ready);
                scope.spawn(move || {
                    ready.wait();
                    write_machine(file, &format!("machine-{n}"), false).unwrap();
                });
            }
        });
        let list: Vec<Value> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(list.len(), 4);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn join_adds_the_machine_once_and_keeps_the_rest() {
        let dir = std::env::temp_dir().join(format!("fibo-join-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("machines.json");
        std::fs::write(&file, r#"[{"host":"mac2","quiet":true}]"#).unwrap();
        assert_eq!(write_machine(&file, "apple", false).unwrap(), Joined::Relay);
        assert_eq!(write_machine(&file, "apple", true).unwrap(), Joined::Again);
        // One reached by ssh keeps it and gets both ways.
        assert_eq!(write_machine(&file, "mac2", false).unwrap(), Joined::Both);
        let list: Vec<Value> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(
            list[0]["quiet"], true,
            "the other machine is kept as it was"
        );
        assert_eq!(list[1]["via"], "relay");
        assert_eq!(list[0]["via"], Value::Null, "ssh, as before");
        assert_eq!(list[0]["auto"], true);
        assert_eq!(list[1]["auto"], Value::Null);
        std::fs::write(&file, "[{").unwrap();
        assert!(write_machine(&file, "apple", false).is_err());
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "[{",
            "never written over"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A new machine ssh reached at join gets both ways, ssh first, so an older Fibo
    /// reading the file goes by ssh; one it did not reach keeps only the relay.
    #[test]
    fn a_new_machine_ssh_reaches_gets_both_ways() {
        let dir = std::env::temp_dir().join(format!("fibo-join-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("machines.json");
        assert_eq!(write_machine(&file, "agentos", true).unwrap(), Joined::Both);
        assert_eq!(write_machine(&file, "far", false).unwrap(), Joined::Relay);
        let list: Vec<Value> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(
            list[0],
            serde_json::json!({ "host": "agentos", "auto": true })
        );
        assert_eq!(
            list[1],
            serde_json::json!({ "host": "far", "via": "relay" })
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ssh_counts_only_when_it_answers_as_the_paired_machine() {
        assert!(answers_as(b"m-123\n", "m-123"));
        assert!(
            !answers_as(b"m-999\n", "m-123"),
            "another machine by that name"
        );
        assert!(!answers_as(b"", "m-123"), "no Fibo there, or an old one");
        assert!(!answers_as(b"", ""), "a link without a machine id");
        assert!(!ssh_reaches("-oProxyCommand=x", "m-123"));
    }

    #[test]
    fn a_machine_that_never_answers_does_not_hold_the_join() {
        let run = |argv: &[&str]| {
            let mut command = Command::new(argv[0]);
            command.args(&argv[1..]);
            command
        };
        let (says, fails, hangs): (&[&str], &[&str], &[&str]) = if cfg!(windows) {
            (
                &["cmd", "/C", "echo m-1"],
                &["cmd", "/C", "echo m-1& exit 1"],
                &["ping", "-n", "30", "127.0.0.1"],
            )
        } else {
            (
                &["sh", "-c", "echo m-1"],
                &["sh", "-c", "echo m-1; exit 1"],
                &["sleep", "30"],
            )
        };
        let long = Duration::from_secs(20);
        let said = answer_within(run(says), long).expect("an answer");
        assert!(answers_as(&said, "m-1"), "{said:?}");
        assert_eq!(answer_within(run(fails), long), None);
        let started = Instant::now();
        assert_eq!(answer_within(run(hangs), Duration::from_millis(100)), None);
        assert!(started.elapsed() < long);
    }

    #[test]
    fn a_name_cannot_leave_the_links_folder() {
        assert!(link_file("../x").is_err());
        assert!(link_file("").is_err());
        assert!(link_file("-x").is_err());
        assert!(link_file("apple").is_ok());
    }
}
