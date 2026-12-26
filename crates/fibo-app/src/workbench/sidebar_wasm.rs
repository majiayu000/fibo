//! Left-column presets arranged by a plugin's WebAssembly module (`"group": "wasm"`).
//!
//! The module runs in `fibo_plugin_host`'s sandbox: no files, network or processes,
//! each call time- and memory-limited. It is handed the sessions the column would list
//! (title, state, times, where each stopped; never a transcript), plus the latest closed
//! ones, and answers with sections of session, folder and note rows. Fibo draws the answer in its own style; a session the
//! module names that the column does not list is ignored, and any failure falls back to
//! the classic list with the reason shown.
use super::sidebar_list::{End, Listed, RowDetail};
use super::*;
use fibo_core::sidebar::{Bucket, Preset};
use fibo_plugin_host as host;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::sync::OnceLock;

/// Adds one session row to the column, within the preset's row limit.
pub(super) type AddRow<'a> =
    dyn FnMut(&mut Vec<gpui::AnyElement>, Listed, Option<RowDetail>, End) + 'a;
/// How many closed sessions a module is handed, newest first.
pub(super) const CLOSED_SHOWN: usize = 50;
/// The longest trailing text a module may put at a row's end.
const TRAILING_CHARS: usize = 12;

#[derive(Serialize)]
struct State<'a> {
    sessions: Vec<StateSession<'a>>,
    /// Every closed session in the space; `sessions` carries only the newest of them.
    closed_total: usize,
    now: u64,
    /// The window's language, `zh` or `en`, so a module can word its titles and notes to match.
    lang: &'static str,
}
#[derive(Serialize)]
struct StateSession<'a> {
    id: &'a str,
    title: String,
    agent: &'a str,
    /// The id's last four letters or digits, upper-cased: what the board card shows.
    short: String,
    group: &'static str,
    cwd: &'a str,
    updated: u64,
    running_since: Option<u64>,
    /// What the session is at now, one line: the question, the error or the last reply.
    line: Option<String>,
    stopped: Option<String>,
    done: Option<String>,
    needs_you: bool,
    closed: bool,
    selected: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Reply {
    sections: Vec<Section>,
}
#[derive(Clone, Debug, Deserialize)]
struct Section {
    id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    count: Option<usize>,
    #[serde(default)]
    folded_default: bool,
    #[serde(default)]
    rows: Vec<Row>,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind")]
enum Row {
    Session {
        id: String,
        #[serde(default)]
        detail: Option<String>,
        #[serde(default)]
        detail_mode: Option<String>,
        #[serde(default)]
        trailing: Trailing,
    },
    /// A folder header: it folds the session rows after it, up to the next folder or note.
    Folder {
        cwd: String,
        #[serde(default)]
        folded_default: bool,
    },
    Note {
        text: String,
        #[serde(default)]
        action: Option<String>,
    },
}

/// The closed sessions a module is handed: the newest few, and how many there are.
#[derive(Default)]
pub(super) struct Closed<'a> {
    pub rows: Vec<Listed<'a>>,
    pub total: usize,
}

/// What a session row ends with. Fibo draws it, so a running clock ticks without
/// asking the module again: `"state"` (the default), `"age"`, `"elapsed"`, `"none"` or
/// `{"text": "…"}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Trailing {
    #[default]
    State,
    Age,
    /// How long the turn has run; a session not running shows its age.
    Elapsed,
    None,
    #[serde(untagged)]
    Text {
        text: String,
    },
}

/// One module, compiled off the UI thread on first use, and its last answer: an unchanged
/// state is not asked again, and changed states render off the UI thread with
/// stale-while-revalidate so a slow or trapping guest never stalls a frame.
pub(super) struct Loaded {
    module: Result<host::Module, String>,
    /// None while a background render holds it or after a failure (fresh instance next time).
    plugin: Option<host::Plugin>,
    last: Option<(Vec<u8>, Result<Reply, String>)>,
    /// State currently rendering on a background worker, if any.
    in_flight: Option<Vec<u8>>,
    /// Latest state queued while `in_flight` runs (single-slot coalescing).
    queued: Option<Vec<u8>>,
    /// Calls that failed in a row, and when it may be asked again after too many.
    failures: u32,
    paused_until: Option<std::time::Instant>,
}
impl Loaded {
    fn is_paused(&self, now: std::time::Instant) -> bool {
        self.paused_until.is_some_and(|until| now < until)
    }

    fn record_outcome(
        &mut self,
        state: Vec<u8>,
        plugin: Option<host::Plugin>,
        reply: Result<Reply, String>,
        now: std::time::Instant,
    ) {
        if reply.is_ok() {
            self.failures = 0;
            self.paused_until = None;
            self.plugin = plugin;
        } else {
            self.plugin = None;
            self.failures += 1;
            if self.failures >= FAILURES {
                self.failures = 0;
                self.paused_until = Some(now + PAUSE);
            }
        }
        self.last = Some((state, reply));
    }
}
/// What is shown while a module compiles: the classic list, with no message.
const COMPILING: &str = not_ui!("正在加载");
/// Calls that fail in a row before the module is left alone for `PAUSE`: each costs the UI
/// thread up to its deadline, on every state change.
const FAILURES: u32 = 3;
const PAUSE: std::time::Duration = std::time::Duration::from_secs(30);
/// Sections and rows taken from a reply. The bytes are capped by the host; this caps what
/// turns into elements, on the UI thread, outside the call's deadline.
const MAX_SECTIONS: usize = 100;
const MAX_ROWS: usize = 2000;

/// `Default` makes a new set after a reload; a compile that was going for the old set finds
/// its id gone and drops what it made.
pub(super) struct Views {
    modules: RefCell<HashMap<String, Loaded>>,
    compiling: RefCell<std::collections::HashSet<String>>,
    id: u64,
}
impl Default for Views {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self {
            modules: Default::default(),
            compiling: Default::default(),
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }
}

/// A reply the sidebar will draw, or why not.
fn accept(reply: Reply) -> Result<Reply, String> {
    let rows: usize = reply.sections.iter().map(|s| s.rows.len()).sum();
    if reply.sections.len() > MAX_SECTIONS || rows > MAX_ROWS {
        return Err(t!(
            "回复太多（{len} 段 {rows} 行，最多 {MAX_SECTIONS} 段 {MAX_ROWS} 行）",
            len = reply.sections.len(),
            rows,
            MAX_SECTIONS,
            MAX_ROWS
        ));
    }
    Ok(reply)
}

fn engine() -> Result<&'static host::Engine, String> {
    static ENGINE: OnceLock<Result<host::Engine, String>> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let engine = host::engine().map_err(|e| e.to_string())?;
            host::start_ticker(&engine);
            Ok(engine)
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Reads and compiles it. Slow: never on the UI thread.
fn compile(preset: &Preset) -> Result<host::Module, String> {
    let path = preset.wasm_path().ok_or(t!("没有 wasm 文件"))?;
    let meta = std::fs::metadata(&path)
        .map_err(|e| t!("读不了 {display}：{e}", display = path.display(), e))?;
    if meta.len() > host::MAX_WASM_BYTES as u64 {
        return Err(t!(
            "不是可用的 wasm：{e}",
            e = format!(
                "file too large ({} bytes, limit {})",
                meta.len(),
                host::MAX_WASM_BYTES
            )
        ));
    }
    let bytes = std::fs::read(&path)
        .map_err(|e| t!("读不了 {display}：{e}", display = path.display(), e))?;
    host::module(engine()?, &bytes).map_err(|e| t!("不是可用的 wasm：{e}", e))
}
fn instantiate(module: &host::Module) -> Result<host::Plugin, String> {
    host::Plugin::new(engine()?, module).map_err(|e| t!("加载失败：{e}", e))
}

fn run_plugin_render(
    module: &host::Module,
    plugin: Option<host::Plugin>,
    state: &[u8],
) -> (Option<host::Plugin>, Result<Reply, String>) {
    let mut plugin = match plugin {
        Some(p) if !p.is_poisoned() => p,
        _ => match instantiate(module) {
            Ok(p) => p,
            Err(e) => return (None, Err(e)),
        },
    };
    let reply = plugin
        .render_json::<Reply>(state)
        .map_err(|e| t!("调用出错：{e}", e))
        .and_then(accept);
    if reply.is_ok() {
        (Some(plugin), reply)
    } else {
        (None, reply)
    }
}

/// The state string a session's group goes by, the same coarse words as the spec.
fn group_name(g: Status) -> &'static str {
    // The plugin protocol keeps its coarse words: the same buckets as the native list.
    match super::sidebar_list::bucket(g) {
        // Finished turns joined 要你处理 on 11-03; plugins still read them as `review`.
        Bucket::Attention => match g {
            Status::Waiting | Status::Error => g.key(),
            _ => "review",
        },
        Bucket::Running => "running",
        Bucket::Done => "review",
        Bucket::Stopped => "paused",
        Bucket::Fresh => "fresh",
        Bucket::Stale => "stale",
    }
}

/// The id's tail: ids share prefixes (dates, `visual-`), their ends differ.
pub(super) fn short_id(cli_session_id: &str) -> String {
    let alnum: Vec<char> = cli_session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    alnum[alnum.len().saturating_sub(4)..]
        .iter()
        .collect::<String>()
        .to_uppercase()
}

impl Workbench {
    fn wasm_state(&self, open: &[Listed], closed: &Closed, current: Option<&str>) -> Vec<u8> {
        let first = |t: &str| {
            t.lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(|l| l.chars().take(T::TAB_TIP_REASON_CHARS).collect::<String>())
        };
        let state = State {
            sessions: open
                .iter()
                .map(|l| (l, false))
                .chain(closed.rows.iter().map(|l| (l, true)))
                .map(|(listed, closed)| {
                    let (s, g, _) = listed;
                    let content = self.workspace.content.get(&s.id);
                    // The sidebar's own answer, so 要你处理 means the same in both.
                    let b = self.row_bucket(listed);
                    StateSession {
                        id: &s.id,
                        title: self.session_title(s),
                        agent: s.runtime.name(),
                        short: short_id(&s.cli_session_id),
                        group: group_name(*g),
                        cwd: &s.cwd,
                        updated: self.session_updated(s),
                        running_since: content
                            .filter(|_| b == Bucket::Running)
                            .map(|c| c.clock_from())
                            .filter(|t| *t > 0),
                        line: content
                            .map(|c| fibo_core::content::short(&c.headline(), 100))
                            .filter(|l| !l.trim().is_empty()),
                        stopped: match b {
                            Bucket::Attention => self.attention_reason(s, *g),
                            Bucket::Stopped => content.and_then(|c| first(&c.last_reply)),
                            _ => None,
                        },
                        // Finished for you to check: 要你处理 now, but still the last word.
                        done: content
                            .filter(|_| *g == Status::Review)
                            .and_then(|c| first(&c.last_reply)),
                        needs_you: b == Bucket::Attention,
                        closed,
                        selected: current == Some(s.id.as_str()),
                    }
                })
                .collect(),
            closed_total: closed.total,
            // Whole minutes, so a clock tick alone never asks the module again.
            now: now() / 60 * 60,
            lang: match fibo_core::i18n::lang() {
                fibo_core::i18n::Lang::En => "en",
                fibo_core::i18n::Lang::Zh => "zh",
            },
        };
        serde_json::to_vec(&state).unwrap_or_default()
    }
    /// The module's sections for this state, from its last answer when nothing changed.
    /// First compile and subsequent renders run off the UI thread (stale-while-revalidate).
    fn wasm_reply(
        &self,
        preset: &Preset,
        open: &[Listed],
        closed: &Closed,
        current: Option<&str>,
        cx: &Context<Self>,
    ) -> Result<Reply, String> {
        let now_instant = std::time::Instant::now();
        // Fast exits before serializing State JSON on every frame.
        {
            let mut views = self.sidebar.wasm.modules.borrow_mut();
            let Some(view) = views.get_mut(&preset.id) else {
                drop(views);
                self.start_compile(preset, cx);
                return Err(COMPILING.to_owned());
            };
            if let Err(e) = &view.module {
                return Err(e.clone());
            }
            if view.is_paused(now_instant) {
                return view
                    .last
                    .as_ref()
                    .map_or(Err(t!("连续失败，稍后再试").to_owned()), |(_, r)| r.clone());
            }
            view.paused_until = None;
        }
        let state = self.wasm_state(open, closed, current);
        let mut launch: Option<(host::Module, Option<host::Plugin>, Vec<u8>)> = None;
        let reply = {
            let mut views = self.sidebar.wasm.modules.borrow_mut();
            let Some(view) = views.get_mut(&preset.id) else {
                return Err(COMPILING.to_owned());
            };
            if let Some((input, reply)) = &view.last
                && *input == state
            {
                return reply.clone();
            }
            let stale = view
                .last
                .as_ref()
                .map_or_else(|| Err(COMPILING.to_owned()), |(_, r)| r.clone());
            if view.in_flight.is_some() {
                if view.in_flight.as_deref() != Some(state.as_slice()) {
                    view.queued = Some(state);
                }
                return stale;
            }
            if let Ok(module) = &view.module {
                view.in_flight = Some(state.clone());
                launch = Some((module.clone(), view.plugin.take(), state));
            }
            stale
        };
        if let Some((module, plugin, state)) = launch {
            self.start_render(preset.id.clone(), module, plugin, state, cx);
        }
        reply
    }
    /// Runs one plugin call off the UI thread and redraws when its answer arrives.
    fn start_render(
        &self,
        key: String,
        module: host::Module,
        plugin: Option<host::Plugin>,
        state: Vec<u8>,
        cx: &Context<Self>,
    ) {
        let id = self.sidebar.wasm.id;
        cx.spawn(async move |this, cx| {
            let (plugin, state, reply) = cx
                .background_spawn(async move {
                    let (plugin, reply) = run_plugin_render(&module, plugin, &state);
                    (plugin, state, reply)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let views = &this.sidebar.wasm;
                if views.id != id {
                    return;
                }
                let next = {
                    let mut map = views.modules.borrow_mut();
                    let Some(view) = map.get_mut(&key) else {
                        return;
                    };
                    view.in_flight = None;
                    let now_instant = std::time::Instant::now();
                    view.record_outcome(state, plugin, reply, now_instant);
                    if view.is_paused(now_instant) {
                        view.queued = None;
                        None
                    } else if let (Some(next_state), Ok(module)) =
                        (view.queued.take(), view.module.as_ref())
                    {
                        view.in_flight = Some(next_state.clone());
                        Some((module.clone(), view.plugin.take(), next_state))
                    } else {
                        None
                    }
                };
                if let Some((module, plugin, next_state)) = next {
                    this.start_render(key, module, plugin, next_state, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// Compiles a preset's module on a background thread, once, and redraws when it lands.
    fn start_compile(&self, preset: &Preset, cx: &Context<Self>) {
        let views = &self.sidebar.wasm;
        if !views.compiling.borrow_mut().insert(preset.id.clone()) {
            return;
        }
        let (preset, id) = (preset.clone(), views.id);
        cx.spawn(async move |this, cx| {
            let key = preset.id.clone();
            let module = cx.background_spawn(async move { compile(&preset) }).await;
            let _ = this.update(cx, |this, cx| {
                let views = &this.sidebar.wasm;
                if views.id != id {
                    return;
                }
                views.compiling.borrow_mut().remove(&key);
                views.modules.borrow_mut().insert(
                    key,
                    Loaded {
                        module,
                        plugin: None,
                        last: None,
                        in_flight: None,
                        queued: None,
                        failures: 0,
                        paused_until: None,
                    },
                );
                cx.notify();
            });
        })
        .detach();
    }
    /// The rows for a `wasm` preset, or the classic list under the reason it failed.
    /// Returns whether the module's answer is shown: it then owns the closed sessions too.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn wasm_rows(
        &self,
        preset: &Preset,
        sessions: Vec<Listed>,
        closed: &Closed,
        current: Option<&str>,
        push: &mut AddRow,
        out: &mut Vec<gpui::AnyElement>,
        cx: &Context<Self>,
    ) -> bool {
        let reply = match self.wasm_reply(preset, &sessions, closed, current, cx) {
            Ok(r) => r,
            Err(why) if why == COMPILING => {
                for l in sessions {
                    push(out, l, None, End::State);
                }
                return false;
            }
            Err(why) => {
                out.push(
                    label(t!(
                        "左栏「{name}」没能排出来，先排成一列显示：{why}",
                        name = fibo_core::i18n::say(&preset.name),
                        why
                    ))
                    .px(px(T::S8))
                    .mt(px(T::S12))
                    .text_size(px(T::CHIP_SIZE))
                    .text_color(Tone::Danger.ink())
                    .into_any_element(),
                );
                for l in sessions {
                    push(out, l, None, End::State);
                }
                return false;
            }
        };
        let find = |id: &str| {
            sessions
                .iter()
                .chain(closed.rows.iter())
                .find(|l| l.0.id == id)
                .copied()
        };
        for section in reply.sections {
            let key = format!("wasm:{}:{}", preset.id, section.id);
            let open = self.sidebar.open(&key, !section.folded_default);
            let named = section
                .rows
                .iter()
                .filter(|r| matches!(r, Row::Session { id, .. } if find(id).is_some()))
                .count();
            let notes = section.rows.iter().any(|r| matches!(r, Row::Note { .. }));
            if named == 0 && !notes {
                continue;
            }
            if let Some(title) = section.title.clone() {
                out.push(
                    self.heading(title, section.count.unwrap_or(named), cx)
                        .into_any_element(),
                );
            }
            // Whether the folder the next session rows sit under is open.
            let mut in_open_folder = true;
            for (i, row) in section.rows.iter().enumerate() {
                match row {
                    Row::Note { text, action } => {
                        in_open_folder = true;
                        out.push(self.wasm_note(
                            format!("{key}:{i}"),
                            &key,
                            text.clone(),
                            action.as_deref(),
                            open,
                            cx,
                        ))
                    }
                    Row::Folder {
                        cwd,
                        folded_default,
                    } => {
                        let under: Vec<Listed> = section.rows[i + 1..]
                            .iter()
                            .take_while(|r| matches!(r, Row::Session { .. }))
                            .filter_map(|r| match r {
                                Row::Session { id, .. } => find(id),
                                _ => None,
                            })
                            .collect();
                        let folder = format!("{key}:dir:{cwd}");
                        in_open_folder = self.sidebar.open(&folder, !folded_default);
                        if !open || under.is_empty() {
                            continue;
                        }
                        let needs = under
                            .iter()
                            .filter(|l| self.row_bucket(l) == Bucket::Attention)
                            .count();
                        let running = under.iter().any(|l| self.row_bucket(l) == Bucket::Running);
                        out.push(self.folder_row(
                            cwd,
                            &folder,
                            under.len(),
                            needs,
                            in_open_folder,
                            running,
                            cx,
                        ));
                    }
                    Row::Session {
                        id,
                        detail,
                        detail_mode,
                        trailing,
                    } => {
                        let Some(l) = find(id) else {
                            continue;
                        };
                        // The session you are in stays in sight while its section is folded.
                        let selected = current == Some(id.as_str());
                        if !(open && in_open_folder) && !selected {
                            continue;
                        }
                        let shown = match detail_mode.as_deref() {
                            Some("always") => detail.clone(),
                            Some("selected") if selected => detail.clone(),
                            _ => None,
                        };
                        push(
                            out,
                            l,
                            shown.map(RowDetail::Text),
                            self.wasm_end(l, trailing, cx),
                        );
                    }
                }
            }
        }
        true
    }
    /// When the unfinished turn began, including one only its sub-agents keep going.
    pub(super) fn turn_started(&self, s: &AgentSession) -> Option<u64> {
        self.workspace
            .content
            .get(&s.id)
            .and_then(|c| (fibo_core::content::Content::running_since)(c))
    }
    /// The time a sidebar row sorts by: when the turn began for live work, which holds
    /// still while it prints, otherwise when the session last changed.
    pub(super) fn row_time(&self, s: &AgentSession, g: Status) -> u64 {
        match g {
            Status::Running => self.turn_started(s),
            _ => None,
        }
        .unwrap_or_else(|| self.session_updated(s))
    }
    fn wasm_end(&self, (s, _, _): Listed, trailing: &Trailing, cx: &Context<Self>) -> End {
        let ago = || crate::model::time::ago(self.session_updated(s), crate::model::time::now());
        match trailing {
            Trailing::State => End::State,
            Trailing::None => End::Nothing,
            Trailing::Age => End::Text(ago()),
            Trailing::Elapsed => match self.turn_started(s) {
                Some(at) => {
                    self.tick_turn(cx);
                    End::Text(super::layout::turn_clock(now().saturating_sub(at)))
                }
                None => End::Text(ago()),
            },
            Trailing::Text { text } => End::Text(text.chars().take(TRAILING_CHARS).collect()),
        }
    }
    /// A note row: plain text, or a way to fold its section, open ⌘P, 鸟瞰 or the closed
    /// sessions there.
    fn wasm_note(
        &self,
        id: String,
        section: &str,
        text: String,
        action: Option<&str>,
        open: bool,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let row = div()
            .id(gpui::SharedString::from(format!("sidebar-note-{id}")))
            .min_h(px(T::ROW))
            .px(px(T::S8))
            .flex()
            .items_center()
            .gap(px(T::S6))
            .rounded(px(T::CONTROL_RADIUS))
            .text_size(px(T::CHIP_SIZE))
            .text_color(T::color(T::muted()))
            .child(div().flex_1().min_w_0().truncate().child(text));
        let section = section.to_owned();
        match action {
            Some("toggle") => {
                row.cursor_pointer()
                    .hover(|s| s.bg(T::color(T::raised())))
                    .child(if open { "⌄" } else { "›" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_sidebar_group(&section, open, cx)
                    }))
                    .into_any_element()
            }
            Some("palette") => row
                .cursor_pointer()
                .hover(|s| s.bg(T::color(T::raised())))
                .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx)))
                .into_any_element(),
            Some("overview") => row
                .cursor_pointer()
                .hover(|s| s.bg(T::color(T::raised())))
                .on_click(cx.listener(|this, _, _, cx| this.show_overview(cx)))
                .into_any_element(),
            Some("closed") => row
                .cursor_pointer()
                .hover(|s| s.bg(T::color(T::raised())))
                .on_click(cx.listener(|this, _, window, cx| this.show_closed(None, window, cx)))
                .into_any_element(),
            _ => row.into_any_element(),
        }
    }
}

#[cfg(test)]
#[path = "sidebar_wasm_tests.rs"]
mod tests;
