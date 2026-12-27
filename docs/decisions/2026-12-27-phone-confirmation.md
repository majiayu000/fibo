---
status: accepted
date: 2026-12-27
decision-makers: Codex，依据用户要求修复手机走查发现的问题
---

# 手机确认只对看到的那次草稿或审批有效

## Context

vivo 上的合并按钮还显示旧草稿时，电脑已经补了字。旧按钮仍把新增内容一起发出。读取文件的审批也有类似的时间差，等接口返回时，同一个请求编号下的菜单可能已经变化。

## Decision

- 手机普通发送和确认合并都带 `draft: ask`。电脑扣住消息时返回脱敏预览和 `draft_instance`。只有点了这份预览的「一起发」才把标识带回。点重试只重新询问。
- 电脑按当前主机、终端绑定、输入次数和读到的完整草稿确定版本。在写第一个字节前再核对一次。换稿就返回新预览，空框、无法核对或只收到旧的 `draft: join` 时拒绝合并。消息被扣住时保留原请求编号，确认送达后重放不再输入。
- 审批沿用已有的 `wait_instance`。手机核对通知、卡片与当前问题，主机在发出请求前核对等待对象。缺少对应操作标识的通知不提供快捷批准。

## Consequences

手机只保存最多 200 字的脱敏预览及版本。换终端或重试后要重新看草稿。旧电脑没有给出版本时，手机不显示合并按钮，用户可在电脑处理草稿后重试。旧手机未要求检查草稿的普通发送保持原行为。

## Implementation Plan

`crates/fibo-host/src/host/client/typing/draft.rs` 负责文字、带图和排队发送的核对。`mobile/src/store/outbox.ts` 只给原消息保留这次确认。`crates/fibo-host/src/host/http_ask/` 负责接口等待期间的复核。

## Verification

运行 `cargo test -p fibo-host --test remote_drafts`、`cargo test -p fibo-host http_ask`、`cargo test -p fibo-remote --test ops_contract`、`cd mobile && bun test`。真机依照 `chat.heldsend` 和 `push.allow` 验证。

## Alternatives

只比对预览会漏掉脱敏处和第 200 字以后的变化。直接复用请求编号只能识别重放，无法证明内容没变。

## More Information

替代 [12 月 24 日的手机对齐决定](2026-12-24-phone-parity.md) 中无版本的草稿合并。若 CLI 提供原生草稿版本接口，再评估替换终端读框。
