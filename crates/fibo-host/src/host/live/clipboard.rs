//! What a program here copies reaches the window on another machine that is working in
//! its terminal, as it would in a terminal on that machine. Programs copy to this
//! machine's clipboard (Codex, Claude Code, `pbcopy`); few also send OSC 52, and none
//! knows a window elsewhere is looking. The clipboard is watched only for a moment after
//! that window's input, so what someone at this machine copies otherwise stays here.
use super::{Frame, LiveTerminal};
use fibo_core::protocol::{CLIPBOARD, MAX_FRAME};
use fibo_platform::clipboard;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::{Duration, Instant};

/// How long after the window's last input a copy still counts as its own.
const AFTER_INPUT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(250);

/// Connections that asked (`Attach { clipboard }`), until they end.
static ASKED: Mutex<Option<HashSet<u64>>> = Mutex::new(None);
static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

struct Watch {
    terminal: Weak<Mutex<super::Live>>,
    connection: u64,
    until: Instant,
    /// The clipboard's count when watching began: what was there before is not sent.
    seen: Option<i64>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

pub(in crate::host) fn asked(connection: u64) {
    if !held(&ASKED)
        .get_or_insert_with(HashSet::new)
        .insert(connection)
    {
        // A fresh claim on the same socket cannot renew a prior writer's
        // clipboard window. Wait for actual input under this grant.
        let mut watch = held(&WATCH);
        if watch.as_ref().is_some_and(|w| w.connection == connection) {
            *watch = None;
        }
        return;
    }
    // Loads AppKit now rather than on the first key, which a copy may follow at once.
    thread::spawn(clipboard::change_count);
}
pub(super) fn ended(connection: u64) {
    if let Some(asked) = held(&ASKED).as_mut() {
        asked.remove(&connection);
    }
}

/// The writer `connection` sent input to `terminal`: copies in the next moment are its.
pub(super) fn touched(terminal: &LiveTerminal, connection: u64) {
    if !held(&ASKED)
        .as_ref()
        .is_some_and(|a| a.contains(&connection))
    {
        return;
    }
    let mut watch = held(&WATCH);
    let until = Instant::now() + AFTER_INPUT;
    if let Some(w) = watch.as_mut() {
        w.terminal = Arc::downgrade(terminal);
        w.connection = connection;
        w.until = until;
        return;
    }
    *watch = Some(Watch {
        terminal: Arc::downgrade(terminal),
        connection,
        until,
        seen: clipboard::change_count(),
    });
    drop(watch);
    thread::spawn(run);
}

fn run() {
    loop {
        thread::sleep(POLL);
        let count = clipboard::change_count();
        let (terminal, connection) = {
            let mut watch = held(&WATCH);
            let Some(w) = watch.as_mut() else { return };
            let changed = count.is_some() && count != w.seen;
            w.seen = count;
            let target = (w.terminal.clone(), w.connection);
            if Instant::now() > w.until {
                *watch = None;
            }
            if !changed {
                if watch.is_none() {
                    return;
                }
                continue;
            }
            target
        };
        if let Some(text) = clipboard::text().filter(|t| !t.is_empty() && t.len() < MAX_FRAME) {
            deliver(&terminal, connection, text);
        }
    }
}

/// Only to that viewer, and only while it is still the writer.
fn deliver(terminal: &Weak<Mutex<super::Live>>, connection: u64, text: String) {
    let Some(terminal) = terminal.upgrade() else {
        return;
    };
    let Ok(live) = terminal.lock() else {
        return;
    };
    if live.owner != Some(connection) {
        return;
    }
    if let Some(viewer) = live.subscribers.get(&connection) {
        let frame: Frame = (CLIPBOARD, Arc::new(text.into_bytes()));
        viewer.offer(frame);
    }
}
