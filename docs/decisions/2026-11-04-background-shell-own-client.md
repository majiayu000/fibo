---
status: accepted
date: 2026-11-04
decision-makers: majiayu000
---

# 后台 shell：脚本自己连的端口不算服务，规则和真实案例记在这一处

## Context and Problem Statement

用户的原则是：**脚本在运行就算「在跑」，只有不会自己结束的东西才不算。** Claude 只告诉 Mooring 后台还有几个 shell，不说它会不会结束，所以 Mooring 只能看进程去猜。[按监听端口分任务和服务](2026-11-03-split-background-shells-by-listening-port.md)用「有没有固定端口」猜，这是间接线索。

2026-11-04 的 Crouton 测试会话判错了：`run2.sh` 先起两个中转（`opencode_relay.mjs`，监听 8898、8897），再让 Python 通过它们发请求，跑完一起退出。它有固定端口，于是被当成服务，显示「等后台」，排进了「要你处理」。这是同一类问题第二次出现，上一次是渲染脚本的临时端口（1ab8b0f）。

## Decision

下面的规则按顺序判断，第一条符合的算数。「任务」显示「在跑」；「服务」显示「等后台」，归在「要你处理」。

| # | 看到什么 | 算 | 为什么 |
|---|---|---|---|
| 0 | 宿主重启后 2 分钟内，存储里列着但还没看过；日志里也查不到时不算 | 任务 | 判定要等识别 Agent 和读日志；误报在跑几十秒，好过误叫你来处理。有上限，认不出 Agent 也不会一直转 |
| 1 | 已跑满 2 小时 | 服务 | 兜底：任何猜错的情况都不会永远转圈 |
| 2 | 同一棵进程树里，另一个进程连着树内监听的固定端口；看到一次就记住，只要树里还有不监听端口的末端进程 | 任务 | 服务是脚本的零件。连接时有时无，所以要记住；干活的进程都没了，就只剩服务 |
| 3 | 监听固定端口（< 49152），连续两次看到才换边 | 服务 | 它在等外面的人来访问 |
| 4 | 只有临时端口（≥ 49152），或没有端口 | 任务 | 临时端口是工具给自己用的，不是开给人访问的 |
| 5 | Claude 列着它，但在子进程里从没找到过：不超过 2 小时 | 任务 | 用户定（2026-11-06）：Claude 说还没结束，证据偏向在跑；认不出的服务最多多转 2 小时 |
| 6 | 同上，已满 2 小时（约 1440 次查看，宿主重启重新计） | 服务 | 同第 1 条的兜底 |
| 7 | 找到过，后来消失，连续两次 | 服务 | 它结束了，等 Agent 醒来 |

Claude 没列出来、认不出 Agent 进程、或日志里查不到这条命令的 shell 没人看过，走第 0 条，过了宽限期不算任务。

`mooring explain <终端>` 列出每个 shell 算任务还是服务、依据哪条；找不到进程时 `host.log` 记一行（只写 ID，不写命令）。

### 怎么找到进程

判定之前先要认出进程，这一步在 `shell_match.rs`，案例对应测试 `finding_cases`。比较时不看引号和反斜杠，Claude Code 的转义写法是它自己的事。

| 命令写法（Claude Code 2.1.319 真实留下的进程） | 进程上看到什么 | 怎么认 |
|---|---|---|
| 普通、管道、多行、heredoc、带变量 | `zsh -c … eval '<命令>' …` | 比前 60 个字符 |
| 单引号 | `eval` 里写成 `'"'"'`（旧版 `'\''`） | 同上，不看引号 |
| `exec foo`、`cd x && exec foo > log` | 只剩 `foo` | 取 `exec` 后面到重定向或分隔符之前 |
| `exec python3 -m …` | 程序名被改写，参数不变 | 只比参数 |
| `exec ./x.sh` | `/bin/sh ./x.sh` | 去掉解释器再比 |

认不出的已知写法：`exec npm run dev`（进程上是 `node /路径/npm run dev`）、`exec ~/x`（路径被展开）、`exec "$@"`。它们落到第 5 条。

命令只在内存里，不写进存储（命令行可能含密钥）。宿主重启后，存储里还列着 shell 的活会话从它自己的 Claude 日志找回命令（`shell_log::commands_in_session`），每个会话只读一次；日志是 Claude 已经写下的，这里不新增存储。子 Agent 起的 shell 和 Monitor 跟主会话一起列出来，命令却只在 `<会话>/subagents/` 下它自己的日志里（工作流的子 Agent 还要再深几层），所以主日志缺的再去那里找。

不做：不按命令文字猜（名字叫 relay 的既可能是常驻服务，也可能是脚本的零件）。

### Codex

Codex 的 hook 不报后台 shell，它上报的 `working` 也不分任务和服务，而且宿主一重启就丢。普通启动的 Codex，命令跑在共享守护进程下面，进程上没有会话标记（真实 0.167 实测）。所以分三步：

1. 屏幕底部写着 `background terminal … /stop to close`、没有 `esc to interrupt`，日志说这一轮结束了：算它留下了后台命令。新宿主启动时把每块屏幕读一遍，否则安静的屏幕不会再被读。
2. 这时才去看叫 `codex` 的进程（窗格里的和守护进程）的子进程：stdin 是管道或 socket 的是 MCP 这类助手，跳过；日志里写过这条命令的算这个会话的。程序可能改写自己的名字，所以只比参数。
3. 对上的命令走上面的第 1–4 条。日志已写明回合结束，但命令对不上时，显示「等你验收」并提示仍有后台进程。后续探测对上命令时再按进程判定。

这是读日志文字来认归属，不是用文字判断任务还是服务，后者仍然只看端口。

哪个 CLI 走哪条路只由 `Adapter::background_commands` 决定（`Hooks` 或 `Screen`），宿主里不写具体 CLI 的名字。再来一个只有屏幕能说明的 CLI，实现这一个方法就够。

## 踩过的真实案例

以后再判错，就在这张表和 `background_shells.rs` 的 `known_cases` 各加一行，再改规则。规则改动不能让任何一行变红。

| 日期 | 情况 | 应该显示 | 靠哪条 | 来源 |
|---|---|---|---|---|
| 11-03 | 测试、构建、CI 轮询（Pulse 那类） | 在跑 | 4 | 3fb2791 |
| 11-03 | 开着的 `http.server`，或单独常驻的 relay | 等后台 | 3 | 3fb2791 |
| 11-03 | 测试里临时起一下服务 | 在跑 | 3 要连看两次 | 3fb2791 |
| 11-04 | 渲染脚本 `render.mjs` 给无头 Chrome 开临时端口 | 在跑 | 4 | 1ab8b0f |
| 11-04 | Crouton 脚本自带固定端口的中转和客户端 | 在跑 | 2 | 本次 |
| 11-04 | 同一脚本，第一次看时客户端还没连上 | 先短暂等后台，连上后在跑 | 2 | 本次 |
| 11-04 | Crouton 的 `run5.sh`：客户端跑完，`wait` 卡在中转上，脚本退不出 | 等后台 | 2 不再成立，落到 3 | 本次 |
| 11-05 | 轮询 CI 的循环，宿主中途重启（换 App）：内存里的命令丢了，下一个 Stop 又要等它跑完 | 在跑 | 重启后从 Claude 日志找回命令，再走 4 | 本次 |
| 11-05 | 宿主刚重启、这个 shell 还没判定（实测约 50 秒）：不再先显示等后台 | 在跑 | 第 0 条 | 本次 |
| 11-06 | 只跑 `claude`（命令行没有会话 ID）、等着后台 shell 时换 App：没有 hook 来，新宿主找不到进程，shell 没人看，宽限期一过就掉进等后台 | 在跑 | 启动时按 pid 从 `claude agents --json` 找回进程，再走 4 | 本次 |
| 11-06 | Codex 后台 `sleep`，中途换 App：上报丢了，屏幕还写着后台终端 | 在跑 | 屏幕，新宿主启动时读一遍 | 本次 |
| 11-06 | 命令开头 60 个字符里有单引号的 CI 轮询（`perl -e 'alarm 2400; …'`）：Claude Code 2.1.319 把引号写成 `'"'"'`，宿主只认 `'\''`，找不到进程，显示等后台 | 在跑 | 比较命令时不看引号写法（`shell_match.rs`），再走 4 | 070ce0e |
| 11-06 | `exec` 开头的命令：shell 被替换，进程上没有原命令 | 任务看 4，服务看 3 | 按 `exec` 的目标认 | 本次 |
| 11-06 | Claude 列着、但认不出进程的 shell | 在跑，最多 2 小时 | 第 5、6 条 | 本次 |
| 11-06 | Codex 开着 `http.server`（在守护进程下，`python3` 改写了自己的名字） | 等后台 | 对上进程后走 3 | 本次 |
| 11-20 | 复现用例：Codex 已答完，预览服务还开着，底栏显示有后台终端，日志缺少能和进程对上的命令 | 等你验收，保留后台进程提示 | Codex 第 3 条，接管后同样判定 | `an_unmatched_codex_preview_does_not_keep_the_turn_running` |
| 12-12 | Codex 给出了本机预览链接，独立进程仍监听链接里的系统分配端口 | 等你验收，列出端口 | 第 4 条的例外，见下文 | #828 |
| 12-12 | 多个 Codex 会话的命令开头相同，进程带有其他对话的标识 | 排除别的对话的命令 | Codex 第 2 条补充 | `codex_background_commands_stay_with_their_thread` |
| 11-07 | 子 Agent 起的后台 Bash 和 Monitor（litellm 测试队列），中途换 App：主日志没有这两条，宿主连进程都没看就算不是任务 | 在跑 | 从子 Agent 日志找回命令，再走 4 | 本次 |
| — | `tail -f`、不监听的监视程序 | 2 小时前在跑，之后等后台 | 4、1 | 3fb2791 |

## Consequences

* Good, because 判断更接近真正的问题（它会不会自己结束），也不用猜命令文字。
* Good, because 每次判错都留下一个案例和测试，规则只会越积越准。
* Bad, because 客户端连上之前可能显示几秒「等后台」。
* Bad, because 开着的真服务在宿主重启后，判定完之前会短暂显示「在跑」。
* Bad, because 脚本卡在 `wait` 又留着别的不监听端口的末端进程时，仍显示「在跑」，最多到 2 小时。
* Bad, because 两个 Codex 会话的日志都写过同一条命令时，这个进程会同时算给两边。
* Bad, because Codex 改了底部那行字就退回只靠它上报的状态，服务又算在跑，换 App 又会掉。
* Bad, because 树内互相连接的常驻服务（比如 `concurrently` 起的前端代理到自己的 API）会算任务，要到 2 小时才变成服务。真遇到时加案例再改。

## Implementation Plan

* **Affected paths**: `crates/fibo-host/src/background_shells.rs`（`judge`、`Sockets`、`known_cases`），`crates/fibo-host/src/shell_log.rs`（重启后从日志找回命令），`crates/fibo-host/src/cli_commands.rs`、`crates/fibo-host/src/host/found_shells.rs`（Codex），状态归类仍只在 `crates/fibo-core/src/status.rs`。
* **Patterns to follow**: 探测结果只叠加在快照上（`Background.jobs`），状态只由 `status::of` 判定；每次规则改动都先加案例。
* **Patterns to avoid**: 不要退回只数 shell 个数；不要按命令文字判断；不要用「shell 外面包了一层脚本」判断，`npm run dev` 也是这样。

### Verification

- [ ] `cargo test -p fibo-host --lib background_shells`：`known_cases` 是案例表，`a_real_script_using_its_own_port_differs_from_a_server_with_an_outside_client` 用真实进程验证。
- [ ] `cargo test -p fibo-host --test managed_session codex_background`：假 Codex 接管后还在跑、开端口的算等后台。
- [ ] `cargo test -p fibo-host --lib shell_log a_job_a_subagent`：子 Agent 的日志（含工作流那层）和 Monitor 的写法都找得回，真实进程下仍是任务。
- [ ] `cargo test -p fibo-host --test managed_session restart_binding`：判定之前的一步，新宿主要先找到安静 Agent 的进程，否则这些规则根本轮不到。

## Alternatives

* 只要 shell 活着就算在跑：否定，`http.server` 会一直转圈，11-03 已经吃过亏。
* 外层是脚本就算任务：否定，`npm run dev` 这类服务也包着一层。

## More Information

* 用户原话（11-04）：「脚本在运行这件事情……我记得好像是要放到在跑的里面呢」；11-03：「这个在运行脚本的不是再跑吗」；对记录的要求：「我们以后可能就有更多的规则，是不是慢慢的会完善起来」。
* 重开条件：常驻服务被第 2 条误判成任务的案例出现，并且不能靠收窄第 2 条解决。
* 2026-11-07 补：判定规则不变，判出「服务」后显示的状态变了，见[服务不算在等](2026-11-07-a-server-is-not-waiting.md)。上面写「等后台」的服务现在都显示「等你验收」加一行小字。

### 2026-12-12 补充 · [#828](https://github.com/majiayu000/fibo/issues/828)

系统分配的端口也可能是交给人访问的预览。仅当后台命令只有一个进程、只监听一个临时端口，而且这个会话最近的回复里有同端口的本机 HTTP 或 HTTPS 链接（`localhost`、`127.0.0.1` 或 `[::1]`），才把它当作服务。没有匹配链接、带其他进程或同时监听多个临时端口，仍按原规则判断。链接只用来核对端口，宿主不发起请求。保留原有的两次观察、两小时上限和逐个验收保护。

Codex 0.177.1 的后台命令可以带 `CODEX_THREAD_ID`。共享守护进程下，两条脚本可能都有 `python3 - <<` 这样的开头。日志匹配后，若进程的对话标识指向另一会话，就排除这条命令。macOS 隐藏系统 shell 的环境时，再看它唯一的直接子进程。读不到标识的旧版继续用日志。标识本身不能让一条没有日志证据的命令归属某个会话。

两项判定都只影响当前快照。长回复在生成 1,400 字摘要时一并保存完整回复中的本机端口号，不另存链接或全文。旧卡片仍按已有摘要判断，之前截掉的链接要等重读原文或再次给出地址才能识别。接管终端后要重新确认进程仍在监听。

用 `cargo test -p fibo-host --test managed_session codex_background` 检查真实监听、长回复、接管和同命令隔离。用 `MOORING_FIXTURE_PREVIEW=1 MOORING_LANG=zh python3 scripts/visual-check.py shots <sha> <out> --pages Main,PaneMenu` 对比窗格和菜单。
