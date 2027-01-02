//! Driving Fibo terminals from scripts and other Agents: list them, read a screen, send text, prompt an Agent and wait.
use fibo_core::delivery::{deliver, PATIENCE};
use fibo_core::i18n::{self, Lang};
use fibo_core::status::{self, Status};
use fibo_core::{model::*, protocol::*};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod backup;
mod events_text;
mod explain;
mod inspect;
mod keys;
mod list_text;
mod open;
mod open_space;
mod prompt;
mod run_agent;
mod spaces;
mod step;
mod todo;
mod todo_due;
pub(crate) use todo_due::session_reminder;
mod todo_text;
use explain::explain;
use inspect::{events, list, read};
use keys::key;
use open::{close, split};
use prompt::{prompt, send, wait_cmd};
use run_agent::run_agent;
use todo::todo;

/// One `fibo` command: the flags it takes and its lines in the usage text. The full
/// usage is put together from this table, `-h`/`--help` prints a command's own lines,
/// and a test checks that each command's lines name exactly its flags, so what is
/// documented and what is accepted cannot drift apart again. `--runtime <目录>` is
/// accepted by every command and is not listed.
pub(crate) struct Command {
    pub(crate) name: &'static str,
    /// Flags followed by a value.
    pub(crate) valued: &'static [&'static str],
    /// Flags that stand alone.
    pub(crate) switches: &'static [&'static str],
    /// The command's lines (as an i18n key): each starts `fibo <name>`, descriptions are indented.
    pub(crate) usage: &'static str,
}
impl Command {
    pub(crate) fn usage(&self) -> &'static str {
        i18n::say(self.usage)
    }
    /// Inline values leave the next argument alone. The window passes the
    /// selected host instance on the existing internal takeover switch.
    fn flag<'a>(&self, raw: &'a str) -> (&'a str, Option<&'a str>) {
        match (self.name, raw.split_once('=')) {
            ("run", Some(("worktree", name))) => ("worktree", Some(name)),
            ("serve", Some(("takeover", instance))) => ("takeover", Some(instance)),
            _ => (raw, None),
        }
    }
}
pub(crate) const COMMANDS: &[Command] = &[
    Command {
        name: "list",
        valued: &[],
        switches: &["json"],
        usage: tk!("\
fibo list [--json]                         终端列表：要你处理的排前面，状态、Agent、标签、目录、编号"),
    },
    Command {
        name: "read",
        valued: &["lines"],
        switches: &[],
        usage: tk!("\
fibo read <终端> [--lines N]               画面最后 N 行（默认 50）"),
    },
    Command {
        name: "send",
        valued: &[],
        switches: &["enter"],
        usage: tk!("\
fibo send <终端> <文字|-> [--enter]        把文字作为粘贴放进终端；- 从标准输入读（最多 64 KiB）"),
    },
    Command {
        name: "prompt",
        valued: &["timeout"],
        switches: &["wait", "force"],
        usage: tk!("\
fibo prompt <终端> <文字|-> [--wait] [--timeout 秒] [--force]
                                             给 Agent 发一条并回车；--force 可回答普通问题，不能代替审批"),
    },
    Command {
        name: "key",
        valued: &[],
        switches: &[],
        usage: tk!("\
fibo key <终端> <键…>                      依次按键：enter esc tab up down left right space backspace ctrl-c 或单个字符；
                                             答 Agent 开始前的菜单（要不要更新、信任文件夹）；不能代替审批"),
    },
    Command {
        name: "wait",
        valued: &["until", "timeout"],
        switches: &[],
        usage: tk!("\
fibo wait <终端> [--until idle|waiting|working] [--timeout 秒]
                                             等 Agent 进入某个状态（默认 idle：这一轮做完）"),
    },
    Command {
        name: "explain",
        valued: &["file", "agent"],
        switches: &["json"],
        usage: tk!("\
fibo explain --file <画面.txt> --agent <claude|codex> [--json]
fibo explain <终端> [--json]               画面规则怎么读这块屏：状态、命中的规则、规则版本和来源、看到的行；
                                             还有每个后台 shell 算任务还是服务、依据哪条"),
    },
    Command {
        name: "events",
        valued: &[],
        switches: &["json"],
        usage: tk!("\
fibo events [--json]                       先列出现在的状态，再每有变化输出一行，直到 Ctrl-C：
                                             started / waiting / error / done、approval / approval_gone、
                                             answerable（问题或计划的选项已读好，可以回答了）、
                                             terminal_started / terminal_exited、command_done / command_failed；
                                             lagged 表示跟不上丢了事件，应重新开一次取现状"),
    },
    Command {
        name: "split",
        valued: &["size", "cwd"],
        switches: &["down", "tab", "here", "json"],
        usage: tk!("\
fibo split <终端> [--down] [--size 0.5] [--tab|--here] [--cwd 目录] [--json] [-- 命令…]
                                             在这个终端右边（--down 下面）开一块新分屏，打印新终端编号；
                                             标签已有 4 块或切开太窄时开到「旁屏」标签（--here 改为拒绝，
                                             --tab 直接开到旁屏）；给了命令就在新 shell 里跑，跑完留在 shell"),
    },
    Command {
        name: "run",
        valued: &["cwd", "from", "space", "timeout"],
        switches: &["split", "no-report", "json", "worktree"],
        usage: tk!("\
fibo run <agent> <任务|-> [--split | --space <空间>] [--cwd 目录] [--worktree[=名字]] [--no-report] [--from <终端>] [--timeout 秒] [--json]
                                             派一个 Agent 去做事：开在旁屏标签（--split 开在旁边，--space 开成那个
                                             空间的新标签，目录默认是那个空间的），等它出现输入框再交任务；
                                             自动汇报设置成功后，Fibo 会在父会话空闲时尝试送回结果；
                                             --json 中 report_to 为 null 时不会自动汇报，用 fibo read <子终端编号> 查看；
                                             不在 Fibo 终端里时用 --from 说开在谁旁边、汇报给谁；
                                             --worktree 在新的 Git worktree 里启动，省略名字时取任务第一句"),
    },
    Command {
        name: "close",
        valued: &[],
        switches: &["done"],
        usage: tk!("\
fibo close <终端> [--done]                 关掉这块分屏并结束里面的程序；--done 先把它的会话标成做完了"),
    },
    Command {
        name: "todo",
        valued: &["task", "said", "space", "done-when", "due"],
        switches: &["all", "work", "json", "done"],
        usage: tk!("\
fibo todo list [--all] [--json]            没做完的待办，到期的排最前；--all 连已收尾的
fibo todo show [--task <待办>] [--json]      看一条：用户写的、验收标准、进展
fibo todo add <标题|-> [--said <原话>] [--done-when <标准>] [--due <日期>] [--space <空间>] [--work] [--json]
                                           记一件事，默认只记下来自哪个会话；--done-when 写什么算做完；--due 哪天再看（2026-12-30 或 12-30）；--work 表示这个会话就在做它
fibo todo note [<文字|->] [--task <待办>] [--due <日期>|none] [--done]
                                           写进展：做了什么、剩什么、要用户定什么；--due 改到期日，none 清掉，只改日期时不写文字，不留进展；--done 表示已完成，文字写证据，等用户确认"),
    },
    Command {
        name: "spaces",
        valued: &[],
        switches: &["json"],
        usage: spaces::USAGE,
    },
    Command {
        name: "step",
        valued: &[
            "task", "session", "after", "wait", "ask", "way", "done", "left",
        ],
        switches: &["open", "json"],
        usage: step::USAGE,
    },
    Command {
        name: "remote",
        valued: &[
            "relay",
            "relay-key",
            "also",
            "also-key",
            "name",
            "role",
            "revoke",
            "device",
            "kick",
            "machine-name",
            "join",
            "machine",
            "listen",
            "expect-machine-id",
            "prefer-relay",
        ],
        switches: &[
            "stdio", "pair", "new-code", "devices", "enable", "disable", "status", "report", "json",
            "computer", "dial", "about",
        ],
        usage: tk!("\
fibo remote --stdio [--role view|answer|full]     给另一台机器或手机 App 用：一行一个 JSON 请求和回复（看画面、打字、按键、
                                             答审批、事件），经 ssh 连过来：ssh 主机 fibo remote --stdio
fibo remote --relay <中继地址> [--relay-key <密钥>] [--report]
                                             连上中继并一直挂着，配对过的手机在哪都能连过来；内容端到端加密，
                                             中继看不到。中继要密钥时也可以设 FIBO_RELAY_KEY（旧名 MOORING_RELAY_KEY 也认）；
                                             --report 把连接状态报给后台（后台自己启动它时用）
fibo remote pair --relay <中继地址> [--name 名字] [--role view|answer|full] [--new-code]
                                             配对一台新手机，打印它的二维码和链接；权限分只看 / 能答审批 / 完全控制（默认）。
                                             加 --new-code 换掉机器码，已配对的手机全部失效
fibo remote pair --relay <中继地址> --computer --name <那台电脑的名字>
                                             配对另一台电脑：它的窗口经中继连到这台，等于完全控制这台（和 ssh 进来一样）；
                                             打印的链接在那台电脑上用 fibo remote join 加进去。只是那台能看这台；
                                             要这台也看那台，在那台上再 pair --computer、在这台上 join
fibo remote join - [--name <这台在那边叫什么>]
                                             把经中继配对的电脑加进这台窗口的电脑列表，不用 ssh；配对链接从标准输入读，
                                             不进命令历史。旧写法 fibo remote join <配对链接> 照样能用
fibo remote dial --machine <名字> (--listen <socket> [--expect-machine-id <机器 ID>] [--prefer-relay <端点标识>] | --about)
                                             窗口自己用：把那台电脑的后台经中继接到本地 socket，或打印那台的信息
fibo remote enable --relay <中继地址> [--relay-key <密钥>] [--also <另一台中继> [--also-key <密钥>]]
                                             让后台一直挂在中继上（重启后也会自动连回去）；配对保留。
                                             --also 让它同时挂在另一台中继上，手机走先连通的那台；--also \"\" 去掉
fibo remote disable                        断开中继，重启后也不再连；配对保留
fibo remote status [--json]                中继连接状态、配对的手机、现在谁在线、在看哪个终端
fibo remote kick <设备>                    立刻断开这台手机正连着的会话，配对保留
fibo remote devices                        列出配对过的手机、权限和最近连接时间；操作记在运行目录的 remote-log.jsonl
fibo remote device <设备> --role <view|answer|full>
                                             改一台手机的权限；它正连着的会话一秒内断开，重连后按新权限
fibo remote revoke <设备编号或名字>        取消一台手机的配对，它正连着的会话一秒内断开
fibo remote machine-name <名字>            手机上这台电脑叫什么；给空字符串换回系统主机名，手机重连后显示新名字
                                             旧写法 --pair --status --devices --device --kick --revoke --enable --disable
                                             --machine-name --join --dial 照样能用"),
    },
    Command {
        name: "themes",
        valued: &[],
        switches: &[],
        usage: crate::themes_cmd::USAGE,
    },
    Command {
        name: "plugins",
        valued: &["dir", "event", "cwd", "key", "name"],
        switches: &["json", "remote", "check", "yes", "send", "force"],
        usage: crate::plugins_cmd::COMMAND_USAGE,
    },
    Command {
        name: "setup",
        valued: &[],
        switches: &[],
        usage: tk!("\
fibo setup [status]                        打包的 App 在外面放了什么：PATH 上的 fibo 链接、写给 Codex 的 skill
fibo setup remove                          拿掉这些，以后启动也不再放；删掉 App 之前跑一次，不会留下指向空处的链接
fibo setup install                         放回来，以后每次启动照常检查"),
    },
    Command {
        name: "backup",
        valued: &[],
        switches: &[],
        usage: tk!("\
fibo backup                                列出备份：空间、待办、标签、结果和名字，每天一份，换新版本之前一份
fibo backup restore <名字>                 用这份备份换掉打不开的库：先退出后台；原来的库改名留着，备份之后的改动不在里面"),
    },
    Command {
        name: "hooks",
        valued: &["agent"],
        switches: &["json", "outdated-only"],
        usage: tk!("\
fibo hooks install|uninstall [--agent <cli>]
                                             把 Fibo 的 hook 写进（或移出）Agent CLI 自己的设置；不写 --agent 就是全部
fibo hooks status [--agent <cli>] [--json] [--outdated-only]
                                             各 CLI 的 hook 装了没有、和现在 install 会写的差在哪"),
    },
    Command {
        name: "hook",
        valued: &["agent"],
        switches: &[],
        usage: tk!("\
fibo hook --agent <claude|codex|grok>      Agent CLI 的 hook 调用的入口：从标准输入读一条 hook JSON（最多 1 MiB）
                                             报给后台；不在 Fibo 终端里什么都不做。不用手动跑"),
    },
    Command {
        name: "serve",
        valued: &["recent-days"],
        switches: &["takeover"],
        usage: tk!("\
fibo serve --runtime <目录> [--takeover] [--recent-days N]
                                             启动后台（App 自己会启动，不用手动跑）；--takeover 从正在跑的后台
                                             接过全部终端，--recent-days 只读最近 N 天的会话（默认 7）"),
    },
    Command {
        name: "socket",
        valued: &[],
        switches: &[],
        usage: tk!("\
fibo socket                                打印后台的 socket 路径；另一台电脑的窗口经 ssh 连这台时用"),
    },
    Command {
        name: "scan",
        valued: &[],
        switches: &[],
        usage: tk!("\
fibo scan --runtime <目录>                 让后台重新扫一遍 Agent 会话，打印会话数和终端数"),
    },
    Command {
        name: "--skill",
        valued: &[],
        switches: &[],
        usage: tk!("\
fibo --skill                               给 Coding Agent 看的用法说明（Markdown）
fibo --skill plugins                       给 Coding Agent 看的写插件、改外观说明（Markdown）
fibo --skill manager                       给派活、盯进度的那个会话看：怎样把任务记进来（Markdown）
fibo --skill session                       Fibo 在会话开始时告诉 Agent 的话"),
    },
    Command {
        name: "--version",
        valued: &[],
        switches: &[],
        usage: tk!("\
fibo --version                             打印版本和协议版本"),
    },
];
const FOOTER: &str = tk!("\
<终端> 可以是编号的前几位或标签名；全部命令都接受 --runtime <目录>；-h / --help 只打印用法、什么都不做。
Agent 藏在包装器（沙盒、虚拟机、nono 等）后面认不出时，启动前设 FIBO_AGENT=<claude|codex|…>（旧名 MOORING_AGENT 也认）。");
/// What the app and the Agents' hooks run themselves: left out of `fibo --help` so the
/// commands a person or an Agent types are not lost among them; `--help --all` has them.
pub(crate) const INTERNAL: &[&str] = &["serve", "hook", "scan", "socket"];
const MORE: &str = tk!("App 和 hook 自己用的命令（serve、hook、scan、socket）：fibo --help --all");
/// One line per command for `fibo --help`; `fibo <命令> --help` and `--help --all` have the rest.
const SUMMARIES: &[(&str, &str)] = &[
    ("list", tk!("终端列表：状态、Agent、标签、目录")),
    ("read", tk!("看一个终端画面的最后几行")),
    ("send", tk!("把文字粘贴进一个终端")),
    ("prompt", tk!("给终端里的 Agent 发一句并回车，可以等它答完")),
    ("key", tk!("在一个终端里按键：回车、Esc、方向键")),
    ("wait", tk!("等 Agent 做完这一轮，或进入别的状态")),
    ("explain", tk!("Fibo 怎么读一块屏：状态、命中的规则")),
    ("events", tk!("状态变化一条一行，直到 Ctrl-C")),
    ("split", tk!("在一个终端旁边开新分屏")),
    ("run", tk!("派另一个 Agent 去做一件事，可自动汇报结果")),
    ("close", tk!("关掉一块分屏")),
    ("spaces", tk!("有哪些空间，各自的目录")),
    ("todo", tk!("待办：看、记一件事、写进展")),
    ("step", tk!("把一件待办分成几步，记下谁在做、谁等谁")),
    ("remote", tk!("手机和别的电脑：配对、状态、断开")),
    ("themes", tk!("主题：列出、检查")),
    ("plugins", tk!("插件：检查、安装、卸载、试跑")),
    (
        "setup",
        tk!("PATH 上的 fibo 链接和写给 CLI 的 skill：看、拿掉、放回来"),
    ),
    ("backup", tk!("空间、待办、标签的备份：列出、换回来")),
    ("hooks", tk!("Agent CLI 里 Fibo 的 hook：装、卸、看状态")),
    ("--skill", tk!("写给 Agent 看的用法说明")),
    ("--version", tk!("版本和协议版本")),
];
const DETAIL: &str = tk!("每个命令的完整用法：fibo <命令> --help；全部展开：fibo --help --all");
/// A command's line in the overview.
pub(crate) fn summary(name: &str) -> Option<&'static str> {
    SUMMARIES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, s)| i18n::say(s))
}
/// The commands people and Agents type, one line each, then what holds for all of them.
pub(crate) fn usage() -> String {
    let mut text: String = COMMANDS
        .iter()
        .filter_map(|cmd| {
            let name = cmd.name;
            let shown = format!("fibo {name}");
            summary(name).map(|s| format!("{shown:<18} {s}\n"))
        })
        .collect();
    text.push('\n');
    text.push_str(i18n::say(DETAIL));
    text.push('\n');
    text.push_str(i18n::say(FOOTER));
    text.push('\n');
    text.push_str(i18n::say(MORE));
    text
}
/// Every command, the internal ones too.
pub(crate) fn usage_all() -> String {
    usage_of(|_| true)
}
fn usage_of(shown: impl Fn(&Command) -> bool) -> String {
    let mut text: String = COMMANDS
        .iter()
        .filter(|c| shown(c))
        .map(|c| format!("{}\n", c.usage()))
        .collect();
    text.push_str(i18n::say(FOOTER));
    text
}
/// The command a mistyped name most likely meant: one that starts with it, or one at most
/// two edits away (`hook` for `hooks` is a real command, so it is never a typo).
pub(crate) fn suggest(name: &str) -> Option<&'static str> {
    let name = name.trim_start_matches('-');
    COMMANDS
        .iter()
        .map(|cmd| cmd.name)
        .filter(|c| !INTERNAL.contains(c))
        .map(|c| {
            let d = if c.starts_with(name) && name.len() >= 2 {
                0
            } else {
                edits(name, c.trim_start_matches('-'))
            };
            (d, c)
        })
        .filter(|(d, _)| *d <= 2)
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c)
}
fn edits(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(here + 1);
            prev = here;
        }
    }
    row[b.len()]
}
/// `fibo remote status` for `fibo remote --status`: the words a command also takes as
/// its first argument without the dashes, so subcommands read like `todo` and `hooks`.
pub(crate) fn verbs(cmd: &Command) -> &'static [&'static str] {
    match cmd.name {
        "remote" => &[
            "pair",
            "status",
            "devices",
            "device",
            "kick",
            "revoke",
            "enable",
            "disable",
            "machine-name",
            "join",
            "dial",
        ],
        _ => &[],
    }
}
/// The arguments with a leading verb turned back into the flag the command reads.
pub(crate) fn verb_to_flag(cmd: &Command, mut args: Vec<String>) -> Vec<String> {
    if let Some(first) = args.first_mut() {
        if verbs(cmd).contains(&first.as_str()) {
            *first = format!("--{first}");
        }
    }
    args
}
pub(crate) fn command(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name == name)
}
fn help_flag(arg: &str) -> bool {
    arg == "-h" || arg == "--help"
}
/// Checks `args` against what `cmd` takes, before anything acts: `Ok(true)` when they
/// ask for help (`-h`/`--help` anywhere before a bare `--`), an error naming the flag
/// and showing the command's usage for an unknown flag or a missing value.
pub(crate) fn check(cmd: &Command, args: &[String]) -> io::Result<bool> {
    let mut args = args.iter();
    let mut wrong = None;
    while let Some(arg) = args.next() {
        if arg == "--" {
            break;
        }
        if help_flag(arg) {
            return Ok(true);
        }
        let Some(name) = arg.strip_prefix("--") else {
            continue;
        };
        let (name, _) = cmd.flag(name);
        if name == "runtime" || cmd.valued.contains(&name) {
            match args.next() {
                Some(v) if help_flag(v) => return Ok(true),
                Some(_) => (),
                None => {
                    wrong.get_or_insert_with(|| t!("--{name} 需要一个值", name));
                }
            }
        } else if !cmd.switches.contains(&name) {
            wrong.get_or_insert_with(|| {
                t!("fibo {cmd} 没有 --{name} 这个选项", cmd = cmd.name, name)
            });
        }
    }
    match wrong {
        Some(e) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            t!("{e}\n用法：\n{usage}", e, usage = cmd.usage()),
        )),
        None => Ok(false),
    }
}
/// `fibo --skill`: how a coding Agent drives these commands, and when it must not.
pub const SKILL: &str = include_str!("skill.md");
pub const SKILL_EN: &str = include_str!("skill_en.md");
/// `fibo --skill plugins`: how a coding Agent changes Fibo with plugins.
pub const PLUGINS_SKILL: &str = include_str!("plugins.md");
pub const PLUGINS_SKILL_EN: &str = include_str!("plugins_en.md");
/// What every conversation in a Fibo terminal is told when it starts. It costs every
/// conversation these words, so it only says when to write something down.
pub const SESSION_SKILL: &str = "你在 Fibo 终端里。用户说「记一下」，或有这次不处理但之后要跟进的事时：先 fibo todo list 查重，有就 fibo todo note --task <待办> 写进展，没有就 fibo todo add \"标题\" --said \"用户原话\"。当场问完答完的事、决定不做的事不记；记下后当场就做的加 --work，要等到某天才做的加 --due 2026-12-30。完成后用 fibo todo note --done --task <待办> \"证据\"，由用户确认，你不能标完成。\n";
pub const SESSION_SKILL_EN: &str = "You are in a Fibo terminal. When the user says 'note this down' or out-of-scope follow-up work surfaces: run fibo todo list first to check for duplicates; if tracked, run fibo todo note --task <todo> with progress, else run fibo todo add \"title\" --said \"user's words\". Skip questions answered on the spot and decisions not to act; pass --work if you start on it now, and --due 2026-12-30 if it waits for a day. When it is done, run fibo todo note --done --task <todo> \"evidence\" for the user to confirm — you cannot mark todos done.\n";

pub fn skill() -> &'static str {
    match i18n::lang() {
        Lang::Zh => SKILL,
        Lang::En => SKILL_EN,
    }
}
pub fn plugins_skill() -> &'static str {
    match i18n::lang() {
        Lang::Zh => PLUGINS_SKILL,
        Lang::En => PLUGINS_SKILL_EN,
    }
}
pub fn session_skill() -> &'static str {
    match i18n::lang() {
        Lang::Zh => SESSION_SKILL,
        Lang::En => SESSION_SKILL_EN,
    }
}

/// What the Agent in a terminal is doing, read like the workbench's pane states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Working,
    Waiting,
    Idle,
    /// No Agent conversation is current in this terminal: a shell or another program.
    None,
}
impl Phase {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Idle => "idle",
            Self::None => "-",
        }
    }
}
/// Read from `status::of`, the one place a session's state is decided, so `list`,
/// `wait` and the phone never disagree with the window.
pub fn phase(w: &Workspace, terminal: &str) -> Phase {
    match status(w, terminal).map(Status::phase) {
        None => Phase::None,
        Some(status::Phase::Working) => Phase::Working,
        Some(status::Phase::Waiting) => Phase::Waiting,
        Some(status::Phase::Idle) => Phase::Idle,
    }
}
/// The state of the conversation current in a terminal, as the window shows it.
pub fn status(w: &Workspace, terminal: &str) -> Option<Status> {
    w.current_agent(terminal)
        .map(|s| status::of(w, s, fibo_core::content::now()))
}
/// The registry key in lower case, the way the CLI is usually typed.
pub(crate) fn agent_label(agent: fibo_core::agent::Agent) -> String {
    agent.key().to_lowercase()
}
pub(crate) fn tab_title(w: &Workspace, terminal: &str) -> String {
    w.terminal_tab_title(terminal)
}
/// A full id, a unique id prefix, or a unique tab title, among running terminals.
pub fn resolve(w: &Workspace, needle: &str) -> io::Result<String> {
    let running: Vec<&Terminal> = w
        .terminals
        .iter()
        .filter(|t| t.state == ProcessState::Running)
        .collect();
    if let Some(t) = running.iter().find(|t| t.id == needle) {
        return Ok(t.id.clone());
    }
    let by_prefix: Vec<_> = running
        .iter()
        .filter(|t| t.id.starts_with(needle))
        .collect();
    let found: Vec<_> = if by_prefix.is_empty() {
        running
            .iter()
            .filter(|t| tab_title(w, &t.id) == needle)
            .collect()
    } else {
        by_prefix
    };
    match found.as_slice() {
        [one] => Ok(one.id.clone()),
        [] if w.terminals.iter().any(|t| {
            t.state != ProcessState::Running
                && (t.id.starts_with(needle) || tab_title(w, &t.id) == needle)
        }) =>
        {
            Err(io::Error::other(t!(
                "终端 {needle} 已经结束了；fibo list 看还开着的终端",
                needle
            )))
        }
        [] => Err(io::Error::other(t!(
            "没有正在运行的终端匹配 {needle}；fibo list 看有哪些终端",
            needle
        ))),
        many => Err(io::Error::other(t!(
            "{needle} 匹配到 {n} 个终端，请写更长的编号",
            needle,
            n = many.len()
        ))),
    }
}

pub(crate) struct Args {
    pub(crate) socket: PathBuf,
    positional: Vec<String>,
    flags: Vec<(String, Option<String>)>,
    /// Everything after a bare `--`, untouched: a command and its own flags.
    rest: Vec<String>,
    /// The command's own usage lines (as an i18n key), for errors about its arguments.
    usage: &'static str,
}
impl Args {
    pub(crate) fn usage(&self) -> &'static str {
        i18n::say(self.usage)
    }
    /// Rejects a flag `cmd` does not take before anything acts; help is answered by the
    /// caller (`main`) before this runs.
    pub(crate) fn parse(args: impl Iterator<Item = String>, cmd: &Command) -> io::Result<Self> {
        let args: Vec<String> = args.collect();
        if check(cmd, &args)? {
            return Err(io::Error::other(t!("用法：\n{usage}", usage = cmd.usage())));
        }
        let valued = cmd.valued;
        let mut runtime = std::env::var_os("MOORING_RUNTIME").map(PathBuf::from);
        let mut positional = vec![];
        let mut flags = vec![];
        let mut rest = vec![];
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == "--" {
                rest.extend(args.by_ref());
            } else if arg == "--runtime" {
                runtime = Some(
                    args.next()
                        .ok_or_else(|| io::Error::other(t!("--runtime 需要目录")))?
                        .into(),
                );
            } else if let Some(name) = arg.strip_prefix("--") {
                let (name, attached) = cmd.flag(name);
                let value = if valued.contains(&name) {
                    Some(
                        args.next()
                            .ok_or_else(|| io::Error::other(t!("--{name} 需要一个值", name)))?,
                    )
                } else {
                    attached.map(str::to_owned)
                };
                flags.push((name.to_owned(), value));
            } else {
                positional.push(arg);
            }
        }
        let runtime = match runtime {
            Some(r) => r,
            None => app_runtime()?,
        };
        Ok(Self {
            socket: runtime.join("workbench.sock"),
            positional,
            flags,
            rest,
            usage: cmd.usage,
        })
    }
    pub(crate) fn has(&self, name: &str) -> bool {
        self.flags.iter().any(|(n, _)| n == name)
    }
    pub(crate) fn value(&self, name: &str) -> Option<&str> {
        self.flags
            .iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, v)| v.as_deref())
    }
    /// Every value of a flag written more than once, in order.
    pub(crate) fn values(&self, name: &str) -> Vec<String> {
        (self.flags.iter())
            .filter(|(n, _)| n == name)
            .filter_map(|(_, v)| v.clone())
            .collect()
    }
    fn number(&self, name: &str, default: u64) -> io::Result<u64> {
        self.value(name)
            .map(|v| {
                v.parse()
                    .map_err(|_| io::Error::other(t!("--{name} 需要数字", name)))
            })
            .unwrap_or(Ok(default))
    }
    pub(crate) fn has_arg(&self, i: usize) -> bool {
        self.positional.get(i).is_some()
    }
    fn arg(&self, i: usize, what: &str) -> io::Result<&str> {
        self.positional.get(i).map(String::as_str).ok_or_else(|| {
            io::Error::other(t!(
                "缺少{what}\n用法：\n{usage}",
                what,
                usage = self.usage()
            ))
        })
    }
    /// `-` reads the text from standard input, so long prompts need no shell quoting.
    fn text(&self, i: usize) -> io::Result<String> {
        let text = self.arg(i, t!("文字"))?;
        if text != "-" {
            return Ok(self.positional[i..].join(" "));
        }
        read_limited(io::stdin(), STDIN_LIMIT).map(|s| s.trim_end_matches('\n').to_owned())
    }
}
/// Where the app keeps its host, so a script needs no flag next to it. An install from
/// before the rename keeps serving the old directory.
pub(crate) fn app_runtime() -> io::Result<PathBuf> {
    Ok(fibo_core::legacy::runtime_dir(
        &fibo_platform::dirs::home().ok_or_else(|| io::Error::other("HOME unavailable"))?,
    ))
}
/// The most `-` reads from standard input; more is an error, never a silent cut.
const STDIN_LIMIT: usize = 64 * 1024;
fn read_limited(input: impl Read, limit: usize) -> io::Result<String> {
    let mut bytes = Vec::new();
    input.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::other(t!(
            "标准输入超过 {kb} KiB，没有发送；拆成几段再发",
            kb = limit / 1024
        )));
    }
    String::from_utf8(bytes).map_err(|_| io::Error::other(t!("标准输入不是 UTF-8 文字")))
}
fn workspace(socket: &Path) -> io::Result<Workspace> {
    match rpc(socket, &Request::Workspace)? {
        Reply::Workspace(w) => Ok(w),
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}
fn expect_ok(reply: Reply) -> io::Result<()> {
    match reply {
        Reply::Ok => Ok(()),
        other => Err(io::Error::other(format!("unexpected reply: {other:?}"))),
    }
}

/// The commands this module carries out; `main` sends each of them here.
pub(crate) const DRIVES: &[&str] = &[
    "list", "read", "send", "prompt", "key", "wait", "explain", "events", "split", "run", "close",
    "spaces", "todo", "step", "backup",
];
pub fn run(cmd: &Command, args: impl Iterator<Item = String>) -> io::Result<()> {
    let a = Args::parse(args, cmd)?;
    match cmd.name {
        "list" => list(a),
        "read" => read(a),
        "send" => send(a),
        "prompt" => prompt(a),
        "key" => key(a),
        "wait" => wait_cmd(a),
        "explain" => explain(a),
        "events" => events(a),
        "split" => split(a),
        "run" => run_agent(a),
        "close" => close(a),
        "spaces" => spaces::spaces(a),
        "todo" => todo(a),
        "step" => step::step(a),
        "backup" => backup::backup(a),
        _ => Err(io::Error::other(usage())),
    }
}

#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;
