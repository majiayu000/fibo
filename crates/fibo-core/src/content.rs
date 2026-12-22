//! Small, sourced projections. The transcript and mechanical receipts remain distinct.
mod event;
mod gist;
mod left_behind;
mod plain;
mod plan_menu;
mod question;
mod waited;
use crate::model::AgentSession;
#[cfg(test)]
use crate::model::Workspace;
pub use crate::subagents::{Subagent, Workflow, WorkflowRun, WorkflowStep};
pub use gist::command_gist;
pub use left_behind::LeftBehind;
pub use plain::plain_line;
pub use plan_menu::PlanMenu;
use serde::{Deserialize, Serialize};
pub use waited::Waited;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub path: String,
    pub inode: u64,
    pub offset: u64,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quote {
    pub text: String,
    pub at: u64,
    pub source: Source,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub kind: String,
    pub summary: String,
    pub exit_code: Option<i32>,
    pub at: u64,
    pub source: Source,
}
impl Content {
    /// Failed verification records from the turn this card shows.
    pub fn failed_tests(&self) -> impl DoubleEndedIterator<Item = &Evidence> {
        self.evidence.iter().filter(|record| {
            record.kind == "test"
                && record.exit_code.is_some_and(|code| code != 0)
                && match self.turn_start_source.as_ref() {
                    Some(start)
                        if start.path == record.source.path
                            && start.inode == record.source.inode =>
                    {
                        record.source.offset > start.offset
                    }
                    // Older cards and hook-only starts cannot place two events in the same second.
                    _ => record.at > self.turn_started,
                }
        })
    }
}
impl Evidence {
    /// A record a criterion can hold: a test run, a commit or a file change. Plain commands,
    /// errors and an Agent's own words are never evidence.
    pub fn attachable(&self) -> bool {
        matches!(self.kind.as_str(), "file" | "test" | "commit")
    }
    /// It proves something: attachable and it succeeded. A failed test is kept as an attempt.
    pub fn proves(&self) -> bool {
        self.attachable() && self.exit_code == Some(0)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Turn {
    #[default]
    Unknown,
    Running,
    Waiting,
    Completed,
    Interrupted,
    Error,
}
/// What a turn touched past the files a card keeps, so its totals stay true.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evicted {
    /// The `turn_started` these belong to; any other means none.
    pub turn: u64,
    pub files: u32,
    pub added: u32,
    pub removed: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Content {
    #[serde(default)]
    pub interactive: bool,
    #[serde(default)]
    pub hidden_reason: String,
    #[serde(default)]
    pub first_ask_known: bool,
    pub title: String,
    /// The name the CLI itself keeps for the conversation: Claude's `/rename` title,
    /// Codex's generated thread name. Empty when it has none.
    #[serde(default)]
    pub name: String,
    pub asks: Vec<Quote>,
    pub evidence: Vec<Evidence>,
    pub last_reply: String,
    /// Set only when last_reply is a progress message in this turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_at: Option<u64>,
    /// Local HTTP(S) ports from a reply too long for the card. Keep only numbers,
    /// so a host takeover can still check the listener without enlarging the excerpt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub long_reply_ports: Vec<u16>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub long_reply_question: String,
    pub turn: Turn,
    pub turn_started: u64,
    /// The log record that began this turn, when the parser saw it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_start_source: Option<Source>,
    pub turn_key: String,
    /// The same prompt's key before a log reread recovered its actual start.
    /// Kept with the projection so a restart cannot separate the two identities.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub turn_key_before_recovery: String,
    pub updated: u64,
    pub completed_claim: bool,
    pub waiting: String,
    pub error: String,
    pub partial_history: bool,
    pub from_offset: u64,
    pub unknown_records: u64,
    /// Work still in flight when the turn last stopped, from the Stop hook payload.
    /// `None` means no payload reported it, which is unknown rather than "nothing runs".
    #[serde(default)]
    pub background: Option<Background>,
    /// Counts entries into Waiting, so one dialog reported by several signals is one event.
    #[serde(default)]
    pub waiting_episode: u32,
    /// A live wait can precede its log record and can recur without any log change.
    /// This display key is never written back to the parser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_event: Option<String>,
    /// Opaque target of the currently offered action. Never persisted or
    /// recreated from a display key after takeover.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_instance: Option<String>,
    /// The live Codex follow-up accepts a reply addressed to this wait.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub question_open: bool,
    /// How long this turn waited on the user (`clock_from`). Absent in cards written
    /// before 2026-11-18, whose clock counts from the turn's start as before.
    #[serde(default)]
    pub waited: Waited,
    /// Which signal set the current turn: 日志, Hook, 画面 or 官方状态.
    #[serde(default)]
    pub signal: String,
    #[serde(default)]
    pub signal_at: u64,
    /// What that signal carried, one "label：text" line each: the log record, the hook
    /// event, or the screen rule and the lines it saw.
    #[serde(default)]
    pub signal_detail: String,
    /// The last quiet-screen check that found no prompt and why. Live only, never stored.
    #[serde(default)]
    pub screen_check: String,
    /// The approval question on screen now, when the screen rule `approval` takes it;
    /// what 允许一次 / 拒绝 answer. Live only, never stored.
    #[serde(default)]
    pub approval: String,
    /// A live permission menu with no numbered approval keys. A banner can open
    /// the session and ask the host for an action. This flag never grants one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub permission_prompt: bool,
    /// A live prompt or unfinished child, even when a program reports the turn done.
    /// Projected by the host only. A stale transcript excerpt is not a live prompt.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub live_pending: bool,
    /// Over a CLI's own API: its kind and what 「always」 grants. Live, never stored.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub approval_kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub approval_always: String,
    /// A structured approval shown after a different one was answered via a notification.
    /// Live display identity only. It neither authorizes a reply nor changes ordinary waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_notification: Option<String>,
    /// The screen shows Claude's plan menu: AutoOrManual (1 auto, 2 manual) or ManualOnly
    /// (1 bypass permissions, 2 manual — phone hides 1). Live only, never stored.
    #[serde(default, skip_serializing_if = "PlanMenu::is_none")]
    pub plan_menu: PlanMenu,
    /// A child agent's explicit parent session id and task name, supplied by its adapter.
    #[serde(default)]
    pub parent: String,
    #[serde(default)]
    pub agent_name: String,
    /// The account's usage limits as this conversation's log last recorded them.
    #[serde(default)]
    pub quota: Option<crate::quota::Quota>,
    /// How full the context window was at the last request, when the log states the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<crate::context_fill::Fill>,
    /// Files this session changed, each with when it last did, newest last. Paths are as the
    /// tool call named them: absolute, or relative to the session's cwd.
    #[serde(default)]
    pub files: Vec<Touch>,
    #[serde(default)]
    pub evicted: Evicted,
    /// The choices of the question `waiting` holds, when the agent asked through its
    /// question tool (Claude's AskUserQuestion, Codex's request_user_input): the first
    /// question's option labels in order, so a pane can offer them as buttons. Empty for
    /// approvals, screen prompts and open questions.
    #[serde(default)]
    pub choices: Vec<String>,
    /// This turn's subagents, and older ones still running, oldest first. The sidebar
    /// shares this list across adapter metadata and child-thread logs.
    #[serde(default)]
    pub subagents: Vec<Subagent>,
    /// Subagents a task notification in this log reported as not finished, by id.
    #[serde(default)]
    pub stopped_subagents: Vec<String>,
    #[serde(default)]
    pub finished_subagents: Vec<String>,
    #[serde(default)]
    pub workflow_tasks: Option<(u64, Vec<String>)>,
    /// Workflow launches this log reported: run id, task id, name.
    #[serde(default)]
    pub workflow_runs: Vec<(String, String, String)>,
    /// The background shells the last Stop listed as running (Claude Code names each with
    /// its description and command). Which of them is a job the agent waits for is live
    /// evidence the host adds to its snapshot; stored, every one is `job: false`.
    #[serde(default)]
    pub shells: Vec<ShellTask>,
    /// The command the turn is running now, from its call until its result: a record names
    /// a command only once it ends, so a minutes-long one showed the one before it. Absent
    /// in cards written before 2026-11-12, which read as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_command: Option<Evidence>,
    /// The session this conversation went on in, when its CLI handed it to another one
    /// (Claude Code's `continued-in` record: a forked session run by its background daemon),
    /// or the background session `/resume` opened in its terminal, named by the first 8
    /// characters of its id as Claude Code prints it. Empty while this session is the one in use.
    #[serde(default)]
    pub continued_in: String,
    /// The CLI id of the conversation this one was forked from (Codex `forked_from_id`, the
    /// session Claude Code's copied records name); empty for one that was not.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub forked_from: String,
    /// The model that last answered, as the log names it; empty until one has.
    #[serde(default)]
    pub model: String,
    /// How this Agent is asking for permission, as its log last said it, in the words the
    /// phone shows (`agents::claude`, `agents::codex`); empty when no log said.
    #[serde(default)]
    pub permission: String,
    /// Semantic flag from the CLI; None means it has not been read.
    #[serde(default)]
    pub permission_full: Option<bool>,
}
/// A background shell the agent started and left running when its turn stopped.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellTask {
    pub id: String,
    pub description: String,
    /// Work that ends on its own and wakes the agent when it does (a test run, a build,
    /// a download): no port listening below it and younger than two hours. A server is not
    /// one. Nor is a shell the host could not look at, except one whose agent it looked
    /// under and did not find: the agent says it runs, so it counts, up to the same limit.
    #[serde(default)]
    pub job: bool,
    /// Which rule said so, for `fibo explain`. Like `job`, set only on the live snapshot.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// The port it listens on, the lowest if several. Live snapshot only, like `job`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Its process was seen and is gone; the agent has not said so yet. Live snapshot only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ended: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Touch {
    pub path: String,
    pub at: u64,
    /// Lines the session's edits added to and removed from this file in the turn that last
    /// touched it, as its edit calls described them (old and new text, or a patch).
    #[serde(default)]
    pub added: u32,
    #[serde(default)]
    pub removed: u32,
}
/// Changed files a card keeps; the oldest goes first, so a long session keeps its latest.
const TOUCHES: usize = 64;
impl Content {
    /// Whether this conversation went on in `cli_id` (see `continued_in`).
    pub fn continues_in(&self, cli_id: &str) -> bool {
        let to = self.continued_in.as_str();
        !to.is_empty() && (cli_id == to || (to.len() == 8 && cli_id.starts_with(to)))
    }
    /// Records that `path` changed at `at` by `added` and `removed` lines; a path already
    /// listed moves to the end, keeping its counts while the same turn touches it again.
    /// Returns the path this pushed off the list, if the current turn had touched it.
    pub fn touch(&mut self, path: &str, at: u64, added: u32, removed: u32) -> Option<String> {
        let (at, added, removed) = match self.files.iter().position(|t| t.path == path) {
            Some(i) => {
                let old = self.files.remove(i);
                if old.at >= self.turn_started {
                    (old.at.max(at), old.added + added, old.removed + removed)
                } else {
                    (old.at.max(at), added, removed)
                }
            }
            None => (at, added, removed),
        };
        self.files.push(Touch {
            path: path.into(),
            at,
            added,
            removed,
        });
        if self.files.len() <= TOUCHES {
            return None;
        }
        let gone = self.files.remove(0);
        if gone.at < self.turn_started {
            return None;
        }
        if self.evicted.turn != self.turn_started {
            self.evicted = Evicted {
                turn: self.turn_started,
                ..Default::default()
            };
        }
        self.evicted.files += 1;
        self.evicted.added += gone.added;
        self.evicted.removed += gone.removed;
        Some(gone.path)
    }
}
impl Content {
    /// Start of the indexed turn in Unix seconds, or zero before a start was observed.
    pub fn turn_started_at(&self) -> u64 {
        self.turn_started
    }

    /// Identity of the recorded end, used to order live cues within the same second.
    pub fn ended_turn(&self) -> Option<(u64, &str)> {
        matches!(self.turn, Turn::Completed | Turn::Interrupted)
            .then_some((self.signal_at, self.turn_key.as_str()))
    }

    /// A failure can arrive after a reply, without starting another turn.
    pub fn failed_at(&self) -> Option<u64> {
        (self.turn == Turn::Error).then_some(self.signal_at)
    }

    /// The files the current turn touched, oldest first.
    pub fn turn_files(&self) -> impl DoubleEndedIterator<Item = &Touch> {
        self.files.iter().filter(|t| t.at >= self.turn_started)
    }
    /// What tells this turn from another as far as its changes go: when it began and when
    /// it last touched a file.
    pub fn turn_key(&self) -> (u64, u64) {
        let last = self.turn_files().map(|t| t.at).max().unwrap_or(0);
        (self.turn_started, last)
    }
    /// What the card lost of this turn off its list of files.
    fn turn_evicted(&self) -> Evicted {
        if self.evicted.turn == self.turn_started {
            self.evicted
        } else {
            Evicted::default()
        }
    }
    /// How many files the current turn touched, however few the card still lists.
    pub fn turn_file_count(&self) -> usize {
        self.turn_files().count() + self.turn_evicted().files as usize
    }
    /// Lines added and removed in the current turn, over every file it touched.
    pub fn turn_lines(&self) -> (u32, u32) {
        let lost = self.turn_evicted();
        self.turn_files()
            .fold((lost.added, lost.removed), |(a, r), t| {
                (a + t.added, r + t.removed)
            })
    }
}
/// In-flight work by kind. Agents (subagents, workflows, teammates, cloud sessions, MCP
/// tasks) keep a stopped turn working. A monitor or a scheduled wakeup will wake the session
/// again, so it is not done either: it is waiting to wake, as Claude Code's agent view shows
/// it. A shell that is a job (see [`ShellTask::job`]) keeps the turn working too: it ends
/// and the agent carries on. The other shells (servers) wake nothing: the turn is simply
/// over, with a note that they are still there ([`Content::left_behind`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Background {
    pub agents: u32,
    pub shells: u32,
    pub monitors: u32,
    pub crons: u32,
    /// Of `shells`, the jobs: set only on the host's live snapshot, never stored.
    #[serde(default)]
    pub jobs: u32,
}
impl Background {
    pub fn keeps_working(&self) -> bool {
        self.agents > 0 || self.jobs > 0
    }
    pub fn wakes(&self) -> bool {
        self.monitors > 0 || self.crons > 0
    }
    /// "后台仍有子 Agent 1 个、shell 2 个", or `None` when nothing is in flight.
    pub fn describe(&self) -> Option<String> {
        let shells = self.shells - self.jobs.min(self.shells);
        let mut parts = Vec::new();
        if self.agents > 0 {
            parts.push(t!("子 Agent {n} 个", n = self.agents));
        }
        if self.jobs > 0 {
            parts.push(t!("任务 {n} 个", n = self.jobs));
        }
        if shells > 0 {
            parts.push(t!("shell {n} 个", n = shells));
        }
        if self.monitors > 0 {
            parts.push(t!("监视任务 {n} 个", n = self.monitors));
        }
        if self.crons > 0 {
            parts.push(t!("已排定唤醒 {n} 个", n = self.crons));
        }
        (!parts.is_empty()).then(|| t!("后台仍有{list}", list = parts.join(t!("、"))))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Here {
    pub ask: String,
    pub done: String,
    pub stopped: String,
    pub next: String,
}
pub fn short(text: &str, limit: usize) -> String {
    let mut s: String = text.chars().take(limit).collect();
    if text.chars().count() > limit {
        s.push('…');
    }
    s
}
/// A first ask as a name: the polite lead-in most asks share ("你帮我看看") goes,
/// so tabs and rows start with what differs. Runs of spaces, as in a pasted table
/// row, become one so the name is not mostly blank. Pasted page chrome, table rules
/// and bare ids name nothing and go while words remain; a link reads as its site and
/// last path segment, and a leading slash command gives way to its argument.
pub fn topic(title: &str) -> String {
    let lines: Vec<&str> = title.lines().filter(|l| !l.trim().is_empty()).collect();
    let kept: Vec<&str> = lines.iter().copied().filter(|l| !noise(l)).collect();
    let title = if kept.is_empty() { lines } else { kept }
        .iter()
        .flat_map(|l| l.split_whitespace())
        .map(link)
        .collect::<Vec<_>>()
        .join(" ");
    const LEAD: [&str; 20] = [
        not_ui!("你"),
        not_ui!("请"),
        not_ui!("帮我"),
        not_ui!("帮忙"),
        not_ui!("麻烦"),
        not_ui!("能不能"),
        not_ui!("可以"),
        not_ui!("看看"),
        not_ui!("看下"),
        not_ui!("看一下"),
        not_ui!("查查"),
        not_ui!("查一下"),
        not_ui!("一下"),
        not_ui!("我想要"),
        not_ui!("我想"),
        not_ui!("我准备"),
        not_ui!("我要"),
        not_ui!("，"),
        ",",
        " ",
    ];
    // A pasted image leaves "[Image #1]" where it was; it names nothing.
    fn image(s: &str) -> Option<(usize, usize)> {
        let at = s.find("[Image #")?;
        let n = &s[at + "[Image #".len()..];
        let digits = n.len() - n.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        n[digits..].starts_with(']').then_some(())?;
        (digits > 0).then_some((at, at + "[Image #".len() + digits + 1))
    }
    let mut rest = title.trim();
    // "/goal 只要一张立绘" names what follows the command.
    if let Some((command, argument)) = rest.split_once(' ')
        && command.len() > 1
        && command.starts_with('/')
        && !command[1..].contains('/')
        && argument.trim().chars().count() >= 4
    {
        rest = argument.trim_start();
    }
    loop {
        // An image placeholder goes whenever words follow it, however few.
        if let Some((0, to)) = image(rest)
            && !rest[to..].trim().is_empty()
        {
            rest = rest[to..].trim_start();
            continue;
        }
        match LEAD.iter().find_map(|p| rest.strip_prefix(p)) {
            Some(next) if next.trim().chars().count() >= 4 => rest = next,
            _ => break,
        }
    }
    // Placeholders further in go too, as long as words remain.
    let mut bare = rest.to_owned();
    while let Some((from, to)) = image(&bare) {
        bare.replace_range(from..to, " ");
    }
    if bare.trim().is_empty() {
        return rest.trim().to_owned();
    }
    bare.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// A pasted line that names nothing: a web page's skip link, a box-drawn table row,
/// a lone markup tag, or one that starts with a bare hex id.
fn noise(line: &str) -> bool {
    let l = line.trim();
    let first = l.split_whitespace().next().unwrap_or("");
    [
        not_ui!("跳至主要内容"),
        not_ui!("跳到主要内容"),
        "Skip to main content",
        "Skip to content",
    ]
    .contains(&l)
        || l.chars()
            .filter(|c| ('\u{2500}'..='\u{257f}').contains(c))
            .count()
            >= 2
        || (l.starts_with('<') && l.ends_with('>'))
        || (first.len() >= 16 && first.chars().all(|c| c.is_ascii_hexdigit()))
}
/// `https://www.github.com/a/claude-skills?x=1` reads as `github.com/claude-skills`,
/// also when words run straight into it ("报错了https://…").
fn link(word: &str) -> String {
    let Some(at) = word.find("https://").or_else(|| word.find("http://")) else {
        return word.to_owned();
    };
    let (lead, url) = word.split_at(at);
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let mut parts = rest.split('/').filter(|p| !p.is_empty());
    let Some(host) = parts.next() else {
        return word.to_owned();
    };
    let host = host.strip_prefix("www.").unwrap_or(host);
    let parts: Vec<&str> = parts.collect();
    // A trailing id names nothing: `x.com/a/status/2116…` reads as `x.com/a`. A short
    // number is kept, as an issue or pull request number: `github.com/codex#425`.
    let number = parts
        .last()
        .filter(|p| p.chars().all(|c| c.is_ascii_digit()));
    let name = parts.iter().rev().find(|p| {
        !p.chars().all(|c| c.is_ascii_digit())
            && !matches!(
                **p,
                "status"
                    | "issues"
                    | "pull"
                    | "pulls"
                    | "discussions"
                    | "commit"
                    | "post"
                    | "posts"
            )
    });
    let mut short = match name {
        Some(name) => format!("{host}/{name}"),
        None => host.to_owned(),
    };
    if let Some(n) = number.filter(|n| n.len() <= 6) {
        short.push('#');
        short.push_str(n);
    }
    format!("{lead} {short}").trim_start().to_owned()
}
/// `Here::done` when nothing confirmed has happened yet.
pub const NO_DONE: &str = not_ui!("尚无已确认的修改、提交或测试成功证据");
/// Hidden reason for a session whose working directory is temporary.
pub const TEMPORARY_DIRECTORY: &str = not_ui!("临时目录会话");
impl Content {
    /// One readable line on where the session stands, without the labels its state chip
    /// already says ("回合结束；Agent 自述：", "等待输入："): the question it waits on,
    /// the error, what it was asked while it runs, or its last reply.
    pub fn headline(&self) -> String {
        let text = match self.turn {
            Turn::Waiting if !self.waiting.is_empty() => self.waiting.as_str(),
            Turn::Error if !self.error.is_empty() => self.error.as_str(),
            Turn::Running => self.asks.last().map_or("", |q| q.text.as_str()),
            _ => self.last_reply.as_str(),
        };
        let line = plain_line(text);
        if line.is_empty() {
            plain_line(&self.here().stopped)
        } else {
            line
        }
    }
    /// `hidden_reason` for this session: one Fibo started in its own terminal was
    /// started by the user, so a temporary working directory alone does not hide it.
    /// Sub-agents, SDK and print-mode runs stay hidden wherever they run.
    /// Where the clock of the unfinished turn starts (`clock_from`: its start, moved on by
    /// the time it waited on the user): one still running, or one that stopped while its
    /// sub-agents, a monitor or a scheduled wakeup keep it open. `None` once it settled.
    pub fn running_since(&self) -> Option<u64> {
        let open = self.turn == Turn::Running
            || self.turn == Turn::Completed
                && self
                    .background
                    .is_some_and(|b| b.keeps_working() || b.wakes());
        (open && self.turn_started > 0).then_some(self.clock_from())
    }
    /// The turn ended and only a monitor or a scheduled wakeup will resume it.
    pub fn waking(&self) -> bool {
        self.turn == Turn::Completed
            && self
                .background
                .is_some_and(|b| !b.keeps_working() && b.wakes())
    }
    pub fn hidden_for(&self, session: &AgentSession) -> Option<&str> {
        if session.managed() && self.hidden_reason == TEMPORARY_DIRECTORY {
            return None;
        }
        self.hidden_reason()
    }
    pub fn hidden_reason(&self) -> Option<&str> {
        if !self.hidden_reason.is_empty() {
            Some(&self.hidden_reason)
        } else if !self.interactive {
            Some(not_ui!("缺少交互入口证据"))
        } else {
            None
        }
    }
    pub fn here(&self) -> Here {
        let ask = if self.asks.is_empty() {
            t!("历史尾段未覆盖用户原话，要求未知").into()
        } else {
            let quotes = if self.asks.len() <= 3 {
                self.asks.iter().collect::<Vec<_>>()
            } else {
                std::iter::once(&self.asks[0])
                    .chain(self.asks.iter().skip(self.asks.len() - 2))
                    .collect()
            };
            quotes
                .into_iter()
                .map(|q| short(&q.text, 240))
                .collect::<Vec<_>>()
                .join(t!("\n追加：#here"))
        };
        let ask = if !self.first_ask_known && !self.asks.is_empty() {
            t!("最初要求未覆盖；已读取追加：\n{ask}", ask)
        } else {
            ask
        };
        let facts: Vec<_> = self
            .evidence
            .iter()
            .filter(|f| f.proves())
            .rev()
            .take(4)
            .map(|f| short(&f.summary, 180))
            .collect();
        let done = if facts.is_empty() {
            NO_DONE.into()
        } else {
            facts.join("\n")
        };
        let stopped = match self.turn {
            Turn::Waiting => t!("等待输入：{text}", text = short(&self.waiting, 240)),
            Turn::Error => t!("最后回合出错：{text}", text = short(&self.error, 240)),
            Turn::Running => t!("日志最后记录：回合进行中；不代表此刻进程仍在线").into(),
            Turn::Interrupted => t!("回合已中断，尚未验收").into(),
            Turn::Completed => match self.background.and_then(|b| b.describe()) {
                Some(work) if self.waking() => t!(
                    "等待唤醒，{work}；Agent 自述：{reply}",
                    work,
                    reply = short(&self.last_reply, 220),
                ),
                Some(work) => t!(
                    "回合结束，{work}；Agent 自述：{reply}",
                    work = self.left_behind().unwrap_or(work),
                    reply = short(&self.last_reply, 220),
                ),
                None => t!(
                    "回合结束；Agent 自述：{reply}",
                    reply = short(&self.last_reply, 260)
                ),
            },
            Turn::Unknown => {
                if self.last_reply.is_empty() {
                    t!("尾段没有明确回合结束事件，当前状态未知").into()
                } else {
                    t!(
                        "最近 Agent 自述（状态未知）：{reply}",
                        reply = short(&self.last_reply, 240),
                    )
                }
            }
        };
        let next = match self.turn {
            Turn::Completed if self.background.is_some_and(|b| b.agents > 0) => {
                t!("等后台子 Agent 结束后再核对结果")
            }
            Turn::Completed if self.background.is_some_and(|b| b.jobs > 0) => {
                t!("等后台任务跑完，Agent 会接着做")
            }
            Turn::Completed if self.waking() => t!("等它被监视任务或定时唤醒，回合结束后再核对"),
            Turn::Waiting => t!("回应上面的审批或问题"),
            Turn::Error => t!("检查失败证据后决定是否继续"),
            Turn::Running => t!("等回合结束后核对结果"),
            Turn::Completed if self.completed_claim => {
                t!("按用户原话逐项核对机械证据，再决定是否验收")
            }
            _ => t!("先核对原话与日志，再决定是否继续"),
        }
        .into();
        Here {
            ask,
            done,
            stopped,
            next,
        }
    }
    /// What a running turn is doing, as a phrase to follow 正在: its latest record this
    /// turn read as words (`改 tabs.rs`, `运行 cargo build -p app`), else what it was
    /// asked (`做 修复登录`). `None` when neither says anything.
    pub fn doing(&self) -> Option<String> {
        self.doing_recorded().or_else(|| {
            let ask = plain_line(&self.asks.last()?.text);
            (!ask.is_empty()).then(|| t!("做 {ask}", ask = short(&ask, DOING_CHARS)))
        })
    }
    /// `doing` without its last resort, the ask: only what a job or a record says. A row
    /// titled by that ask shows this, so its title is not said twice in any language.
    pub fn doing_recorded(&self) -> Option<String> {
        // The turn stopped and a job it started still runs: that is what it is doing.
        if self.turn != Turn::Running {
            let jobs: Vec<&ShellTask> = self.shells.iter().filter(|t| t.job).collect();
            if let Some(first) = jobs.first() {
                let name = short(&plain_line(&first.description), DOING_CHARS);
                return Some(match (jobs.len(), name.is_empty()) {
                    (1, false) => t!("等后台任务 {name}", name),
                    (n, false) => t!("等后台任务 {name} 等 {n} 个", name, n),
                    (n, true) => t!("等后台任务 {n} 个", n),
                });
            }
        }
        // A command still running says what it is doing, unless something ended after it began.
        if self.turn == Turn::Running
            && let Some(now) = &self.running_command
            && self.evidence.last().is_none_or(|e| e.at <= now.at)
            && let Some(c) = command_gist(&now.summary)
        {
            return Some(t!("运行 {c}", c));
        }
        let this_turn = |e: &&Evidence| self.turn_started == 0 || e.at >= self.turn_started;
        self.evidence
            .iter()
            .rev()
            .filter(this_turn)
            .find_map(|e| match e.kind.as_str() {
                "file" => {
                    let path = e.summary.split_once('：').map_or(&*e.summary, |(_, p)| p);
                    let name = path.trim().rsplit('/').next().unwrap_or(path).trim();
                    (!name.is_empty()).then(|| t!("改 {name}", name))
                }
                "test" => {
                    let command = e.summary.split(['：', '（']).next().unwrap_or_default();
                    command_gist(command).map(|c| t!("跑测试 {c}", c))
                }
                "commit" => Some(t!("提交 {s}", s = short(e.summary.trim(), 12))),
                "command" => command_gist(&e.summary).map(|c| t!("运行 {c}", c)),
                _ => None,
            })
    }
}
/// How long a `doing` phrase's command or ask may run before it is cut.
pub(crate) const DOING_CHARS: usize = 40;
#[cfg(test)]
#[path = "content_tests.rs"]
mod tests;

pub fn now() -> u64 {
    crate::time::now()
}

#[cfg(test)]
#[path = "content_grouping_tests.rs"]
mod grouping_tests;
