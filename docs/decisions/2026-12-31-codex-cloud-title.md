---
status: accepted
date: 2026-12-31
decision-makers: Fibo
---
# Codex 云端标题用于显示，云端窗格不参与本地日志匹配

## Context

Codex CLI 0.180.0 的云端对话有终端标题和运行状态。本机复现时，云端线程在本地会话库里没有记录，查询本机 `thread/read` 也得到 `thread not loaded`。同一项目已有另一条本地对话。

## Decision

Codex 适配器从标题开头的云朵标记识别云端对话。沿用终端本身的标识显示标题和状态。输入框上方明确提示暂停发送时，告诉用户草稿仍在当前终端。

## Consequences

侧栏、窗格和远端卡片共用后台的说明。云端窗格没有本地会话的记录和操作权限。改回本地对话后，正常匹配恢复。

## Implementation Plan

`agents/codex.rs` 识别云端标题。`host/screen_match.rs` 在自动和手动匹配时都排除云端窗格。交接时恢复标题，用已有终端画面重新判断发送状态。

## Verification

`cargo test -p fibo-host --test managed_session cloud_codex_shows_its_title_and_pause`

## Alternatives

目录、标题和提示词都可能重复。调试日志里的报错可能属于之前打开的线程。用这些信息猜会话 ID 可能让用户操作另一条对话。

## More Information

如果 Codex 提供按当前终端查询云端线程的可靠接口，再评估关联历史记录。
