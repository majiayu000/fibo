//! Per-CLI knowledge. Everything else in the daemon is CLI-agnostic and asks here: where a
//! CLI keeps its transcripts, how a transcript names its conversation, how its records map
//! onto a card, how a live process names the conversation it runs, and what to do with
//! one no transcript has claimed yet. Supporting another CLI is one `AgentSpec` (start and
//! resume commands) plus one `Adapter` here, or a declaration file and no code at all
//! (`declared`). See docs/architecture/PLUGIN_SYSTEM.md.
use crate::content::{Official, Parser};
use fibo_core::protocol::TerminalNote;
use fibo_core::{content::Source, model::Agent, model::AgentSession};
use serde_json::Value;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

pub(crate) mod claude;
mod claude_attach;
pub mod claude_quota;
mod claude_subagent_end;
mod claude_suggestion;
mod composer;
pub(crate) use composer::{composer, draft, review_draft, Composer};
pub(crate) mod claude_workflows;
pub(crate) mod codex;
mod codex_background;
mod codex_items;
mod codex_script;
mod cursor;
mod declared;
mod droid;
mod dsh;
mod dsh_store;
mod gemini;
mod grok;
mod grok_subagents;
mod hermes;
mod hermes_store;
pub mod hooks;
mod kimi;
pub mod launch;
pub(crate) mod limits;
pub(crate) mod menus;
pub mod models;
pub mod modes;
pub mod modes_drive;
pub use tool_lines::{describe_tool, Described, ToolCallLine, ToolOutput};
pub mod mirror;
mod permission;
mod pi;
mod qoder;
pub(crate) mod revert;
mod tool_lines;
mod trust;
mod turn_edits;
mod usage_lines;

/// What the host says on a terminal about an Agent it sees but cannot read: `text` is the
/// recognition hint, `note` the pane's words for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    pub text: String,
    pub note: TerminalNote,
}

/// What the host does with a recognised process no session has claimed yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pending {
    /// Its transcript will name it.
    Wait,
    /// It writes no transcript: say so on its terminal and only watch its exit.
    Unrecorded(Hint),
    /// Its conversation may run outside the PTY, so only screen evidence binds a log to it
    /// (`outside_pty`). With `title_status`, the terminal title paints its state meanwhile.
    Unbound { title_status: bool },
    /// Unbound like `Unbound { title_status: false }`, with nothing to say on its terminal
    /// yet (`--no-daemon` Codex before its first prompt).
    Quiet,
}

/// Any CLI's live process no session has claimed: unbound, so screen association and hooks
/// get their chance, unless a child of the same CLI is the one that will own the session.
pub fn unclaimed(
    process: &crate::recognition::Process,
    processes: &[crate::recognition::Process],
) -> Pending {
    if processes
        .iter()
        .any(|p| p.parent == process.pid && p.runtime == process.runtime)
    {
        Pending::Wait
    } else {
        Pending::Unbound {
            title_status: false,
        }
    }
}

/// The terminal's note for a recognised Agent whose command line names no conversation.
pub fn unbound_hint(agent: Agent) -> Hint {
    let cli = agent.executable();
    Hint {
        text: format!(
            "{}{cli}",
            fibo_core::i18n::say(fibo_core::protocol::AGENT_UNBOUND_PREFIX)
        ),
        note: TerminalNote {
            note: t!("{cli} · 发出第一句后对上对话", cli),
            why: t!(
                "Fibo 看到这个 {cli} 在跑，但它的命令行没写是哪段对话。发出第一句话后，按画面上的提示词对上；想启动就认出，运行一次 fibo hooks install 装上 Hook。",
                cli
            ),
        },
    }
}

/// The CLI's own account of its sessions: what was asked, and per entry of `due` it
/// answered for, that session's status.
pub type OfficialAnswer = (&'static str, io::Result<Vec<(usize, Official)>>);

/// The keys that send a typed message while the turn runs: after the step at hand (queue), or
/// into it now (steer). Measured per CLI: docs/phone-app/cli-turn-input.md.
#[derive(Debug, PartialEq, Eq)]
pub struct TurnKeys {
    pub queue: &'static [u8],
    pub steer: &'static [u8],
    /// Whether the steer key also sends the existing queue with no new text.
    pub send_now: bool,
}

/// A CLI's screen reader; its presence also advertises suggestion support.
pub type SuggestionReader = fn(&fibo_core::terminal::Vt) -> io::Result<Option<String>>;

pub trait Adapter: Sync {
    /// The directory this CLI writes transcripts under, honouring its own home override.
    fn root(&self, home: &Path) -> PathBuf;
    /// Bytes every line that reports tokens holds, to skip the rest of a long log unparsed;
    /// `None` when this CLI's log does not report them.
    fn usage_marker(&self) -> Option<&'static [u8]> {
        None
    }
    /// `(new tokens, cache reads)` a line says were used since `since`.
    fn usage_line(&self, _line: &[u8], _since: u64, _state: &mut UsageState) -> Option<(u64, u64)> {
        None
    }
    /// The key that interrupts its running turn and keeps it alive. Ctrl-C does on most
    /// CLIs; on one where it does something else this says which key does.
    fn interrupt_key(&self) -> &'static [u8] {
        b"\x03"
    }
    /// Its keys for queueing or steering a message, for a CLI measured to have both.
    fn turn_keys(&self) -> Option<TurnKeys> {
        None
    }
    /// Its single-choice menu ends in a row for the user's own words, laid out as
    /// `screen_lines::own_answer` reads it.
    fn own_answer_row(&self) -> bool {
        false
    }
    /// How it takes answers over a local API, for one that has it.
    fn answers(&self) -> Option<&'static fibo_core::agent_answers::Answers> {
        None
    }
    /// How many times to press it, for a CLI that asks to press again.
    fn interrupt_presses(&self) -> u32 {
        1
    }
    /// Its 「trust this folder?」 prompt, from a screen's last filled lines.
    fn trust_screen(&self, _lines: &[&str]) -> Option<crate::screen_ask::TrustScreen> {
        None
    }
    /// Its 「update first?」 picker at start, from a screen's last filled lines.
    fn update_screen(&self, _lines: &[&str]) -> Option<crate::screen_ask::UpdateScreen> {
        None
    }
    /// Its 「hooks need review」 menu at start, from a screen's last filled lines.
    fn hooks_screen(&self, _lines: &[&str]) -> Option<crate::screen_ask::HooksScreen> {
        None
    }
    /// Whether those lines end in a page where a key trusts a hook.
    fn hooks_page(&self, _lines: &[&str]) -> bool {
        false
    }
    /// Reads the CLI's report after its interrupt key. An obscured report is inconclusive.
    fn interrupt_background(&self) -> Option<fn(&str) -> io::Result<bool>> {
        None
    }
    /// Whether the environment its hooks run in says nobody is at this run (`claude -p`
    /// some tool starts inside a terminal): such a run is not the terminal's conversation.
    fn headless_hook(&self) -> bool {
        false
    }
    /// Whether a phone can read this CLI's tool calls back from its log: the two below.
    fn reads_tools(&self) -> bool {
        false
    }
    /// The call `id` as a log line of its holds it.
    fn tool_call_line(&self, _line: &Value, _id: &str) -> Option<ToolCallLine> {
        None
    }
    /// The output of call `id` as a log line of its holds it.
    fn tool_result_line(&self, _line: &Value, _id: &str) -> Option<ToolOutput> {
        None
    }
    /// Bytes every log line holding a finished file edit has; `None`: its log holds none.
    fn edit_marker(&self) -> Option<&'static [u8]> {
        None
    }
    /// The file edits a log line holds, with their paths.
    fn logged_edits(&self, _line: &Value) -> Vec<(String, fibo_core::turn_diff::Edit)> {
        Vec::new()
    }
    /// Whether a process is this CLI: its executable, or the script an interpreter runs.
    fn runs(&self, executable: &str, script: Option<&str>) -> bool;
    /// The conversation a live process names, and whether it opens its own transcript.
    fn process_session(&self, pid: u32, args: &[String]) -> (Option<String>, bool);
    /// The flags in a live process's argv that resuming its conversation should repeat.
    fn launch_flags(&self, _args: &[String]) -> Vec<String> {
        Vec::new()
    }
    /// A file the CLI rewrites when a process opens or closes a session. A process can
    /// write its transcript before registering, so a change here identifies processes again.
    fn registry(&self, _root: &Path) -> Option<PathBuf> {
        None
    }
    /// Where this CLI registers the conversations it runs outside any terminal (a daemon's
    /// background sessions), given its transcript root: a directory whose entries come and
    /// go with them. None: it runs none.
    fn background_registry(&self, _root: &Path) -> Option<PathBuf> {
        None
    }
    /// The background conversations live now, asked when that registry changed or one of
    /// their processes ended: (CLI session id, the id `AgentSpec::attach` takes, its pid).
    fn background_jobs(&self, _registry: &Path) -> io::Result<Vec<(String, String, Option<u32>)>> {
        Ok(vec![])
    }
    /// The account's usage limits as this CLI last recorded them beside its transcripts
    /// (a status-line snapshot, its own log), asked each time conversation `id`'s
    /// transcript grows. None: it records none outside the transcript.
    fn account(&self, _transcript: &Path, _id: &str) -> Option<fibo_core::quota::Quota> {
        None
    }
    /// How to ask the account for its limits as they are now, for a CLI whose
    /// `AgentSpec::asks_limits` says so.
    fn limits(&self) -> Option<&'static limits::Limits> {
        None
    }
    /// Whether a file under the root is a transcript.
    fn is_transcript(&self, path: &Path) -> bool {
        path.extension().is_some_and(|e| e == "jsonl")
    }
    /// Whether a directory under the root can hold transcripts; the walk skips the rest.
    fn descend(&self, _dir: &Path) -> bool {
        true
    }
    /// A record, decoded leniently enough to read metadata from a truncated header line.
    fn header_value(&self, line: &[u8]) -> Option<Value> {
        serde_json::from_slice(line).ok()
    }
    /// The conversation id and working directory a transcript record names.
    fn identity(&self, path: &Path, record: &Value) -> Option<(String, String)>;
    /// Facts kept beside the transcript rather than in it. Asked again until the session is
    /// known to be interactive or hidden.
    fn observe_file(&self, _parser: &mut Parser, _path: &Path) {}
    /// The name the CLI keeps for a transcript's conversation outside the transcript.
    fn name(&self, _root: &Path, _transcript: &Path) -> Option<String> {
        None
    }
    /// Session metadata a record carries: why it is hidden, whether it is interactive.
    fn metadata(&self, parser: &mut Parser, record: &Value);
    /// Whether a record is the user speaking; the bounded first-request search reads these.
    fn is_user(&self, record: &Value) -> bool;
    /// One transcript record onto the card.
    fn add(&self, parser: &mut Parser, record: &Value, at: u64, source: &Source);
    /// Whether subagents keep their own transcripts that name this one as their parent.
    fn links_children(&self) -> bool {
        false
    }
    /// The subagents this CLI keeps on disk beside a transcript, oldest first; `None`
    /// when it keeps none there.
    fn subagents(&self, _transcript: &Path) -> Option<Vec<fibo_core::content::Subagent>> {
        None
    }
    /// The parent transcript whose child list changed when this metadata file moved.
    fn subagent_parent(&self, _metadata: &Path) -> Option<PathBuf> {
        None
    }
    /// A live process of this CLI that no session has claimed yet.
    fn pending(
        &self,
        process: &crate::recognition::Process,
        processes: &[crate::recognition::Process],
    ) -> Pending {
        unclaimed(process, processes)
    }
    /// The title identifies a cloud conversation, not a candidate for a local log match.
    fn cloud_title<'a>(&self, _title: &'a str) -> Option<&'a str> {
        None
    }
    /// An unbound CLI's state. The screen can explain a cloud turn the title calls idle.
    fn title_status(&self, _title: &str, _tail: &str) -> Option<Hint> {
        None
    }
    /// Whether the terminal title this CLI sets says a turn is running (`Some(true)`), says
    /// it is not (`Some(false)`), or says nothing either way.
    fn title_busy(&self, _title: &str) -> Option<bool> {
        None
    }
    /// Recognizes a server shutdown on a failed resume. Only adapters that can
    /// prove this from the terminal need the launch identity after binding.
    fn resume_shutdown_reader(&self) -> Option<fn(&fibo_core::terminal::Vt) -> bool> {
        None
    }
    /// Reads the next-prompt suggestion, when this adapter knows how.
    fn input_suggestion(&self) -> Option<SuggestionReader> {
        None
    }
    /// A running turn's line at the bottom of the screen.
    fn screen_busy(&self, _tail: &str) -> Option<bool> {
        None
    }
    /// Where the commands a turn left running are known from.
    fn background_commands(&self) -> BackgroundCommands {
        BackgroundCommands::Hooks
    }
    /// Whether a conversation can run outside the PTY (a shared daemon), leaving no process
    /// or open-file evidence: then a log binds to a terminal only by what its screen shows,
    /// and logs the daemon keeps open are followed while one of its terminals is unbound.
    fn outside_pty(&self) -> bool {
        false
    }
    /// Paths the CLI knows about even when its live writer has not sent a file event.
    /// Each pair is a managed pane's working directory and process start time.
    fn live_rollouts(
        &self,
        _root: &Path,
        _directories: &[(String, u64)],
        _bound_ids: &[String],
    ) -> Vec<PathBuf> {
        vec![]
    }
    /// Asks the CLI itself how `due`, its sessions waiting on a dialog, stand. `None`: it
    /// has no such source. An error falls back to logs and screens, never fails a request.
    fn official(&self, _due: &[&(AgentSession, Option<u32>)]) -> Option<OfficialAnswer> {
        None
    }
    /// For live processes whose command line names no conversation, the one the CLI's own
    /// list of live sessions gives each pid, when exactly one. Empty when it keeps no such
    /// list or could not be asked; the screen and hooks then get their chance.
    fn sessions_by_pid(&self, _pids: &[u32]) -> Vec<(u32, String)> {
        vec![]
    }
    /// Where this CLI reads command hooks from and which events report to the host. A CLI
    /// whose processes or files already name their conversation needs none.
    fn hooks(&self, _home: &Path) -> Option<Hooks> {
        None
    }
    /// The variable this CLI sets on every command it runs, naming the conversation that
    /// ran it. Better than the terminal's: its commands may come from a shared daemon.
    fn conversation_env(&self) -> Option<&'static str> {
        None
    }
    /// Whether `var`, the environment of a hook or a `fibo` command, is one this CLI's
    /// background daemon gives the sessions it runs. A daemon keeps the environment of
    /// whichever terminal started it, so the terminal those variables name is not theirs.
    fn runs_in_background(&self, _var: &dyn Fn(&str) -> Option<String>) -> bool {
        false
    }
    /// Where this CLI finds skills, for one with no hook to be told things through.
    fn skills_dir(&self, _home: &Path) -> Option<PathBuf> {
        None
    }
    /// The bundled rules (`screen/<cli>.json`) that read a blocked question off this CLI's
    /// quiet screen. See `crate::screen_rules`.
    fn screen_rules(&self) -> &'static str {
        DEFAULT_SCREEN_RULES
    }
}
/// A CLI without its own screen rules is read with Claude Code's shapes, as every CLI was
/// before the rules became files.
pub(crate) const DEFAULT_SCREEN_RULES: &str = include_str!("screen/claude.json");
/// A CLI's hook settings: a JSON file with `hooks.<Event>[].hooks[]` command entries, the
/// shape Claude Code reads.
pub struct Hooks {
    pub settings: PathBuf,
    pub events: &'static [&'static str],
}

/// How a CLI tells what a turn that ended left running. Either way the commands get the
/// same judgment, job or server (`background_shells::judge`).
#[derive(Clone, Copy)]
pub enum BackgroundCommands {
    /// Its Stop hook lists them with their commands; a CLI with no such hook lists none.
    Hooks,
    /// Only its screen says so, read by this function. Which commands is found among the
    /// children of its processes (`cli_commands`), claimed by the log that started them.
    Screen(fn(&str) -> bool),
}

pub fn adapter(agent: Agent) -> &'static dyn Adapter {
    match agent {
        Agent::Codex => &codex::Codex,
        Agent::Claude => &claude::Claude,
        Agent::Grok => &grok::Grok,
        Agent::Cursor => &cursor::Cursor,
        Agent::Qoder => &qoder::Qoder,
        Agent::Hermes => &hermes::Hermes,
        Agent::Droid => &droid::Droid,
        Agent::Pi => &pi::Pi(false),
        Agent::Omp => &pi::Pi(true),
        Agent::Dsh => &dsh::Dsh,
        Agent::Kimi => &kimi::Kimi,
        Agent::Gemini => &gemini::Gemini,
        _ => declared()
            .iter()
            .find(|d| d.agent() == agent)
            .map_or(&declared::Missing as &dyn Adapter, |d| d as &dyn Adapter),
    }
}

/// Every registered CLI that is not built in, read from its declaration; again whenever
/// the registry was replaced. A replaced set stays alive for whoever still holds an adapter.
fn declared() -> &'static [declared::Declared] {
    static DECLARED: fibo_core::plugin::Slot<(u64, Vec<declared::Declared>)> =
        fibo_core::plugin::Slot::new();
    let now = fibo_core::agent::generation();
    if let Some((at, set)) = DECLARED.get() {
        if *at == now {
            return set;
        }
    }
    let set = Agent::all()
        .into_iter()
        .filter_map(declared::Declared::new)
        .collect();
    &DECLARED.set((now, set)).1
}

/// `roots` after plugins changed: the built-ins' as they are (a fixture chooses its own),
/// and each declared CLI's as its declaration says now; one no longer declared has none.
pub fn roots_after_reload(
    roots: &[(Agent, std::path::PathBuf)],
    home: &Path,
) -> Vec<(Agent, std::path::PathBuf)> {
    let declared_now = |a: &Agent| a.spec().is_some_and(|s| s.file.is_some());
    let mut out: Vec<_> = roots
        .iter()
        .filter(|(a, _)| a.spec().is_some() && !declared_now(a))
        .cloned()
        .collect();
    out.extend(
        Agent::all()
            .into_iter()
            .filter(declared_now)
            .map(|a| (a, adapter(a).root(home)))
            .filter(|(_, root)| !root.as_os_str().is_empty())
            // As the index keeps roots: file events name the real path, not a symlink's.
            .map(|(a, root)| {
                let real = fibo_platform::file_watch::normalized(&root).unwrap_or(root);
                (a, real)
            }),
    );
    out
}

/// Each CLI's transcript root under `home`; a CLI that writes none has no root.
/// What counting a log's tokens remembers between lines.
pub struct UsageState<'a> {
    /// Replies already counted, across files.
    pub seen: &'a mut HashSet<String>,
    /// The running total this file's CLI logs.
    pub running: &'a mut u64,
}
pub fn usage_marker(agent: Agent) -> Option<&'static [u8]> {
    adapter(agent).usage_marker()
}
pub fn usage_line(
    agent: Agent,
    line: &[u8],
    since: u64,
    state: &mut UsageState,
) -> Option<(u64, u64)> {
    adapter(agent).usage_line(line, since, state)
}

/// The terminal the calling process's environment names (`MOORING_TERMINAL`), unless an
/// Agent's background daemon runs it: the daemon's sessions all name the terminal that
/// happened to start it (Claude Code 2.1.335 forks and `--bg` sessions).
pub fn terminal_env() -> Option<String> {
    terminal_in(|name| std::env::var(name).ok())
}
/// The per-terminal hook capability token (`MOORING_HOOK_TOKEN`), unset inside a
/// background daemon whose inherited terminal environment does not belong to its session.
pub fn hook_token_env() -> Option<String> {
    hook_token_in(|name| std::env::var(name).ok())
}
pub(crate) fn terminal_in(var: impl Fn(&str) -> Option<String>) -> Option<String> {
    if in_background_daemon(&var) {
        return None;
    }
    var(fibo_core::protocol::TERMINAL_ENV).filter(|t| !t.is_empty())
}
fn hook_token_in(var: impl Fn(&str) -> Option<String>) -> Option<String> {
    if in_background_daemon(&var) {
        return None;
    }
    var(fibo_core::protocol::HOOK_TOKEN_ENV).filter(|t| !t.is_empty())
}
fn in_background_daemon(var: &impl Fn(&str) -> Option<String>) -> bool {
    Agent::all()
        .into_iter()
        .any(|a| adapter(a).runs_in_background(var))
}
/// The conversations the calling process says it runs in, in its CLI's own ids, for the
/// CLIs that say so.
pub fn calling_conversations() -> Vec<(Agent, String)> {
    Agent::all()
        .into_iter()
        .filter_map(|a| Some((a, std::env::var(adapter(a).conversation_env()?).ok()?)))
        .filter(|(_, id)| !id.is_empty())
        .collect()
}
pub fn edit_marker(agent: Agent) -> Option<&'static [u8]> {
    adapter(agent).edit_marker()
}
pub fn logged_edits(agent: Agent, line: &Value) -> Vec<(String, fibo_core::turn_diff::Edit)> {
    adapter(agent).logged_edits(line)
}
pub fn reads_tools(agent: Agent) -> bool {
    adapter(agent).reads_tools()
}
pub fn tool_call_line(agent: Agent, line: &Value, id: &str) -> Option<ToolCallLine> {
    adapter(agent).tool_call_line(line, id)
}
pub fn tool_result_line(agent: Agent, line: &Value, id: &str) -> Option<ToolOutput> {
    adapter(agent).tool_result_line(line, id)
}

pub fn roots(home: &Path) -> Vec<(Agent, PathBuf)> {
    Agent::all()
        .into_iter()
        .map(|a| (a, adapter(a).root(home)))
        .filter(|(_, root)| !root.as_os_str().is_empty())
        .collect()
}

/// The CLI a `ps` command line runs, if any.
pub fn from_argv(argv: &[String]) -> Option<Agent> {
    let executable = program_name(argv.first()?);
    // Windows gives a script's path in either slash, often both.
    let script = is_interpreter(executable)
        .then(|| argv.get(1).map(|s| s.replace('\\', "/")))
        .flatten();
    Agent::all()
        .into_iter()
        .find(|a| adapter(*a).runs(executable, script.as_deref()))
}

/// What a program is called, from a path as any system writes it: no directory, no `.exe`.
fn program_name(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name
        .len()
        .checked_sub(4)
        .filter(|at| name.is_char_boundary(*at))
    {
        Some(at) if name[at..].eq_ignore_ascii_case(".exe") => &name[..at],
        _ => name,
    }
}

/// A shebang leaves the npm bin link in argv, even when the package script
/// itself has another name. Match only the interpreter's entry point.
fn npm_bin(program: &str, script: &str, name: &str) -> bool {
    matches!(program, "node" | "bun")
        && script
            .strip_suffix(name)
            .is_some_and(|dir| dir.ends_with("/bin/") || dir.ends_with("/node_modules/.bin/"))
}

fn is_interpreter(program: &str) -> bool {
    matches!(program, "node" | "bun") || program.to_ascii_lowercase().starts_with("python")
}

/// The conversation id and working directory a transcript line names.
pub fn identity(agent: Agent, path: &Path, line: &[u8]) -> Option<(String, String)> {
    let adapter = adapter(agent);
    adapter
        .identity(path, &adapter.header_value(line)?)
        .filter(|(id, _)| !id.is_empty())
}

/// The environment variable a CLI's home can be moved with, or `home/default`.
/// The last `n` non-empty lines of a screen, trimmed, bottom first.
fn bottom_lines(tail: &str, n: usize) -> impl Iterator<Item = &str> {
    tail.lines()
        .rev()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(n)
}
fn home_dir(home: &Path, var: &str, default: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(default))
}

/// Only an explicit, unambiguous selector is process-to-session evidence. A trailing `=`
/// in `names` permits that spelling; Pi, for example, does not accept `--session=id`.
/// Consume known string options so a prompt containing a selector stays just a prompt.
fn session_arg<'a>(args: &'a [String], names: &[&str], values: &[&str]) -> Option<&'a str> {
    let mut found = None;
    let mut args = args.iter().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--" {
            break;
        }
        if values.contains(&arg.as_str()) {
            args.next();
            continue;
        }
        let value = if !arg.ends_with('=') && names.contains(&arg.as_str()) {
            Some(args.next()?.as_str())
        } else {
            names
                .iter()
                .filter(|n| n.ends_with('='))
                .find_map(|n| arg.strip_prefix(n))
        };
        if let Some(value) = value {
            if found.is_some() || value.is_empty() || value.starts_with('-') {
                return None;
            }
            found = Some(value);
        }
    }
    found
}

/// Cards hide sessions run in throwaway directories; a managed terminal still shows them.
pub(crate) fn temporary(cwd: &str) -> bool {
    [
        "/tmp",
        "/private/tmp",
        "/var/tmp",
        "/private/var/tmp",
        "/var/folders",
        "/private/var/folders",
    ]
    .iter()
    .any(|root| cwd == *root || cwd.starts_with(&format!("{root}/")))
}

/// The flags after `executable` in an argv that a resume repeats: `flags` stand alone,
/// `values` take the next argument (or `=value`), `lists` every argument up to the next
/// flag. Subcommands, prompts, ids and unlisted flags stay behind.
pub(crate) fn carried(
    args: &[String],
    executable: &str,
    flags: &[&str],
    values: &[&str],
    lists: &[&str],
) -> Vec<String> {
    // Where the CLI's own arguments start: past its name, or past the script an interpreter
    // runs, which on Windows is the package's own file and not named after the CLI.
    let by_name = args.iter().position(|a| program_name(a) == executable);
    let by_script = args
        .first()
        .filter(|program| is_interpreter(program_name(program)) && args.len() > 1)
        .map(|_| 1);
    let Some(start) = by_name.or(by_script) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut rest = args[start + 1..].iter().peekable();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            break;
        }
        let name = arg.split_once('=').map_or(arg.as_str(), |(name, _)| name);
        if flags.contains(&arg.as_str()) {
            out.push(arg.clone());
        } else if values.contains(&name) || lists.contains(&name) {
            out.push(arg.clone());
            if name.len() != arg.len() {
                continue;
            }
            if lists.contains(&name) {
                while let Some(value) = rest.next_if(|v| !v.starts_with('-')) {
                    out.push(value.clone());
                }
            } else if let Some(value) = rest.next() {
                out.push(value.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod codex_header_tests;
#[cfg(test)]
mod consistency_tests;
#[cfg(test)]
mod program_tests;
