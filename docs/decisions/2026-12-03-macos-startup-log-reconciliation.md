---
status: accepted
date: 2026-12-03
decision-makers: majiayu000
---

# macOS 宿主启动校对已有日志索引

## Context

macOS FSEvents 可以报告历史回放结束，同时漏掉宿主停机期间写完的日志。真实 Release 在 16 次首次重启中有 3 次出现这一状态。后续普通事件仍可推进游标，届时按新游标回放会跳过较早遗漏。另一次启动从原游标找回文件的事实只能证明故障存在。Apple 将持久历史视为参考信号。 [FSEvents 持久事件与文件元数据](https://developer.apple.com/library/archive/documentation/Darwin/Conceptual/FSEvents_ProgGuide/UsingtheFSEventsFramework/UsingtheFSEventsFramework.html)

## Decision

macOS 已有索引的宿主进程，在装好实时监听后，对当前配置的 Agent 日志根执行一次校对。复用现有持久补查工作列表、日志偏移和删除规则。读取已有缓存的请求可以使用存量索引。完成文件校对和工作区投影，再报告识别健康。新的索引沿首次导入，工作期间沿原事件订阅与故障补查。校对期间保留原实时监听，避免延后接收新写入。校对不人为推进或重置日志游标。

## Consequences

已有索引的 macOS 暖启会读取配置内的目录和文件元数据一次。完整且未变化的已索引文件可由现有元数据与保存游标判断，正文不必重读。稳态仍由事件驱动。当前工作区库原样读取，无新增索引格式。校对未完成时，识别保持启动校对或中断状态。

## Implementation Plan

`Index::initialize_subscription` 一次取得持久游标和已有索引标记。`start_subscription` 装好监听后在首次调用 `load_log_index_after_watch` 跑校对。目录遍历复用 `Recovery`。结束时合并投影，再发布健康。

## Verification

`cargo test -p fibo-host --lib startup_checks_for_missed_logs_even_after_a_later_event_advances_the_cursor` 在已经推进持久游标后读回漏掉的深层日志和正常文件，且只读新增正文。实际 Release 对照主动滤掉目标文件及父目录通知，保留历史结束标记和以后另一日志的事件。还应测有现存大索引的启动时间和稳定后的 I/O。

## Alternatives

FullHistory 与同步刷新在相同机器都实测仍漏。保留第一个实时监听、三秒后从原游标补放也有未恢复实例。按根目录时间戳或最近日期过滤无法发现任意已有深层目录中的变更。

## More Information

重开条件为，可靠校对在较大日志库超出可接受启动成本，或原生接口提供可验证的历史完整边界。稳定运行期间事件路径仍是日常索引更新入口。
