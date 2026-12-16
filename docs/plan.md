# Fibo 重构与界面计划

2026-11-03 定。

## 要支撑的决定

把现有代码（从 Keepline `next/` 搬来）逐步改成目标结构，同时补完还没做的界面稿。每个阶段做完都有一个能每天用的版本。

- **方式**：在现有代码上分阶段改，不从零重写。允许大规模破坏性改动：内部结构、宿主协议、数据库表都可以推倒重来，不为旧格式留兼容。
- **底线**：用户每天在用的 App 始终能用；换包时终端不断（宿主交接的协议要么保持，要么在同一次换包里新旧两边都认）。
- **放弃条件**：写在每个阶段下面。某阶段的前提被数据否定，就回到设计改方案，不硬做。

目标结构的来源：Keepline 仓库 `specs/architecture/` 下的目标设计（blueprint）、设计稿（design）、问题清单（issues，41 条），以及设计索引 `specs/terminal-workbench/design/index.html`。下面的编号 I1–I41 指问题清单里的条目。

## 目标结构要点

1. **请求有回执**：每个请求带 `client_id` + `request_id`，回执分为已落库 / 被拒（附对象现状）/ 重复（返回上次结果）。客户端的请求状态是挂起 / 已确认 / 被拒 / 结果未知，不再有「忙时丢弃」。成功提示等回执再显示。
2. **写入只带它在意的前提**：没有全局版本号当锁。新建不带前提；改结局带「我看到的结局」；布局是一个个具体操作，不整块覆盖。
3. **状态只在一处判定**：`core::status::of` 是唯一入口。需要你注意的状态必须有活着的 Agent 支撑，Agent 没了就落成「中断」。
4. **宿主内部**：状态线程只改内存，不做 I/O；写库在单独的线程里；PTY 读写不等全局状态；长期线程有监督者，出错时进入 Degraded 并显示出来，宿主不退出。
5. **交接两阶段**：Prepare → READY → COMMIT → SERVING。READY 之前失败，旧宿主继续服务。
6. **外来输入要显式授权**：本机进程（包括 Agent）可信；配对链接要先确认；每台手机独立 token。
7. **每个事实只有一个所有者，判断用的输入也只认一份**（11-03 加，12-16 补充）。Host 把日志、终端画面、程序上报和后台任务合成现场快照。窗口根据快照展示和判断，Host 执行前用同一套来源的最新事实复核。持久化的工作区保留可恢复的数据，不能单独用来判断现场。
   会话的状态、名字、要你处理、更新时间、目录、待办状态、状态词都由 Core 决定。入口有 `status::of`、`session_title`、`status::needs_you` 和 `NEEDS_YOU`、`session_updated`、`terminal_cwd`、`status::task_state`、`Status::label`、`fibo_core::time`。看板列、侧栏分组和排序层级在 `status_group`，会话所属空间在 `Workspace::session_space`。窗口、菜单栏、命令、手机和插件使用算好的值。名字只存在会话上，包含多个或零个会话的标签才另起名。由 `crates/fibo-core/tests/one_owner.rs`、宿主各出口对 `sample::every_state()` 的对照和 `tests/guard.rs` 守住。基线 `tests/guard-baseline.txt` 只许审查后改。详见 [单一来源清单](single-source/index.html)。
8. **操作只对用户看到的目标生效，执行条件变了要拒绝并说明**。停进程认这一次启动，中断认这次启动的这一轮，回答认这一次提问。显示「等你验收」仍可能有未结束的工作。界面和 Host 共用 Core 的验收条件，界面决定按钮能否使用，Host 在执行前复核目标和条件。核对不上就保留现场，说明哪一步没有做。详见 [验收、停止和回答的目标](decisions/2026-12-16-action-targets.md)。

## 阶段

### 第 0 步 · 打底

| 项 | 怎么算做完 |
|---|---|
| CI 能跑：首次 run 一直没分到 macOS 机器、15 分钟后被取消，查清原因 | main 上 CI 绿 |
| 修两个一直红的测试：主题 token 检查（pane.rs、complete.rs 里的字面量）、四终端 CPU 预算（高负载下抖动） | 本机 `sh ci-test.sh` 全过 |
| 老终端的 hook 缺口：hook 条目同时认 `MOORING_HOOK` 和 `KEEPLINE_HOOK` | 换包前开的终端里新启动的 Claude 也能上报 hook |
| OSC 7501 按 Program Status Protocol 规范对齐：退出或新提示符时只清 working / blocked，done / error 保留；支持 `OSC 7501;?` 探测；坏字段跳过、无效 base64 或控制字符整条丢；msg 上限 2048 字节；子记录成树；OSC 9;4 映射到根记录；通知限速 | 规范里每条规则各有一个测试 |
| 侧栏默认改成「会话优先」（方向稿 A），第二行开头补 Agent 标记；原来的按状态分组仍可在排法切换里选 | 和方向稿 A 并排截图逐项对照 |
| ~~底部状态栏：深色版、窄窗收缩规则~~ 已完成 | 深浅两种、宽窄两种截图 |
| 窗格标题栏在窄窗格（< 500px）里状态标签、Agent 标记和标题互相压住，右侧按钮被截断（11-03 截图发现，1100 宽正常） | 620 / 760 宽截图里标题栏不重叠 |
| ~~压测：20 个终端持续输出 + 日志批量写 + 每秒 50 个 Hook，测 PTY 读的最大停顿~~ 已完成，见「进度」 | 得到一个数字，决定第 3 阶段做多大 |

### 第 1 阶段 · 编辑不再被挡、不再丢（I1–I7、I10、I11）

- 会话内容单独计数，不再推高全局版本号。
- 11-04 完成（A–E 全部合进 main）。做法、验收和没验的部分见 [request-envelope/spec.md](request-envelope/spec.md)。
- 请求信封 + 回执 + 去重表（`requests` 表保留 24 小时，和改动在同一事务里写）。
- App、CLI、手机共用一个请求状态机；表单在确认后才关；超时显示「不确定是否成功」，并给出用同一个 id 重试的按钮。
- 编辑按对象带前提：AddTask 不带；SetOutcome / SetTaskOutcome 带「我看到的结局」，SetOutcome 还带 turn_key；UpdateTask 拆成按字段改。
- 布局改成操作：CreateTab、RenameTab、MoveTab、SplitPane、ResizeSplit、MovePane、ClosePane{expect_terminal}、CloseTab{expect_terminals}。去掉 PutTab。

验收：Agent 持续输出时连续标记完成 100 次，0 次被拒；回执前断开再重发同一个 id，待办只多一个；Agent 分屏的同时改标签名、拖分隔线，三个改动都在；关标签确认框打开后 Agent 新开分屏，关标签被拒并要求重新确认。

### 第 2 阶段 · 不批错、状态不说谎（I8、I9、I12–I17）

- 审批实例：id = 指纹（问句 + 命令行），回答必须带 id，宿主重读画面核对；手机去掉不核对画面的「选 1 / 2 / 3」「Esc」；卡片展示命令全文。
- `status::of`：Waiting 要求 Agent 活着，否则落成「中断」（注明原因）。
- 宿主健康 Healthy / Degraded：写库失败进入重试队列；状态栏小提示。
- 识别：检查点只在一批事件处理成功后前进；读不了的文件进隔离名单。
- 长期线程交给监督者；Draining 超时。
- **界面**：在侧栏里直接答审批（方向稿 C），开放题直接打字回答。依赖上面的审批实例 id。

放弃条件：开工前用 Claude、Codex 各录 20 个真实审批画面测指纹。同一个审批的 id 会抖动，就先改指纹规则。

验收：问句相同、命令不同的两个审批先后出现，用旧卡片点允许被拒；Ctrl-C 掉等审批的 Agent，1 秒内卡片变「中断」、手机推送撤回；第一次写库返回 SQLITE_BUSY 时出现提示，随后自动消失，数据正确。

### 第 3 阶段 · 宿主内部（I18–I24）

- 写库改为 `synchronous=NORMAL`；结束的终端回收（Reclaimed，释放 fd 和缓冲）。
- 按第 0 步压测结果决定：停顿超过 16ms，就上「状态线程 + 写库线程」；否则只把 fsync、fork、ps、hook 挪出锁。
  - 11-05 复测（见「进度」）后的建议，待定：暂不上「状态线程 + 写库线程」。去掉每个 Hook 的 ps 之后，每秒 50 个 Hook 时 p99 ≤ 1.9ms、p99.9 ≤ 13ms，和只有终端时一个量级；pump 等锁约 0.5%，锁不是瓶颈。只把下面几件事挪出锁或做轻，每件单独一个 PR，各自用 `pty_stall` 复测：
    1. Hook 第一段锁里 `host.workspace.clone()` + `host.index.fork_current()` + `index.cached()`（`host/client.rs` 的 `Request::Hook`）：锁内采样最多的一块。`processes()` 只要正在运行的终端 pid，可以只拷 pid 列表和要用的终端字段，或者让工作区按 `Arc` 共享、写时复制。
    2. Hook 第二段锁里的 `commit` → `store.save_applying`（同步写 SQLite，NORMAL 之后 fsync 很少）和回复用的 `snapshot()`：现在占比小，先不动；Hook 再翻几倍或要更大的工作区时，再把写库挪到单独线程（就是原来的「写库线程」，按需再做）。
    3. `RecognitionStatus` 的 `ps_spawns` 改名（例如 `process_tree_reads`）：#13 之后它数的是进程内读进程树，不再是起 `/bin/ps`，每个 Hook 加 1，读数容易误会。
    4. 验收「PTY 读最大停顿 < 16ms」改成「p99.9 < 16ms，最大值和同机裸 PTY 对照一起报」：裸 PTY 对照本身最大就到 24ms，最大值分不出宿主和本机。
- 交接两阶段，每一步都能注入失败做测试。

验收：开关 200 个终端后，fd 和内存回到基线；PTY 读最大停顿 < 16ms；在 Prepare / READY / COMMIT / SERVING 前后各注入一次失败，终端都不断。

### 第 4 阶段 · 手机和外来输入（I25–I37）

- 每台手机独立路由 token；关闭码 4401 撤销 / 4411 改角色 / 4410 踢出（5 分钟冷却）。（原稿写的 4403 / 4429；代码和手机早已用 4410 / 4411，以代码为准。）
- 11-04 完成，见下面「进度」。
- 手机请求 10 秒超时 + 幂等 id；心跳 15 秒；events 流断了自动重订；终端里换了对话时推 `session_switched`。
- 配对链接先确认再保存；握手前的连接 10 秒超时；动作模板只做单引号转义；在不可信目录里跑 git 时关掉 fsmonitor。

验收：撤销手机 A，A 的 token 无法让本机掉线，手机 B 照常；断网时发送、恢复后消息只出现一次；终端里 /new 之后，手机 5 秒内切到新会话。

### 穿插

- 多机（桌面连远程机器，11-03 开工）：见 [multi-machine/spec.md](multi-machine/spec.md)。第 1 步「只看」不依赖任何阶段；打字、审批等写操作用第 1 阶段的请求信封（11-04 已就绪）；第 4 阶段的协议改动要同时满足手机和桌面连远程。
- 额度历史折线（额度条方向稿 B），挂进状态栏的额度弹层。

## 不做

- 插件首次确认、Agent 权限限制：本机进程可信（11-02 定，I27、I31）。
- 导入 Keepline 时期的数据：不导，兼容层沿用旧运行目录即可。
- Web 仪表盘、Tauri 菜单栏：上一代界面，留在 Keepline 仓库。

## 进度

每个阶段做完，在这里写一行：日期、验收证据、遗留问题。

- 11-03 第 0 步已完成：CI 能分到机器（偶发排队）；主题 token 检查转绿；hook 新旧变量都认；OSC 7501 按规范对齐（单测 9 条 + 真终端集成，探测回复写回终端已验）；侧栏默认「会话优先」并带短编号（隔离 40 会话截图对照方向稿 A，Agent 标记在行首、状态在行尾，与稿不同处沿用全局行样式）；状态栏按宽度收缩（1100 / 760 / 620 截图核对），深色版检查已正常。新增 `scripts/visual-fixture.py` 和页面名 `@宽度` 截图。遗留：窄窗格标题栏重叠（PTY 压测见下一行；11-03 已换包，交接 8 个终端进程号不变）。
- 2026-11-03 PTY 压测：20 个终端 + 日志每 100ms 一批 + 真 `fibo hook` 每秒 50 个，输出写进 PTY 到 attach 的客户端收到，最大停顿 168ms～5.1s（三次，p99 16～920ms），超过 16ms；只有终端时最大 19～58ms、p99 1～3ms，不经过宿主的裸 PTY 对照最大 35ms（本机底噪，最大值不适合当验收，p99.9 才分得开）；Hook 降到每秒 15 个，四段最大 9～21ms、p99 ≤ 1.2ms。停顿不是全局锁造成的：每个 Hook 在锁外跑一次 `/bin/ps -p <全部终端 pid>`（20 个 pid 约 50ms，系统级串行，每秒最多约 20 个），每秒 50 个时积压近千个 ps、Hook 全部 10 秒超时，整机被拖住；采样里 pump 等锁约 0.4%。第 3 阶段怎么定待议：按规则该上「状态线程 + 写库线程」，但先要去掉每个 Hook 的 ps 再复测。复现：`DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer cargo test --release -p fibo-host --test pty_stall -- --ignored --nocapture --test-threads 1`（报告在 target/tmp/pty-*-report.txt）。
- 2026-11-04 第 4 阶段：
  - 每台手机独立路由：配对链接不再带电脑的注册码；中继协议 3 只按电脑列出的手机路由转发，配对、取消配对时电脑把新名单发给中继；被取消的手机回 4401。验收（`a_phone_on_a_relay_drives_a_terminal_through_a_channel_the_relay_cannot_read`）：取消平板后，平板拿着它知道的一切去中继注册，另一台手机照常连上、电脑不掉线；变异（链接里放回电脑的码）会被抓到。「断开」后 5 分钟内重连回 4410（`the_host_keeps_phones_on_a_relay_and_shows_the_app_who_is_on`）。中继对迟迟不答 wopened 的手机 10 秒后关掉。
  - 手机请求 10 秒超时、每 15 秒 `ping`；`hello` 带设备 id，写操作带请求 id，断线连回后用同一个 id 重发。验收（JS 手机经真中继，`the_js_phone_client_chats_through_a_real_relay`）：换一条连接用同一个 id 再发，对面只打一次字；去掉 client 的变异会打两次。
  - 终端里换了对话推 `session_switched`（单测 `a_terminal_that_moves_to_another_conversation_says_so_once`）；手机收到事件就重新拉列表，聊天页跟着换会话。
  - 配对先确认、握手成功才保存；动作模板只用单引号转义；内置的 git 动作带 `core.fsmonitor=false`（用配了 fsmonitor 钩子的仓库验证过：不带会跑，带了不跑）。
  - 没验：手机真机上的确认页和断线重发（只跑了 JS 客户端和类型检查）；「终端里 /new 后手机 5 秒内切过去」没在真机和真 Claude 上走过，只验了事件；中继协议 3 没部署到任何公网中继，用户本机现在没开中继。
- 2026-11-05 PTY 压测复测（main e85b13e，已含 #7 / #13 / #14 / #16；12 核，负载 10～23，同时有十几个会话在编译）：每组三次。只有终端：最大 2.9～37.6ms、p99 0.35～7.1ms、p99.9 1.0～17.7ms；终端 + 日志每 100ms 一批 + 每秒 50 个 Hook：最大 7.1～41.2ms、p99 0.17～1.9ms、p99.9 0.29～13.1ms（11-03 是最大 168ms～5.1s、p99 16～920ms），只有 Hook 那段最大 0.9～18.9ms、p99 ≤ 1.6ms、p99.9 ≤ 7.4ms；每秒 15 个 Hook：最大 2.6～41.4ms、p99 ≤ 1.1ms、p99.9 ≤ 7.8ms；裸 PTY 对照最大 5.6～24.5ms、p99.9 0.5～2.3ms。Hook 全部按时结束（每秒 50 个时每段 1000 个、失败 0，CLI 耗时 p50 8～9ms、p99 10～44ms），宿主没有 `ps` 子进程，`lsof_spawns` 0；`ps_spawns` 每个 Hook 加 1（约 2020 次一轮），但 #13 之后它数的是进程内读进程树，没起 `/bin/ps`。结论：p99.9 已到 16ms 以下，和只有终端时同一量级；最大值偶尔 40ms 左右，裸 PTY 自己也到 24ms、只有终端时到 37ms，是本机负载造成的，不是宿主。采样（`STALL_SAMPLE=1`，只看归属）：pump 等锁约 0.5%（11-03 是 0.4%）；Hook 路径里最大的是锁外的 `processes()`，锁内是第一段的工作区克隆 + `fork_current()`，`commit` 写库和 `snapshot()` 各约前者的四分之一。第 3 阶段因此建议不上「状态线程 + 写库线程」，只把几件事挪出锁（清单在第 3 阶段下）。另：开测时本机 PTY 用尽（`kern.tty.ptmx_max` 511），占着的是 7 次 `scripts/perf-gate.py` 留下的 420 个孤儿终端（`~/Library/Caches/MooringPerf/p-*/codex -c 'while :; do sleep 3600; done'`，宿主已退出）：`perf-fixture.py stop` 先用 RPC 停终端再杀宿主，RPC 失败时终端留了下来，结束这些孤儿后才测得起来。复现：`cargo test --release -p fibo-host --test pty_stall -- --ignored --nocapture --test-threads 1`（不需要 `DEVELOPER_DIR`；每秒 15 个 Hook 用 `STALL_HOOKS_PER_SEC=15 STALL_PHASES=2,3`；报告在 target/tmp/pty-*-report.txt）。
