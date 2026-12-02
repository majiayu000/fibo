//! One schedule and an append-only sequence of runs per named local automation.
//! A run owns its lock and its process group. Stop addresses a run, pause addresses a schedule.
use fibo_core::protocol::{
    AutomationHistory, AutomationResult as ResultState, AutomationRun as Run, AutomationSchedule,
    Reply,
};
use fibo_platform::{fs, process::Group};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

const TICK: Duration = Duration::from_secs(5);

#[derive(Serialize, Deserialize)]
struct Schedule {
    cwd: PathBuf,
    argv: Vec<String>,
    interval: u64,
    next: Option<u64>,
}

fn now() -> u64 {
    fibo_core::content::now()
}

fn load<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    fs::write_private(path, &serde_json::to_vec(value).map_err(io::Error::other)?)
}

fn job(root: &Path, name: &str) -> io::Result<PathBuf> {
    if name.is_empty()
        || name.len() > 80
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(io::Error::other(t!(
            "自动化名称只接受字母、数字、横线和下划线"
        )));
    }
    Ok(root.join("automations").join(name))
}

fn lease(dir: &Path, name: &str) -> io::Result<File> {
    fs::create_private_dir(dir)?;
    let file = fs::lock_file(&dir.join(name))?;
    file.try_lock()
        .map_err(|e| io::Error::other(e.to_string()))?;
    Ok(file)
}

fn receipt(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

fn receipts(dir: &Path) -> io::Result<Vec<Run>> {
    let items = match std::fs::read_dir(dir) {
        Ok(items) => items,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut rows: Vec<Run> = Vec::new();
    for entry in items {
        let entry = entry?;
        let name = entry.file_name();
        if !name
            .to_str()
            .is_some_and(|s| s.starts_with("run-") && s.ends_with(".json"))
        {
            continue;
        }
        if let Some(run) = load(&entry.path())? {
            rows.push(run);
        }
    }
    rows.sort_by(|a, b| (b.started, &b.id).cmp(&(a.started, &a.id)));
    Ok(rows)
}

fn reserve(dir: &Path, cwd: &Path, id: String) -> io::Result<Run> {
    let run = Run {
        log: dir.join(format!("{id}.log")),
        id,
        started: now(),
        finished: None,
        result: ResultState::Running,
        exit: None,
        cwd: cwd.to_owned(),
        error: None,
    };
    save(&receipt(dir, &run.id), &run)?;
    Ok(run)
}

fn execute(dir: &Path, mut run: Run, argv: &[String]) -> io::Result<Run> {
    let stop = dir.join(format!("{}.stop", run.id));
    let result = (|| {
        let file = fs::private_file()
            .write(true)
            .create_new(true)
            .open(&run.log)?;
        let (program, args) = argv
            .split_first()
            .ok_or_else(|| io::Error::other(t!("缺少运行命令")))?;
        let mut command = Command::new(program);
        fibo_platform::process::no_console(&mut command);
        command
            .args(args)
            .current_dir(&run.cwd)
            .stdin(Stdio::null())
            .stdout(file.try_clone()?)
            .stderr(file);
        let (mut child, group) = Group::spawn(&mut command)?;
        let observed = loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    break Ok((
                        if status.success() {
                            ResultState::Success
                        } else {
                            ResultState::Failed
                        },
                        status.code(),
                    ))
                }
                Ok(None) if stop.exists() => {
                    group.kill();
                    break child
                        .wait()
                        .map(|status| (ResultState::Stopped, status.code()));
                }
                Ok(None) => thread::sleep(Duration::from_millis(150)),
                Err(e) => break Err(e),
            }
        };
        if observed.is_err() {
            group.kill();
            let _ = child.wait();
        }
        observed
    })();
    run.finished = Some(now());
    match result {
        Ok((state, exit)) => {
            run.result = state;
            run.exit = exit;
        }
        Err(e) => {
            run.result = ResultState::Failed;
            run.error = Some(e.to_string());
        }
    }
    save(&receipt(dir, &run.id), &run)?;
    Ok(run)
}

/// Once the prior runner lost its lock there is no evidence its command stopped.
fn recover(dir: &Path) -> io::Result<bool> {
    let mut unresolved = false;
    for mut run in receipts(dir)? {
        if run.result == ResultState::Running {
            run.result = ResultState::Unknown;
            run.error = Some(t!("执行进程失联，需先核对结果再恢复计划").to_owned());
            save(&receipt(dir, &run.id), &run)?;
            unresolved = true;
        }
    }
    Ok(unresolved)
}

pub fn command(root: &Path, words: &[String], argv: &[String]) -> io::Result<()> {
    let [action, name, rest @ ..] = words else {
        return Err(io::Error::other(t!("缺少自动化操作或名称")));
    };
    let dir = job(root, name)?;
    let schedule = dir.join("schedule.json");
    match (action.as_str(), rest, argv) {
        ("schedule", [seconds], [_, ..]) => {
            let interval: u64 = seconds
                .parse()
                .ok()
                .filter(|n: &u64| *n >= 5)
                .ok_or_else(|| io::Error::other(t!("运行间隔至少为 5 秒")))?;
            let _edit = lease(&dir, "schedule.lock")?;
            save(
                &schedule,
                &Schedule {
                    cwd: std::env::current_dir()?,
                    argv: argv.to_vec(),
                    interval,
                    next: Some(now().saturating_add(interval)),
                },
            )?;
        }
        ("pause" | "resume", [], []) => {
            let _edit = lease(&dir, "schedule.lock")?;
            let mut s: Schedule =
                load(&schedule)?.ok_or_else(|| io::Error::other(t!("没有这条自动化计划")))?;
            s.next = (action == "resume").then(|| now().saturating_add(s.interval));
            save(&schedule, &s)?;
        }
        ("run", [], [_, ..]) => {
            let _lease = lease(&dir, "run.lock")?;
            let edit = lease(&dir, "schedule.lock")?;
            if recover(&dir)? {
                if let Some(mut plan) = load::<Schedule>(&schedule)? {
                    plan.next = None;
                    save(&schedule, &plan)?;
                }
                return Err(io::Error::other(t!("执行进程失联，需先核对结果再恢复计划")));
            }
            drop(edit);
            let run = reserve(
                &dir,
                &std::env::current_dir()?,
                format!("run-manual-{}", uuid::Uuid::new_v4()),
            )?;
            println!("{}", run.id);
            io::stdout().flush()?;
            let run = execute(&dir, run, argv)?;
            if run.result != ResultState::Success {
                return Err(io::Error::other(t!(
                    "这次运行未成功，输出在 {path}",
                    path = run.log.display()
                )));
            }
        }
        ("stop", [id], []) => {
            let run = receipts(&dir)?
                .into_iter()
                .find(|r| r.id == *id && r.result == ResultState::Running)
                .ok_or_else(|| io::Error::other(t!("没有找到这次仍在运行的任务")))?;
            fs::write_private(&dir.join(format!("{}.stop", run.id)), b"")?;
        }
        ("history", [], []) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&history(&dir, name)?).map_err(io::Error::other)?
            );
        }
        _ => {
            return Err(io::Error::other(t!(
                "自动化参数有误，见 fibo automation --help"
            )))
        }
    }
    Ok(())
}

fn history(dir: &Path, name: &str) -> io::Result<AutomationHistory> {
    let idle = dir.is_dir().then(|| lease(dir, "run.lock").ok()).flatten();
    let mut runs = receipts(dir)?;
    // A stale running receipt is unknown immediately after restart.
    if idle.is_some() {
        for run in &mut runs {
            if run.result == ResultState::Running {
                run.result = ResultState::Unknown;
            }
        }
    }
    let schedule = load::<Schedule>(&dir.join("schedule.json"))?.map(|s| AutomationSchedule {
        interval: s.interval,
        next: s.next,
        cwd: s.cwd,
    });
    Ok(AutomationHistory {
        name: name.into(),
        schedule,
        runs,
    })
}

pub(super) fn read(root: &Path, name: &str, run: Option<&str>) -> io::Result<Reply> {
    let dir = job(root, name)?;
    let Some(id) = run else {
        return Ok(Reply::AutomationHistory(history(&dir, name)?));
    };
    if !receipts(&dir)?.iter().any(|r| r.id == id)
        || !id.starts_with("run-")
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(io::Error::other(t!("没有这次自动化运行")));
    }
    let mut log = std::fs::File::open(dir.join(format!("{id}.log")))?;
    const MAX: u64 = 64 * 1024;
    let len = log.metadata()?.len();
    log.seek(SeekFrom::Start(len.saturating_sub(MAX)))?;
    let mut bytes = Vec::new();
    log.take(MAX).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(Reply::Text(if len > MAX {
        format!("…\n{text}")
    } else {
        text.into_owned()
    }))
}

fn start_due(dir: &Path) -> io::Result<()> {
    let schedule = dir.join("schedule.json");
    let Some(s) = load::<Schedule>(&schedule)? else {
        return Ok(());
    };
    let Some(due) = s.next.filter(|at| *at <= now()) else {
        return Ok(());
    };
    let Ok(run_lock) = lease(dir, "run.lock") else {
        return Ok(());
    };
    let Ok(edit) = lease(dir, "schedule.lock") else {
        return Ok(());
    };
    let Some(mut s) = load::<Schedule>(&schedule)? else {
        return Ok(());
    };
    if s.next != Some(due) {
        return Ok(());
    }
    if recover(dir)? {
        s.next = None;
        return save(&schedule, &s);
    }
    let id = format!("run-scheduled-{due}");
    if receipt(dir, &id).is_file() {
        s.next = Some(now().saturating_add(s.interval));
        return save(&schedule, &s);
    }
    let run = reserve(dir, &s.cwd, id)?;
    s.next = Some(now().saturating_add(s.interval));
    save(&schedule, &s)?;
    drop(edit);
    let dir = dir.to_owned();
    thread::Builder::new().spawn(move || {
        let _run_lock = run_lock;
        if let Err(e) = execute(&dir, run, &s.argv) {
            eprintln!("automation: {e}");
        }
    })?;
    Ok(())
}

pub(super) fn start(root: &Path) {
    let base = root.join("automations");
    if let Err(e) = thread::Builder::new()
        .name("fibo-automations".into())
        .spawn(move || loop {
            thread::sleep(TICK);
            if let Ok(entries) = std::fs::read_dir(&base) {
                for entry in entries.flatten() {
                    if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                        continue;
                    }
                    if let Err(e) = start_due(&entry.path()) {
                        eprintln!("automation: {e}");
                    }
                }
            }
        })
    {
        eprintln!("automation: {e}");
    }
}
