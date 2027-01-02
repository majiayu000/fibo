# 决定记录

一次改动的动机、做法和否掉的方案写在**提交说明**里（`Why:` `Changed:` `Rejected:` `Impact:` `Guarded-by:` `Supersedes:`，见 `AGENTS.md`）。这里只放比一次改动活得久的决定：跨好几处代码的、被推翻过一次的、同一个方案被否掉两次的、照设计稿或惯例看会觉得奇怪的。

文件名 `YYYY-MM-DD-<英文短名>.md`（日期是决定那天；不用顺序编号，并行会话不会抢号）。模板照 [adr-skill](https://github.com/skillrecordings/adr-skill) 的简版：frontmatter 的 `status`（accepted / rejected / superseded by …）、`date`、`decision-makers`，正文 Context、Decision（写清不做什么）、Consequences、Implementation Plan（受影响路径、要避免的写法）、Verification（能直接跑的命令）、Alternatives、More Information（重开条件、来源提交和会话）。推翻时新写一条，旧的改成 `superseded by`，两边互相链接；后来的发现带日期追加，不改原文。

改到某个文件时，提到它的决定会和它最近的 `Rejected:` / `Guarded-by:` 一起贴给 Agent（`~/.config/agent-trace`，只在本机）。

| 日期 | 决定 | 状态 |
|---|---|---|
| 2027-01-02 | [总管这一页：中间是聊天，右边是进度，要你定的停在输入框上面](2027-01-02-manager-chat-page.md) | 采用，改掉 12-25 的「不自己做聊天界面」 |
| 2027-01-01 | [手机收件箱按卡片实际位置防误触](2027-01-01-phone-card-layout.md) | 采用 |
| 2026-12-31 | [Codex 云端标题用于显示，云端窗格不参与本地日志匹配](2026-12-31-codex-cloud-title.md) | 采用 |
| 2026-12-29 | [重启后，没有东西可接着做的标签由 host 收掉](2026-12-29-dead-tabs-after-restart.md) | 采用 |
| 2026-12-27 | [日常窗口共享正在值守的总管](2026-12-27-linked-manager.md) | 采用 |
| 2026-12-27 | [手机确认只对看到的那次草稿或审批有效](2026-12-27-phone-confirmation.md) | 采用，取代 12-24 的无版本草稿合并 |
| 2026-12-26 | [跨电脑操作保留用户选中的对象，执行前核对](2026-12-26-workbench-targets.md) | 采用 |
| 2026-12-26 | [同一范围内的状态判断与操作目标](2026-12-26-workspace-consistency.md) | 采用 |
| 2026-12-26 | [远程新建在同一条连接上完成，首字等写权](2026-12-26-remote-terminal-open.md) | 采用 |
| 2026-12-26 | [Claude 额度按本地请求时间合并](2026-12-26-claude-quota-order.md) | 采用，取代 11-27 的同周期取最大值 |
| 2026-12-26 | [在手机对话里点建议直接发送](2026-12-26-send-suggestion.md) | 采用，替代 11-06 的点击行为 |
| 2026-12-25 | [总管是 Fibo 自带的 Agent，有自己的入口；它把待办分成几步记下来](2026-12-25-todo-steps.md) | 采用，用一周后按每天纠正次数复盘 |
| 2026-12-24 | [电脑上有、手机上看不到或做不到的，补到手机](2026-12-24-phone-parity.md) | 采用，待真机走查；改掉 12-22 pass-on 的「手机没有这个按钮」 |
| 2026-12-23 | [发布只以 8 项人工走查为门槛，整张清单改为定期走](2026-12-23-release-must-walk.md) | 采用 |
| 2026-12-23 | [等你时不让电脑因空闲睡眠：默认关，只在接电源时，有时限](2026-12-23-keep-awake.md) | 采用 |
| 2026-12-23 | [用户数据每天备份，库打不开时可以换回来](2026-12-23-user-data-backup.md) | 采用 |
| 2026-12-22 | [额度用完的会话，由用户点一下交给另一家 Agent 接着做](2026-12-22-pass-on.md) | 采用 |
| 2026-12-22 | [勾选过的待办，到期那天由 host 自动开工](2026-12-22-due-todo-start.md) | 采用 |
| 2026-12-22 | [勾选过的会话，额度恢复后由 host 接着发一句](2026-12-22-scheduled-sends.md) | 采用 |
| 2026-12-22 | [逐个验收可以直接回一句，只发给看到的那一轮](2026-12-22-review-reply.md) | 采用，两周后按 15% 复盘 |
| 2026-12-22 | [工具输出只留在日志里，库里不再存副本；旧副本分批清空](2026-12-22-tool-output-stays-in-log.md) | 采用 |
| 2026-12-21 | [手机按 Codex 当前输入框区分补充消息和答题](2026-12-21-codex-phone-questions.md) | 采用 |
| 2026-12-19 | [手机只发当前 Agent 的当前菜单明确支持的操作](2026-12-19-agent-menus.md) | 采用 |
| 2026-12-19 | [终端按 Kitty 图层顺序绘制图片和文字](2026-12-19-kitty-image-layers.md) | 采用 |
| 2026-12-16 | [电脑配对保持单向，反方向由用户在设置里点一次](2026-12-16-pair-back.md) | 采用，补充 11-27 computers-over-relay |
| 2026-12-16 | [日志：一个接口，两份文件，状态变化留历史](2026-12-16-logging.md) | 采用，四步都已做 |
| 2026-12-16 | [回执只确认原操作](2026-12-16-request-intent.md) | 采用 |
| 2026-12-16 | [验收、停止和回答只作用于原目标](2026-12-16-action-targets.md) | 采用 |
| 2026-12-15 | [侧栏按对象所属电脑执行同一套操作](2026-12-15-sidebar-owner.md) | 采用 |
| 2026-12-15 | [「已安装」和插件操作跟随设置窗口里的电脑](2026-12-15-plugin-owner.md) | 采用 |
| 2026-12-13 | [操作跟随工作台，新空间打开自己的空标签](2026-12-13-workbench-command-owner.md) | 采用 |
| 2026-12-12 | [原生和远端协议共用 Core 数据类型，外部工具交给平台](2026-12-12-core-types-and-platform-tools.md) | 采用 |
| 2026-12-11 | [继续对话等到原会话可输入才撤销结局](2026-12-11-resumed-conversation-outcome.md) | 采用 |
| 2026-12-11 | [外部日志历史与「没收尾」分开](2026-12-11-log-history-and-unfinished.md) | 采用 |
| 2026-12-10 | [挂接窗口里装插件，装到窗口看的那台电脑](2026-12-10-install-plugin-where-window-shows.md) | [12-15 扩展至已安装、开关和卸载](2026-12-15-plugin-owner.md) |
| 2026-12-04 | [宿主启动终端时使用桌面选定的配色](2026-12-04-terminal-launch-colors.md) | 采用 |
| 2026-12-04 | [大工作区回复分帧](2026-12-04-workspace-reply-parts.md) | 采用 |
| 2026-12-03 | [验收支线由用户按会话明确关联](2026-12-03-review-manual-branches.md) | 采用 |
| 2026-12-03 | [额度状态栏按服务商独立固定](2026-12-03-independent-quota-pins.md) | 采用 |
| 2026-12-03 | [手机开工回执由宿主随标签一起保存](2026-12-03-named-phone-open-receipt.md) | 采用 |
| 2026-12-03 | [macOS 宿主启动校对已有日志索引](2026-12-03-macos-startup-log-reconciliation.md) | 采用 |
| 2026-12-03 | [窗口层关闭时把键盘还给当前显示的工作台](2026-12-03-workbench-focus-owner.md) | 采用 |
| 2026-12-03 | [手机新会话草稿的目标由宿主及配对共同确定](2026-12-03-new-session-draft-pairing.md) | 采用 |
| 2026-12-03 | [手机按卡片所属对话和轮次读取审批详情](2026-12-03-phone-approval-read-scope.md) | 采用 |
| 2026-12-12 | [手机按配对选择提醒，通知中的一次许可须回到前台确认](2026-12-12-phone-push.md) | 采用 |
| 2026-12-02 | [深色文字也守对比度下限：secondary、muted 用浅色的份额，停着的圈 #64646C](2026-12-02-dark-text-contrast.md) | 采用，推翻「深色保留调过的值」的文字部分 |
| 2026-12-02 | [Linux、Windows 检查也是必过项；没改到它们路径的 PR 报跳过](2026-12-02-platform-checks-required.md) | 采用，补充 11-06 main-requires-ci |
| 2026-12-02 | [工作区库记录布局版本](2026-12-02-workspace-schema-version.md) | 采用 |
| 2026-12-02 | [日志删了，它在库里的行全清；旧版留下的，host 启动时按同一条规则清](2026-12-02-forget-removed-logs.md) | 采用，做了 #663 两次留给 #607 的清扫 |
| 2026-12-02 | [手机只能撤销自己写下的那次结局](2026-12-02-phone-outcome-undo.md) | 采用 |
| 2026-12-03 | [等后台放进「在跑」，不再算要你处理](2026-12-03-background-sits-in-running.md) | 采用，改 11-03 的归组 |
| 2026-11-28 | [手机 App 不再有指纹 / 面容验证](2026-11-28-phone-no-lock.md) | 采用，推翻同日的 phone-no-open-lock |
| 2026-11-28 | [手机 App 打开时不再验证；锁只管批准命令](2026-11-28-phone-no-open-lock.md) | 被 [同日 phone-no-lock](2026-11-28-phone-no-lock.md) 推翻 |
| 2026-11-27 | [手机输入框加麦克风，用系统自带的语音识别](2026-11-27-phone-dictation.md) | 采用，推翻 11-06「不做 App 内语音」 |
| 2026-11-27 | [会话算在它所在标签的空间，不再按目录挪到项目空间](2026-11-27-session-space-is-its-tab.md) | 采用，推翻 11-03 `7280ec3e` 的前一半 |
| 2026-11-27 | [Claude 额度回到状态栏读数加可选 /usage，同一周期取最大值；不读钥匙串](2026-11-27-claude-quota-passive.md) | 采用 |
| 2026-11-27 | [电脑经中继连另一台电脑：会话直接接原生协议，只给完全控制](2026-11-27-computers-over-relay.md) | 采用，选路是下一步 |
| 2026-11-27 | [手机聊天里的电脑文件链接优先预览](2026-11-27-phone-file-link-preview.md) | 采用 |
| 2026-11-26 | [国内外两台中继：电脑两边都挂，手机两边一起拨、先通的留下](2026-11-26-two-relays.md) | 采用 |
| 2026-11-24 | [本机诊断按需检查工作区和无窗格终端](2026-11-24-local-diagnostics.md) | 采用 |
| 2026-11-24 | [结束超过 30 天、没有事的会话移出 host 内存，库里留作归档](2026-11-24-workspace-retention.md) | 采用 |
| 2026-11-19 | [本轮计时扣掉等你的时间，等待到你回答为止，回答由后台看到的输入定](2026-11-19-turn-clock-waits.md) | 采用 |
| 2026-11-19 | [后台每次刷新只复制会变的；提交前的整份复制先留着](2026-11-19-host-refresh-cost.md) | 采用 |
| 2026-11-18 | [会话用自己的名字，待办名留给标签；分屏不跟标签的待办](2026-11-18-session-own-names.md) | 采用 |
| 2026-11-17 | [Claude workflow 在子 Agent 树里占一行](2026-11-17-claude-workflow-row.md) | 采用 |
| 2026-11-17 | [后台自己交给 Agent 的第一句和要接着的对话，是认对话的证据](2026-11-17-host-started-evidence.md) | 采用 |
| 2026-11-17 | [置顶跟着会话所在的电脑走：存在 host 里](2026-11-17-pins-on-host.md) | 采用，12-24 补充：标记完成或放弃时取消置顶 |
| 2026-11-16 | [沿用平台实现补齐安装与签名交付，各平台独立验收](2026-11-16-platform-delivery.md) | 采用 |
| 2026-11-16 | [聊天消息不能回答审批](2026-11-16-chat-does-not-approve.md) | [12-16 更新拒绝说明的去向](2026-12-16-action-targets.md) |
| 2026-11-16 | [审计修复沿现有边界保护文件、Git 查看和手机配对](2026-11-16-audit-safety-boundaries.md) | 采用 |
| 2026-11-16 | [Claude 额度集中 HTTP 查询，工作会话不再发布账号额度](2026-11-16-claude-quota-http.md) | 被 [2026-11-27](2026-11-27-claude-quota-passive.md) 推翻 |
| 2026-11-15 | [一个窗口只有一套界面，每台电脑只是一个数据来源](2026-11-15-one-ui-many-hosts.md) | 提议 |
| 2026-11-14 | [窗口用本机那套协议直连别的电脑的后台，远程和本机走同一套代码](2026-11-14-one-window-many-hosts.md) | 提议，第 2、3 步的界面做法见 11-15 |
| 2026-11-13 | [旧名字的兼容：Keepline 删掉，Mooring 分步退](2026-11-13-compat-retire.md) | 采用 |
| 2026-11-13 | [文件、crate 和程序也改名 Fibo；旧名字留成链接](2026-11-13-rename-files-fibo.md) | 采用 |
| 2026-11-11 | [中断结束统计区间；计划正文从 CLI 自己的记录定位](2026-11-11-phone-turn-boundaries.md) | 采用 |
| 2026-11-11 | [同一功能的规则由现有所有者提供](2026-11-11-shared-feature-rules.md) | 采用 |
| 2026-11-11 | [App 图标换成 Fibo 标志：f 加金点，晚霞渐变底](2026-11-11-fibo-app-icon.md) | 采用 |
| 2026-11-11 | [默认 Agent 用下拉选择](2026-11-11-default-agent-dropdown.md) | 采用 |
| 2026-11-10 | [分隔条按两侧窗格确认身份](2026-11-10-divider-identity.md) | 采用 |
| 2026-11-10 | [Hook 不静默安装：欢迎页默认勾选随启动装，设置 › 通用是它的家](2026-11-10-hook-with-first-start.md) | 采用 |
| 2026-11-10 | [性能测试各自记录并清理进程](2026-11-10-perf-fixture-cleanup.md) | 采用 |
| 2026-11-09 | [对外改名 Fibo；内部名字和 `MOORING_*` 不动](2026-11-09-rename-fibo.md) | 内部名字部分被 [2026-11-13](2026-11-13-rename-files-fibo.md) 推翻 |
| 2026-11-09 | [「后台连接断开」只说连接；识别状态不再借用它](2026-11-09-cut-off-means-the-link.md) | 采用 |
| 2026-11-08 | [发布版从 GitHub Releases 自己更新，换包靠改名，终端靠后台交接](2026-11-08-self-update.md) | 采用 |
| 2026-11-08 | [手机主页：等你验收排在在跑上面](2026-11-08-review-above-running.md) | 采用 |
| 2026-11-08 | [界面英文化：中文原文当键，英文表编进程序](2026-11-08-english-ui.md) | 采用 |
| 2026-11-08 | [官方中继的公网地址不进公开仓库，历史已重写](2026-11-08-scrub-relay-address.md) | 采用 |
| 2026-11-07 | [Claude 额度可以让 Claude Code 自己查 /usage，默认关](2026-11-07-claude-usage-read.md) | 被 [11-16](2026-11-16-claude-quota-http.md) 取代 |
| 2026-11-07 | [服务不算在等：只留一个服务的回合是等你验收](2026-11-07-a-server-is-not-waiting.md) | 采用 |
| 2026-11-07 | [试两周按提交复盘返工](2026-11-07-rework-review.md) | 采用，11-21 复查 |
| 2026-11-07 | [电脑下面是空间，界面按这个层级画](2026-11-07-machines-hold-spaces.md) | [12-15 更新单个空间的显示和跨电脑操作](2026-12-15-sidebar-owner.md) |
| 2026-11-07 | [Agent 接入按实际边界回归，缺项不记通过](2026-11-07-agent-regression.md) | 采用 |
| 2026-11-07 | [Hermes、Droid、Pi/omp、DSH 按来源接入现有 Adapter](2026-11-07-more-agent-inputs.md) | 采用 |
| 2026-11-07 | [子 Agent 沿现有 Adapter 接入，共用父子索引和侧栏](2026-11-07-subagents-use-existing-adapters.md) | 采用 |
| 2026-11-06 | [看改动从会话记录取，合成净改动，盖在终端上](2026-11-06-turn-changes-from-the-log.md) | 采用 |
| 2026-12-12 | [改动面板先核对完整文件，再确认还原](2026-12-12-guarded-file-restore.md) | 采用，补充 11-06 的只读边界 |
| 2026-11-06 | [手机聊天页显示 Claude 的下一句建议，用两周再定去留](2026-11-06-phone-input-suggestion.md) | 点击行为由 [12-26](2026-12-26-send-suggestion.md) 替代 |
| 2026-11-06 | [Agent 身份先于聊天记录](2026-11-06-agent-identity-before-transcript.md) | 采用 |
| 2026-11-03 | [鸟瞰看板拖起卡片时倾斜](2026-11-03-tilt-board-cards-while-dragging.md) | 否定，11-18 复查 |
| 2026-11-03 | [后台 shell 一律算等后台](2026-11-03-count-background-shells-as-waiting.md) | 被取代 |
| 2026-11-03 | [后台 shell 按监听端口分任务和服务](2026-11-03-split-background-shells-by-listening-port.md) | 采用 |
| 2026-11-04 | [后台 shell：脚本自己连的端口不算服务，规则和真实案例记在这一处](2026-11-04-background-shell-own-client.md) | 采用 |
| 2026-11-05 | [第一版图标用系泊环，信号黄加墨色](2026-11-05-ring-icon.md) | 被取代 |
| 2026-11-05 | [工作台主库改 synchronous=NORMAL](2026-11-05-workbench-db-synchronous-normal.md) | 采用 |
| 2026-11-05 | [本地 main 只跟随远端](2026-11-05-local-main-follows-origin.md) | 采用，推送方式已改 |
| 2026-11-06 | [main 必须走 PR 且 CI 通过](2026-11-06-main-requires-ci.md) | 采用 |
| 2026-11-07 | [在先不管的空间里开始做事，整个空间就接着管](2026-11-07-quiet-space-doing-work-returns.md) | 采用 |
| 2026-11-06 | [侧栏不设行数上限，整列滚动](2026-11-06-sidebar-rows-scroll.md) | 采用 |
