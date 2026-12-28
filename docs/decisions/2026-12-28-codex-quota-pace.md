---
status: accepted
date: 2026-12-28
---

# Codex 周额度看账号涨幅，主对话按本机 Token 排序

## Context

同一个账号可以从多台电脑发请求。一条主对话也可能同时带着多个子线程。Codex 的 `token_count` 给出账号额度快照和线程用量，没有把账号额度拆到各条对话。

## Decision

在桌面底栏保留原有额度读数。在最近 30 个完整分钟内，同一账号、同一周窗口的首尾有效读数相差至少 5 个百分点且用量上升时，加一个提示。两个分钟各取中位数，偶数个读数取中间靠下的值。重置时间允许相差 5 秒。账号未知、周窗口已重置或只有一个采样分钟时不猜涨幅。

点「额度」可看同一时段内本机有记录的前三条主对话。按未缓存输入加输出算占比，推理已计入输出。沿明确的父子关系归到最上层。找不到可见主对话的用量保留在分母里。子线程数表示这段时间有贡献的线程数。点击主对话只定位已有终端或打开会话卡。

## Consequences

排名只帮助定位，不能据此分摊官方额度。其他电脑、未索引日志和缺少周读数的请求可能造成差异。只有读数的时间相同或账号相同都不足以跨周期合并。线程创建后若中途切换登录账号，日志头未必反映该变化。提示随窗口滑动消失，不推送通知，也不暂停任务。

## Implementation Plan

`fibo-host/src/agents/codex.rs` 沿用日志索引，在累计量增长时才接收本次用量。已有索引收到追加记录时只需读一次文件头。会话卡保留账号的比较值、累计量和最多 31 个分钟桶，包含尚未结束的当前分钟。`fibo-core/src/quota/pace.rs` 按提供当前额度的工作区汇总，`fibo-app/src/workbench/statusbar/pace.rs` 复用已有的会话定位。

## Verification

- `cargo test -p fibo-core --lib quota::pace`
- `cargo test -p fibo-host --lib quota_pace`
- `cargo test -p fibo-app --features visual-test --bin fibo-app quota_pace_click`
- 用 `MOORING_FIXTURE_CODEX_CHILDREN=quota` 渲染 `StatusQuota`，合成样例应显示 25% → 31%，首行含三个子线程，占 80%。

## Alternatives

逐条累加累计量会重复计算历史。直接比较任意两次回报会把恢复会话时重发的旧读数放大成突增。渲染时扫描原始日志也会拖慢窗口。

## More Information

5 个百分点是初始提醒阈值。若 Codex 提供逐请求的额度或账号归属，再重新评估这两种统计的关系。
