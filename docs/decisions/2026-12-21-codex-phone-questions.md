---
status: accepted
date: 2026-12-21
decision-makers: Fibo
---

# 手机按 Codex 当前输入框区分补充消息和答题

## Context

Codex 在工作中可以同时提几道追问。收起时主输入框仍然接收补充消息。展开后，回车会提交当前题。旧版把两处输入都拦住了，只有固定选项能点。纯文字题和收起的多道题甚至没有答题入口。

## Decision

由主机核对当前终端的题面、焦点和底部提示。收起时保留「展开问题」和普通发送。展开后可以点已核实的固定项，也可以给当前题提交文字。返回使用题面标出的 Shift + →。同一回合下一题也要取得新的操作标识。

沿用带回执的 keys 操作。答案携带会话、轮次、本次等待和原文，不携带按键。主机在粘贴前核对屏幕和目标，提交前再核对题目、选项、输入框回显和期间的输入。画面变成审批、焦点变化或看不清回显时不发回车。手机把未成功的答案留在原对话，不作为普通消息重发。未核实的菜单继续由电脑处理。

## Consequences

只有 Codex 的内置异步追问使用此路由。普通选择题、同步提问、命令审批和其他 Agent 的按键保持原有范围。旧主机不提供新的答题类型。旧手机没有填写其他答案的操作，两端需要一起更新。手机离线时不能排队答题。超长答案若被终端折成长度提示，用户需在终端核对后提交。

## Implementation Plan

在 fibo-host 的 screen_lines 和 host/wait 读题、核对和提交。只对按键后已经变成另一道可辨认追问的画面提前更新，保留普通菜单的等待时间。在 fibo-core 的 remote_cards 区分收起和展开，由 mobile 的 WaitPanel 和 Composer 说明输入用途、保留未送达的草稿。沿用现有权限和请求回执，不新增存储。

## Verification

运行 `cargo test -p fibo-host --lib follow_up::`、`cargo test -p fibo-host --test remote_message_safety`、`cargo test -p fibo-remote --test ops_contract`。在 mobile 下运行 `bun test`。在隔离会话中用 Codex 0.179.0 和固定的本地事件检查补充消息、选项、文字、换题和返回，分别读回会话事件。真机走查按 [手机清单](../phone-app/walkthrough.md) 单独记录。

## Alternatives

手机根据预览里的圆点推算选项会把滚动历史当作当前题。先按 Other 的序号再无条件发回车，可能在两次操作之间碰到审批。Esc 的行为还受 Codex 设置影响。以上操作均不采用。

## More Information

延续 [菜单按键](2026-12-19-agent-menus.md)、[操作目标](2026-12-16-action-targets.md) 和 [请求回执](2026-12-16-request-intent.md) 的约束。原展开入口见 `5897202c`。Codex 改变题面、粘贴行为或快捷键时，以真实终端和会话回执重新验证。
