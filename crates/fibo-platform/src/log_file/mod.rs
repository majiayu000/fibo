//! The log of a long-running process: one timestamped line per `log` record, appended to a
//! file that moves aside at `LIMIT` (docs/decisions/2026-12-16-logging.md).
//!
//! Before 12-16 the host wrote with `eprintln!` into a `host.log` the window had opened for
//! it: no time, no level, never rotated, and 42,227 of its 42,479 lines were one repeated
//! message. What goes in a line: ids, paths, causes, rule names, durations. What does not:
//! terminal text, chat text, session titles, approval questions, tokens, argument values.
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::fs::FileId;
use log::Level;

#[cfg_attr(unix, path = "unix.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod imp;

/// Past this a log moves to `<name>.1.<ext>`, replacing the older one: at most twice this on
/// disk per log.
pub const LIMIT: u64 = 5 << 20;
/// A repeated line is counted, and the count written at least this often.
pub const REPEAT_EVERY: Duration = Duration::from_secs(60);
/// `debug`, `info` (the default), `warn`, `error` or `off`.
pub const LEVEL_ENV: &str = "MOORING_LOG";

/// What a process with a log file does with its standard error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stderr {
    /// Leave it alone: a parent reads it (the relay worker's last words).
    Keep,
    /// Make it end up in the log. If it already is the log (the window opened `host.log` for
    /// the host), it follows the log when the log moves aside, so a panic or a library writing
    /// there lands in the current file; anything else (a terminal, a test's file) gets a copy
    /// of each line.
    Join,
}

/// Where `init` sends records.
pub enum Sink<'a> {
    File {
        path: &'a Path,
        stderr: Stderr,
    },
    /// For commands: records at this level and above to standard error as `fibo: …`,
    /// nothing kept. `MOORING_LOG` still overrides it.
    Stderr(log::LevelFilter),
}

/// Installs the process's logger; a second call changes nothing. A file sink also records
/// panics in the file, with a backtrace.
///
/// A file that cannot be opened is an error, but the logger still goes in, writing to
/// standard error: losing the file must not also lose what the process says next.
pub fn init(sink: Sink) -> io::Result<()> {
    let (out, default, failed) = match sink {
        Sink::File { path, stderr } => match FileLog::open(path, stderr) {
            Ok(file) => (Out::File(file), log::LevelFilter::Info, None),
            Err(e) => (Out::Stderr, log::LevelFilter::Info, Some(e)),
        },
        Sink::Stderr(level) => (Out::Stderr, level, None),
    };
    let level = std::env::var(LEVEL_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<log::LevelFilter>().ok())
        .unwrap_or(default);
    let keep_stderr = match &out {
        Out::File(f) => Some(f.stderr == Stderr::Keep),
        Out::Stderr => None,
    };
    if log::set_boxed_logger(Box::new(Logger(out))).is_err() {
        return failed.map_or(Ok(()), Err);
    }
    log::set_max_level(level);
    if let Some(keep) = keep_stderr {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let thread = std::thread::current();
            log::error!(
                target: "panic",
                "thread {}: {info}\n{}",
                thread.name().unwrap_or("unnamed"),
                std::backtrace::Backtrace::force_capture()
            );
            // A joined stderr already got the line; a kept one is how the parent hears it.
            if keep {
                default(info);
            }
        }));
    }
    failed.map_or(Ok(()), Err)
}

struct Logger(Out);
enum Out {
    File(FileLog),
    Stderr,
}

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::max_level()
    }
    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        match &self.0 {
            Out::File(f) => f.write(record.level(), record.target(), &record.args().to_string()),
            Out::Stderr => {
                let _ = writeln!(io::stderr(), "fibo: {}", record.args());
            }
        }
    }
    fn flush(&self) {
        if let Out::File(f) = &self.0 {
            f.flush_repeats();
        }
    }
}

/// A log file several processes may append to at once (a host handing over to the next).
pub struct FileLog {
    path: PathBuf,
    limit: u64,
    stderr: Stderr,
    state: Mutex<State>,
}
struct State {
    file: Option<(File, FileId)>,
    /// Standard error is this log, and follows it when it moves.
    stderr_is_log: bool,
    /// What standard error was last pointed at, where the system needs it kept (Windows):
    /// replacing it closes the one before.
    stderr_handle: Option<File>,
    last: Option<Last>,
}
struct Last {
    level: Level,
    target: String,
    message: String,
    repeats: u64,
    since: Instant,
}

impl FileLog {
    pub fn open(path: &Path, stderr: Stderr) -> io::Result<Self> {
        Self::with_limit(path, stderr, LIMIT)
    }
    pub fn with_limit(path: &Path, stderr: Stderr, limit: u64) -> io::Result<Self> {
        // The folder is the caller's: a host's runtime must be made private, by the host.
        let file = open(path)?;
        let stderr_is_log = stderr == Stderr::Join && imp::stderr_id().is_some_and(|i| i == file.1);
        Ok(Self {
            path: path.to_owned(),
            limit,
            stderr,
            state: Mutex::new(State {
                file: Some(file),
                stderr_is_log,
                stderr_handle: None,
                last: None,
            }),
        })
    }

    /// Writes one record; a line the same as the last is only counted. Failing to write is
    /// not an error anyone could act on, so it is dropped.
    pub fn write(&self, level: Level, target: &str, message: &str) {
        let now = Instant::now();
        let mut state = self.lock();
        if let Some(last) = state.last.as_mut()
            && last.level == level
            && last.target == target
            && last.message == message
        {
            last.repeats += 1;
            if now.duration_since(last.since) >= REPEAT_EVERY {
                let (n, l, t) = (last.repeats, last.level, last.target.clone());
                last.repeats = 0;
                last.since = now;
                self.emit(&mut state, &line(l, &t, &repeated(n)));
            }
            return;
        }
        self.flush_locked(&mut state);
        state.last = Some(Last {
            level,
            target: target.to_owned(),
            message: message.to_owned(),
            repeats: 0,
            since: now,
        });
        self.emit(&mut state, &line(level, target, message));
    }

    /// Writes the count of repeats not yet written.
    pub fn flush_repeats(&self) {
        let mut state = self.lock();
        self.flush_locked(&mut state);
    }

    fn flush_locked(&self, state: &mut State) {
        if let Some(last) = state.last.as_mut()
            && last.repeats > 0
        {
            let text = line(last.level, &last.target, &repeated(last.repeats));
            last.repeats = 0;
            self.emit(state, &text);
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while holding it left nothing half-written that matters.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn emit(&self, state: &mut State, text: &str) {
        self.current(state);
        if let Some((file, _)) = &mut state.file {
            let _ = file.write_all(text.as_bytes());
        }
        if self.stderr == Stderr::Join && !state.stderr_is_log {
            let _ = io::stderr().write_all(text.as_bytes());
        }
    }

    /// Makes `state.file` the file at `path`, moving it aside first if it is full. Another
    /// process may have moved it already: then this one only reopens, so the full file it
    /// was writing is not moved over the one just set aside.
    fn current(&self, state: &mut State) {
        let at_path = std::fs::metadata(&self.path)
            .ok()
            .and_then(|m| crate::fs::file_id(&self.path, &m).ok());
        let ours = state.file.as_ref().map(|(_, id)| *id);
        if at_path.is_some() && at_path == ours {
            let full = state
                .file
                .as_ref()
                .and_then(|(f, _)| f.metadata().ok())
                .is_some_and(|m| m.len() >= self.limit);
            if !full {
                return;
            }
            // Two processes can find the same full file at once: the second would move the
            // fresh one over the history the first just set aside. Moving happens under a
            // lock beside the log, and only if the file is still the full one.
            if let Ok(lock) = crate::fs::lock_file(&lock_path(&self.path)) {
                let _ = lock.lock();
                let still = std::fs::metadata(&self.path)
                    .ok()
                    .and_then(|m| crate::fs::file_id(&self.path, &m).ok());
                if still == ours {
                    let _ = std::fs::rename(&self.path, aside(&self.path));
                }
            }
        }
        state.file = open(&self.path).ok();
        if state.stderr_is_log
            && let Some((file, _)) = &state.file
        {
            state.stderr_handle = imp::point_stderr_at(file);
        }
    }
}

fn open(path: &Path) -> io::Result<(File, FileId)> {
    // Paths and device names are in it: this account's eyes only, as remote-log.jsonl.
    let file = crate::fs::private_file()
        .create(true)
        .append(true)
        .open(path)?;
    let id = crate::fs::open_file_id(&file)?;
    Ok((file, id))
}

/// `host.log` -> `host.log.lock`: held while one process moves the log aside.
fn lock_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".lock");
    path.with_file_name(name)
}

/// `host.log` -> `host.1.log`.
pub fn aside(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    match path.extension() {
        Some(ext) => path.with_file_name(format!("{stem}.1.{}", ext.to_string_lossy())),
        None => path.with_file_name(format!("{stem}.1")),
    }
}

fn repeated(n: u64) -> String {
    format!("(previous line repeated {n} more times)")
}

/// `2026-12-16 17:12:03.123 W 41233 relay::connect: message`, later lines of the message
/// indented so each record starts at the margin.
pub fn line(level: Level, target: &str, message: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let t = crate::clock::local(now.as_secs());
    let letter = match level {
        Level::Error => 'E',
        Level::Warn => 'W',
        Level::Info => 'I',
        Level::Debug => 'D',
        Level::Trace => 'T',
    };
    let mut out = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} {letter} {} {}: ",
        t.year,
        t.month,
        t.day,
        t.hour,
        t.minute,
        t.second,
        now.subsec_millis(),
        std::process::id(),
        short_target(target),
    );
    let mut lines = message.trim_end().lines();
    out.push_str(lines.next().unwrap_or_default());
    for l in lines {
        out.push_str("\n  ");
        out.push_str(l);
    }
    out.push('\n');
    out
}

/// Our own crates' module paths without the crate: `fibo_host::relay::connect` ->
/// `relay::connect`. Another library's stays whole, so its name shows.
fn short_target(target: &str) -> &str {
    match target.split_once("::") {
        Some((krate, rest)) if krate.starts_with("fibo_") => rest,
        _ => target,
    }
}
