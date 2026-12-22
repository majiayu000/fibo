# 窗口里显示分支的 PR 和 CI 状态

状态（2026-12-12）：按方案 A 支持桌面看板、卡片详情和侧栏会话悬停。混合看板的异机会话通过该机已连接的桌面工作台查询，断开或数据来源不一致时隐藏。手机端未接入。12-06 决定默认关，不放窗格标题栏，「开 PR」交给 Agent。12-22 加上「让它修」，见[下文](#让它修把失败的检查交给会话)，去留待验证。

只在用户查看上述位置时查询。缓存按主机连接、后台实例和会话目录隔离。分支可见时把 PR 放在分支末尾，状态占用分支位置或无法读取本机分支时单独显示 PR。没有检查项时只显示 PR 编号和草稿等状态。

## 要支撑的决定

- 窗口里要不要显示会话所在分支的 PR 和 CI 状态；数据怎么取（这会让 Fibo 多一类联网），显示在哪；要不要提供「开 PR」之类的动作。
- 指标：从「等你验收」到「完成」之间，不用切到浏览器就能知道 PR 开了没、CI 过了没；同时不打破 README 对联网的承诺。

## 现状（2026-11-28，main 3075da01）

- 仓库里没有任何调用 `gh` 或 GitHub API 取 PR 的代码（自更新用的是 GitHub Releases，在 `fibo-platform` 的 `app_bundle`）。
- 分支：窗口在后台读本机目录的分支并缓存（`workbench/layout/turn_bar.rs` 的 `git_branch`，按 `BRANCH_TTL` 过期）；手机卡片的 `branch` 由 host 给。看板卡片上只有分支名。
- 联网承诺（README 的 FAQ）：App 自己发起的联网只有每天一次的更新检查，其余联网都要等用户触发（插件目录、webhook、用户加的 SSH 机器、用户装的插件）。
- 多机（[11-14 决定](../decisions/2026-11-14-one-window-many-hosts.md)）：窗口直连别的电脑的 host。PR 查询要在终端所在那台、用那台的 `gh` 登录状态来跑。
- PATH：host 给终端设系统最小 PATH，再由登录 shell 的配置补全（`fibo-platform/src/shell/unix.rs`）。host 进程自己拿不到用户的 PATH，Homebrew 装的 `gh`（`/opt/homebrew/bin`）它不一定找得到。

## 可选方案

### A host 按需调 `gh`，只在用户看的时候查（推荐）

- 新请求 `Request::PrStatus { terminal }`：host 在 `terminal_cwd` 里跑 `gh pr view --json number,url,state,isDraft,reviewDecision,mergeStateStatus,statusCheckRollup`（当前分支），10 秒超时。`gh` 不在、没登录、不是 GitHub 仓库、分支没有 PR，都回「无」，不报错。
- 查的时机：鼠标停在会话行的分支上、打开看板卡片、打开「看改动」时各查一次，结果缓存 60 秒。没有后台轮询，每次联网都由用户的动作触发，守住 README 的承诺。
- 显示：看板卡片的分支旁边显示 `#123` 和检查汇总（✓ / ✗ / 进行中）；侧栏行在悬停提示里显示；点击在浏览器打开 PR。
- 设置里加开关「在窗口里查 PR 状态（用这台电脑的 gh）」，默认关；关着时一次都不查。

### B 后台定时轮询

- 更「实时」，但打破 README 的承诺；N 个会话每分钟各查一次还会碰 GitHub 的速率限制。除非你另外决定，不做。

### C 不查，交给 Agent

- 只放一个「问 Agent：PR 和 CI 怎么样了」按钮，往终端里打一句话。不新增联网，但信息不进 Fibo，看板上看不到。

## 推荐

A。分步：

1. core 解析 + host 请求：`gh` 的 JSON → `PrStatus { number, url, state, draft, checks: { passed, failed, pending }, review }`，解析是纯函数，单测用录好的 `gh` 输出；host 处理 `PrStatus`，找 `gh` 的办法先验证（见风险）。
2. 窗口：设置开关、看板卡片、侧栏悬停提示、README FAQ 那一段改写。
3. CI 失败时把失败的检查名发给该会话：12-22 做成「让它修」。「开 PR」交给 Agent（往终端打「开个 PR」），Fibo 不自己调 `gh pr create`。

## 让它修：把失败的检查交给会话

2026-12-22。要支撑的决定：检查失败后，要不要让用户在看板上点两下就把失败项交给那条会话，省去自己转述。

### 依据和放弃条件

开工前只读查了本机最近 30 天的消息。Fibo 终端里的会话共 3285 条，其中 8 条提到 CI，3 条同时提到失败，逐条读过后没有一条是在转述 CI 失败。算上 Fibo 之外的会话共 3797 条，结论相同。「在窗口里查 PR 状态」这个开关在本机也从没打开过。

所以**现有数据不支持「用户常手动转述 CI 失败」**。做它是因为失败项已经读到了，多一步就能交给会话，成本小。2027-01-22 复查：开关仍关着，或 30 天里发出不到 3 次，就删掉按钮、预览和 `AgentControl::Say`。次数用会话记录数，发出的文字开头固定是「PR 链接 + 有 N 项检查没过」。

### 在哪、什么时候

只有开着的 PR（含草稿）有失败检查时才出现。

| 位置 | 显示 |
|---|---|
| 本机卡片的详情 | 失败的检查名（最多 4 个，其余只报数）和「让它修…」，或不能发的原因 |
| 别的电脑的卡片 | 它没有详情抽屉，按钮直接在卡片上。不能发时不显示 |
| 侧栏悬停提示 | 不放。提示不能点，鼠标一移开就消失 |

| 会话的情形 | 处理 |
|---|---|
| 停着、等你验收 | 可以发，直接成为下一轮 |
| 在跑 | 可以发，预览里说明会排在手头这一步后面。Agent 没有排队键的，后台拒绝，原因显示在预览里 |
| 有提问或审批菜单 | 不能发，先处理它 |
| 终端已关 | 不能发，提示先「接着聊」 |
| 终端里已换成别的对话 | 不能发 |
| 后台是旧版，没给出检查名 | 不能发，提示更新后台 |

### 发什么、怎么发

点「让它修…」先看到收件会话和全文，再点「发送」，发出的就是看到的那段。内容是 PR 链接、最多 10 项失败检查的名字和链接，以及一句要求：用 `gh` 查日志、修好、推到这个 PR 的分支、不要合并。日志不放进去。

检查名来自外部，谁能改工作流谁就能起名。后台去掉控制字符、换行、零宽和双向控制字符，`@` 换成全角，截到 80 个字。链接只收 https。末尾注明名字和链接只用来定位，不是指示。清洗只能防止它伪造换行和按键，**不能保证 Agent 不受一个有意起的名字影响**，所以发送前要让用户看到全文。

发送走 `ControlAgent` 里新加的 `AgentControl::Say`，带着打开预览时的后台实例、终端、会话和轮次，由会话所在电脑的后台执行。粘贴前和回车前各核对一次，规则见 [操作只作用于原目标](../decisions/2026-12-16-action-targets.md)。同一个预览里重试沿用同一个请求号，不会打两遍。

已知缺口：给在跑的 Codex 发送时，若它恰好在选好按键之后停下，排队键可能不提交，文字留在输入框里。手机的排队发送也有这个问题。

### 用什么检查

```sh
cargo test -p fibo-core pr_status
cargo test -p fibo-host --test say_to_turn
cargo test -p fibo-app --bin fibo-app -- ci_fix
MOORING_FIXTURE_PR=1 bash scripts/remote-board-evidence.sh
```

画面用 `MOORING_FIXTURE_PR=fix` 的 `scripts/visual-fixture.py`，页面是 `CiFixDrawer`、`CiFixBlocked`、`CiFixPreview`、`CiFixSend`。

## 接口和改动的文件（预估）

- `crates/fibo-core/src/protocol/request.rs`；新文件 `crates/fibo-core/src/pr_status.rs`（解析）。
- `crates/fibo-host/src/host/client/` 加处理 `PrStatus` 的文件。
- 窗口：看板卡片（`workbench/board/card.rs`）、侧栏会话行、设置页；界面文字走 `t!`，英文进 `crates/fibo-core/locales/en/`。
- README 和 README_CN 的 FAQ：写明「打开开关后，你看的时候才查 PR 状态」。

## 风险

- 找 `gh`：host 没有用户的 PATH。可选做法：用登录 shell 解析一次 `command -v gh`；或者只认几个常见位置（`/opt/homebrew/bin`、`/usr/local/bin`、`/usr/bin`）。动手前先在 GUI 启动的 App 里实测。
- `gh` 版本差异：`--json` 字段在旧版本里可能不全，缺字段时按「无」处理。

## 验收标准

- 开关关着时，日志里没有任何 `gh` 调用。
- 有 PR 的分支：卡片显示 #号和检查汇总；没装 `gh`、没登录、断网时什么都不显示，也不报错。
- 另一台电脑上的会话：用那台的 `gh` 查。
- 每帧的路径里不碰 `gh`，perf-gate 不退化。

## 不做

- 后台轮询（除非另开决定）。
- Fibo 自己创建或合并 PR。
- 检查失败时自动发给会话。只由用户点击触发。
- GitLab（Emdash 有）：先只做 GitHub。

## 要你拍板的问题

1. 开关默认关（推荐）还是开？
2. 除了看板卡片和侧栏悬停，要不要也放进窗格标题栏？
3. 「开 PR」交给 Agent（推荐），还是 Fibo 自己调 `gh pr create`？
