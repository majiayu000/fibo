---
status: accepted
date: 2026-12-19
decision-makers: Fibo
---

# 手机只发当前 Agent 的当前菜单明确支持的操作

## Context

用户在手机上看见了 Codex 的命令审批，想在其他 Agent 也能处理。日志能说明在等谁，不能说明按哪个键。Grok 的 Esc 可以把问题暂时搁置，Cursor 的问题用方向键，OpenCode 2 的权限由独立服务持有。把三者都当 Claude 的编号菜单会操作错对象。

## Decision

沿用主机的等待卡、会话和本次等待校验。只给已核对语义的前台菜单提供按键。只有一个明确可直达的单选题才能把标签变成数字键。组合题、焦点离开、截断、选项不明或仅有日志时保留提示，不推断同意。审批要分清一次和长期授权。OpenCode 的权限仍由本地 API 按请求 ID 回答，v2 要同时核实服务、终端连接、会话与请求。不给插件任意读取服务注册信息或指定 v2 地址的能力。

## Consequences

不引入服务、新存储、订阅或第三方依赖。原始菜单留在终端，只复用既有远程卡片。每次审批要重读当前目标，受本机进程信息可用性和 CLI 版本影响。未知布局、远程服务及没有可信回答通道的 Web 宿主仍须在原界面操作。源码核对不代表真机通过。

## Implementation Plan

解析放在 fibo-host 的 Agent 与屏幕识别代码。沿用 host/wait、host/approval 及 cli_http 的校验和发键路径。保留自定义规则的边界。只改 plugins/opencode 的源清单，目录签名交给发布流程。

## Verification

运行 `cargo test -p fibo-host` 和 `sh ci-test.sh`。覆盖焦点切换、旧卡、改过的选项、不同会话、多个请求、拒绝以及永久放行。按 docs/phone-app/walkthrough.md 记录真实设备、账号与未验项。

实测使用独立测试目录。给真实 Claude Code 2.1.352、Codex 0.179.0、Gemini 0.74.1 接本地模型响应，发一次数字键，三者都只交回了第二项。Kimi 2.10.1 执行命令时按 1 创建了测试文件，按 3 拒绝后没有创建文件。它的单题还要翻到提交页复核，两页都不提供直接回答。OpenCode 2.5.1 由测试后台接续指定会话，从实际数据库读回会话，拒绝、只允许一次、选择第二项均通过，重复回答都被拒绝。

菜单能识别还要检查进程能否对上会话。实测 Gemini CLI 0.74.1 启动后参数是 `node …/bin/gemini`，Kimi Code 2.10.1 直接把进程名改成了 `kimi-code`。两次都曾出现后台读到一份会话记录却找不到对应终端的情况。修正后，在未指定 Agent 的独立 Fibo 后台复测，Gemini 的第二项只回传 Beta，两者的一次性审批都创建了指定的测试文件，重复操作均被拒绝。

## Alternatives

不把所有菜单转成“回车同意、Esc 拒绝”，也不启动额外代理服务器。前者在不同终端中含义不同，后者会改变用户启动方式，增加连接和授权管理成本。模型从截图猜按键无法保证对应当前请求。

## More Information

[Codex 0.179.0 的计划确认](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/tui/src/chatwidget/plan_implementation.rs)中第二项会清空上下文开新会话，Claude 的第二项则保留逐个确认。Codex 按[原菜单顺序](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/tui/src/chatwidget/snapshots/codex_tui__chatwidget__tests__plan_implementation_popup.snap)展示三项，并把菜单上方的计划纳入本次回答的校验。缺项、禁用或选项换序时不按编号回答。

在隔离目录核对 Claude Code 2.1.352 的单题、多选、分页、审批和计划界面，以及 OpenCode 2.5.1 的服务注册、单选和两种一次性审批结果。Cursor 的命令审批在 `n` 后进入反馈框，直接拒绝用该菜单的 Ctrl+C。Grok 的[审批描述](https://github.com/xai-org/grok-build/blob/2bdd1d6a6369de0e8c68132ea4539e9abd9e14a8/crates/codegen/xai-grok-pager/src/app/acp_handler/permissions.rs)可以替换标题，必须能读到完整命令。

[Pi 选择器](https://github.com/earendil-works/pi/blob/ce1b6e8d3df950e02325a71d091b20811edb9942/packages/coding-agent/src/modes/interactive/components/extension-selector.ts)和 DeepSeek Harness 的两个界面（[方向键](https://github.com/dsh-tui/dsh-tui/blob/8bdc850732464e2c10278f47b4f2b82da38d801e/src/components/dialogs.ts)、[一次性审批](https://github.com/tomowang/dsh-tui/blob/ba1073c3f1953e39fb78e2f5f87b1e84af8bdf41/src/tui/interaction/ApprovalOverlay.ts)）各自定义按键。[omp](https://github.com/can1357/oh-my-pi/blob/8894f6f8e14a056e48b35d0c8d3dd7067f8b2cb2/packages/coding-agent/src/ui/overlays/panels/approval-dialog.tsx) 的草稿和键盘设置会改变回车语义。没有明确的映射时只验证记录和等待状态。

核对过 [OpenCode 的服务注册](https://github.com/anomalyco/opencode/blob/v2.5.1/packages/cli/src/services/service-registration.ts) 和 [会话协议](https://github.com/anomalyco/opencode/blob/v2.5.1/packages/protocol/src/groups/session.ts)、[Gemini 的审批示例](https://github.com/google-gemini/gemini-cli/blob/84cf74b131c2fce9c57d6f7aa7fff2602149b146/packages/cli/src/ui/components/messages/__snapshots__/ToolConfirmationMessage.test.tsx.snap)、[Kimi 的审批菜单](https://github.com/MoonshotAI/kimi-code/blob/d3ecb12c7d08c290490fe2ff8c9d1da700688e33/apps/kimi-code/src/tui/components/dialogs/approval-panel.ts)、[Hermes TUI](https://github.com/NousResearch/hermes-agent/blob/d0f28080fca7f95cc3d76f295a489024eb44fb0a/ui-tui/src/components/prompts.tsx)、Grok 1.0.106 随附键盘手册及 Cursor CLI 2026.10.22 的菜单。按键、服务协议或焦点标记变化时重新验证。参见[原目标校验](2026-12-16-action-targets.md)。
