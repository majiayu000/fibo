---
status: accepted
date: 2026-12-16
decision-makers: Codex
---

# 回执只确认原操作

## Context

一台手机用同一个请求号先后提交两条不同的待办，第二条曾拿到第一条的成功。另一个例子更危险。若第一笔是已保存布局、尚未停完进程的关闭，第二笔还可能接着关原终端。仅凭请求号无法证明用户想重试哪一笔。

## Decision

沿用 [原有回执](../request-envelope/spec.md)。在同一运行目录内，先按调用方和请求号找原记录，再核对操作及参数。命中后只返回原结果，或继续同一笔关闭的剩余步骤。改了目标、原版本、操作或内容，一律说明冲突，不执行也不改原记录。权限、配对及协议检查仍在读取回执之前。

- 工作区编辑与回执在同一事务提交。业务拒绝也有原结果。目录读取报错、存储失败等沿用原错误路径。
- 输入先登记开始，最后一个字节送达后仍需结算。已开始但没有结果时保留未知。只有确定尚未输入的 `NotTyped` 可以撤掉登记。旧手机的分步输入只允许核对原内容，不允许从第一步重来。
- 布局已保存、进程尚未停完时，只按原关闭记录继续。主动交接时，等输入、子任务汇报和已开始的 worktree 创建结算，超时保留原 Host。

## Implementation Plan

`store/requests.rs` 在现有 `requests` 上附加 `request_intents`。它只存 SHA-256 摘要，由原回执的外键控制删除，不另记状态、时间或用户正文。摘要覆盖带操作名的类型化参数。手机待办编号、默认 Agent 和一小时后的确切时刻只在首次接受时确定。启动继续使用 [显式输入指纹](2026-12-03-named-phone-open-receipt.md)。后续若调整参数序列化，须核对保留期内的旧摘要，无法证明一致时拒绝重放。

结算更新原行，不替换整行。清理仍在写新记录时进行，超过一天不保证能找回原结果。手动核对前不要替未知操作换号。

## Consequences

[布局版本](2026-12-02-workspace-schema-version.md) 仍为 1。候选 Host 在交接确认前只读，原表仍可由旧版本读取。旧回执不补猜摘要。能比对旧启动指纹时可取回原终端，其余无法证明的回执提示核对，未决 worktree 继续按中断处理。旧 Host 不认识新的手机记待办、相对提醒和输入查询请求，需要一起更新。回退到旧 Host 会恢复其仅按号查询通用回执的行为。

## Verification

```sh
cargo test -p fibo-host --lib -- store::requests store::schema_tests client::once client::launch client::edit
cargo test -p fibo-host --test request_receipts --test remote_todos --test remote_typing --test remote_v2_gaps
```

用本机调试构建与 `d5e39396` 交替跑 8 轮。每轮预热 256 次，再通过 Host 对同一空间切换静音 2,048 次，每笔立即重放一次。写入 p99 的配对差值中位数为 +0.105 ms，重放为 +0.080 ms。2,304 条回执的数据库页总大小增加 200,704 字节。该夹具只测这条 SQLite 路径。

## Alternatives

全局工作区版本会把其他终端的活动也当成冲突。根据当前工作区还原旧操作会把换过的默认值算进原意图。用 `REPLACE` 结算会级联删掉目标和摘要。

## More Information

见[原目标规则](2026-12-16-action-targets.md)。若同负载下写入 p99 持续增加 5 ms，重新评估摘要与索引成本。
