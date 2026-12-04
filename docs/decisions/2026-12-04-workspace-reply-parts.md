---
status: accepted
date: 2026-12-04
decision-makers: Codex
---

# 大工作区回复分帧

## Context

原生协议的单帧上限是 16 MiB。发行版用 5,000 条合成近期会话回复约 8.4 MB JSON。10,000 条会话已经索引成功时，本机 Host 仍因单帧超限断开，桌面启动与读取整份工作区的入口会收不到回复。

## Decision

启动问候里的 `split_workspace` 让接收方声明可读分帧回复。Host 只在需要时把单个工作区快照或增量的 JSON 拆开，每个中间帧完整填满，最后用控制帧收尾。收到完整 JSON 后再应用工作区，因此分帧过程中工作区有更新也不会拼出混合版本。

## Consequences

普通控制回复保持现有帧格式。旧客户端仍读单帧，旧 Host 也继续回答新客户端发送的问候。每帧仍至多 16 MiB，新路径的工作区 JSON 至多 64 MiB。途中断开按原有交付规则重读快照或重取同一操作的回执。

## Implementation Plan

分帧由 Core 协议实现。Host 的请求回复入口和 Core RPC 接入，小包及终端协议沿用现有编码。挂接远机启动入口使用同样的问候与接收规则。

## Verification

`cargo test --release -p fibo-core --lib protocol::large_reply` 核对混版问候、完整回读、后一条回复、截断和不完整分块。隔离 Host 夹具覆盖整份快照与没有基线的增量，使用相同数据分别读新旧二进制。

## Alternatives

调高每帧上限会让所有帧类型和旧端接收约束产生分歧。按请求分页则要保存多个请求共用的快照与游标。分帧继续使用现有的一次请求、一次快照。

## More Information

若大快照的首屏延迟或内存继续成为瓶颈，先量启动真正依赖的字段，再决定是否拆分首屏投影。
