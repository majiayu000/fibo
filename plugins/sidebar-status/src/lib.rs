//! The 状态 sidebar view as a plugin: pins what needs you, lists what is running with its
//! turn clock, folds everything finished or paused into one summary row (by folder when
//! opened), and keeps the latest closed sessions one click away.
//!
//! ABI for the prototype: the host writes UTF-8 JSON into memory from `alloc`, calls
//! `render(ptr, len)`, and reads the reply as a length-prefixed buffer at the returned
//! pointer (4-byte little-endian length, then JSON).
use serde::{Deserialize, Serialize};

/// How many closed sessions the closed section lists before pointing at 鸟瞰.
const CLOSED_LISTED: usize = 5;

#[derive(Deserialize)]
struct State {
    sessions: Vec<Session>,
    #[serde(default)]
    closed_total: usize,
    #[allow(dead_code)]
    now: u64,
    /// The window's language; a host from before it was sent means Chinese.
    #[serde(default)]
    lang: String,
}

#[derive(Deserialize)]
struct Session {
    id: String,
    group: String,
    cwd: String,
    updated: u64,
    #[serde(default)]
    stopped: Option<String>,
    #[serde(default)]
    done: Option<String>,
    needs_you: bool,
    closed: bool,
    selected: bool,
}

#[derive(Serialize)]
struct Sidebar {
    sections: Vec<Section>,
}

#[derive(Serialize)]
struct Section {
    id: &'static str,
    title: Option<&'static str>,
    count: Option<usize>,
    folded_default: bool,
    rows: Vec<Row>,
}

#[derive(Serialize)]
#[serde(tag = "kind")]
enum Row {
    Session {
        id: String,
        trailing: Trailing,
        detail: Option<String>,
        detail_mode: &'static str,
    },
    Folder {
        cwd: String,
        folded_default: bool,
    },
    Note {
        text: String,
        action: Option<&'static str>,
    },
}

/// What a row ends with; Fibo draws it, so a running clock ticks on its own.
#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
#[allow(dead_code)]
enum Trailing {
    State,
    Age,
    Elapsed,
    None,
    #[serde(untagged)]
    Text {
        text: String,
    },
}

fn row(s: &Session, trailing: Trailing, detail_mode: &'static str, en: bool) -> Row {
    Row::Session {
        id: s.id.clone(),
        trailing,
        detail: s
            .stopped
            .clone()
            .map(|t| {
                if en {
                    format!("Stopped: {t}")
                } else {
                    format!("停在 {t}")
                }
            })
            .or_else(|| {
                s.done
                    .clone()
                    .map(|t| if en { t } else { format!("做成了 {t}") })
            }),
        detail_mode,
    }
}

fn build(state: &State) -> Sidebar {
    let en = state.lang == "en";
    let open: Vec<&Session> = state.sessions.iter().filter(|s| !s.closed).collect();
    let mut need: Vec<&Session> = open.iter().copied().filter(|s| s.needs_you).collect();
    need.sort_by_key(|a| std::cmp::Reverse(a.updated));
    let running: Vec<&Session> = open
        .iter()
        .copied()
        .filter(|s| !s.needs_you && s.group == "running")
        .collect();
    let count = |g: &str| open.iter().filter(|s| !s.needs_you && s.group == g).count();
    let (done, paused, fresh, stale) = (
        count("review"),
        count("paused"),
        count("fresh"),
        count("stale"),
    );
    let mut sections = vec![
        Section {
            id: "need",
            title: Some(if en { "Needs you" } else { "需要你" }),
            count: Some(need.len()),
            folded_default: false,
            rows: need
                .iter()
                .map(|s| row(s, Trailing::State, "always", en))
                .collect(),
        },
        Section {
            id: "running",
            title: Some(if en { "Running" } else { "在跑" }),
            count: Some(running.len()),
            folded_default: false,
            rows: running
                .iter()
                .map(|s| {
                    row(
                        s,
                        Trailing::Elapsed,
                        if s.selected { "always" } else { "hover" },
                        en,
                    )
                })
                .collect(),
        },
    ];
    // The rest, folded into one summary row and grouped by folder when opened.
    let mut rows = vec![Row::Note {
        text: match (en, fresh > 0) {
            (true, true) => {
                format!("To review {done} · Stopped {paused} · New {fresh} · Idle {stale}")
            }
            (true, false) => format!("To review {done} · Stopped {paused} · Idle {stale}"),
            (false, true) => {
                format!("等你验收 {done} · 停下了 {paused} · 新开的 {fresh} · 很久没动 {stale}")
            }
            (false, false) => format!("等你验收 {done} · 停下了 {paused} · 很久没动 {stale}"),
        },
        action: Some("toggle"),
    }];
    let mut folders: Vec<(&str, Vec<&Session>)> = vec![];
    for s in open
        .iter()
        .copied()
        .filter(|s| !s.needs_you && s.group != "running")
    {
        match folders.iter_mut().find(|(cwd, _)| *cwd == s.cwd) {
            Some((_, list)) => list.push(s),
            None => folders.push((&s.cwd, vec![s])),
        }
    }
    for (cwd, list) in folders {
        rows.push(Row::Folder {
            cwd: cwd.to_owned(),
            folded_default: false,
        });
        rows.extend(list.iter().map(|s| row(s, Trailing::Age, "hover", en)));
    }
    sections.push(Section {
        id: "rest",
        title: None,
        count: None,
        folded_default: true,
        rows,
    });
    // Closed ones, newest first: a few to resume from here, the rest in 鸟瞰.
    if state.closed_total > 0 {
        let closed: Vec<&Session> = state.sessions.iter().filter(|s| s.closed).collect();
        let mut rows = vec![Row::Note {
            text: if en {
                format!("Closed {}", state.closed_total)
            } else {
                format!("已关闭 {}", state.closed_total)
            },
            action: Some("toggle"),
        }];
        rows.extend(
            closed
                .iter()
                .take(CLOSED_LISTED)
                .map(|s| row(s, Trailing::Age, "never", en)),
        );
        if state.closed_total > CLOSED_LISTED {
            rows.push(Row::Note {
                text: if en {
                    format!("All {} · continue in Overview", state.closed_total)
                } else {
                    format!("全部 {} 个 · 鸟瞰里接着聊", state.closed_total)
                },
                action: Some("closed"),
            });
        }
        sections.push(Section {
            id: "closed",
            title: None,
            count: None,
            folded_default: true,
            rows,
        });
    }
    Sidebar { sections }
}

use std::cell::RefCell;

thread_local! {
    static INPUT_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn render_bytes(input: &[u8]) -> Vec<u8> {
    match serde_json::from_slice::<State>(input) {
        Ok(state) => serde_json::to_vec(&build(&state)).unwrap_or_default(),
        Err(e) => {
            let msg = serde_json::to_string(&e.to_string())
                .unwrap_or_else(|_| "\"invalid input\"".to_owned());
            format!("{{\"error\":{msg}}}").into_bytes()
        }
    }
}

/// ABI v2: returns a guest-owned input buffer resized to `len` bytes (no host `dealloc`).
#[unsafe(no_mangle)]
pub extern "C" fn input_buf(len: usize) -> *mut u8 {
    INPUT_BUF.with(|buf| {
        let mut buf = buf.borrow_mut();
        buf.resize(len, 0);
        buf.as_mut_ptr()
    })
}

/// ABI v2: renders the `len` bytes written into `input_buf`, returning `(ptr << 32) | len`.
#[unsafe(no_mangle)]
pub extern "C" fn render_v2(len: usize) -> u64 {
    let out = INPUT_BUF.with(|buf| {
        let buf = buf.borrow();
        let n = len.min(buf.len());
        render_bytes(&buf[..n])
    });
    OUTPUT_BUF.with(|buf| {
        let mut buf = buf.borrow_mut();
        *buf = out;
        ((buf.as_ptr() as usize as u64) << 32) | (buf.len() as u64)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// # Safety
/// `ptr` and `cap` must come from a previous `alloc(cap)` call and not have been freed already.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dealloc(ptr: *mut u8, cap: usize) {
    // SAFETY: the host only frees buffers this module handed out with this capacity.
    unsafe { drop(Vec::from_raw_parts(ptr, 0, cap)) }
}

/// # Safety
/// `ptr` must point to `len` readable bytes previously allocated with `alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn render(ptr: *const u8, len: usize) -> *const u8 {
    // SAFETY: the host wrote `len` bytes at `ptr`, which it obtained from `alloc`.
    let input = unsafe { std::slice::from_raw_parts(ptr, len) };
    let out = render_bytes(input);
    let mut framed = Vec::with_capacity(out.len() + 4);
    framed.extend_from_slice(&(out.len() as u32).to_le_bytes());
    framed.extend_from_slice(&out);
    framed.shrink_to_fit();
    let p = framed.as_ptr();
    std::mem::forget(framed);
    p
}

/// A deliberately broken entry point for manual runaway-interruption benchmarks
/// (`cargo run --release -p fibo-plugin-host --example bench`). Kept behind `bench-spin` so the
/// shipped module does not expose an infinite-loop export; unit tests use inline WAT instead.
#[cfg(feature = "bench-spin")]
#[unsafe(no_mangle)]
pub extern "C" fn spin() -> u32 {
    let mut i: u32 = 0;
    loop {
        i = i.wrapping_add(1);
        if i == u32::MAX {
            i = 0;
        }
        std::hint::black_box(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_input_returns_valid_json_error_even_with_quotes() {
        // An unescaped single quote triggers Rust Debug escaping (`\'`), which is invalid JSON.
        let out = render_bytes(b"{\"sessions\": \"'bad\"}");
        let parsed: serde_json::Value =
            serde_json::from_slice(&out).expect("error reply must be valid JSON");
        assert!(parsed["error"].as_str().is_some_and(|s| !s.is_empty()));
    }
}
