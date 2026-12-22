---
status: accepted
date: 2026-12-22
decision-makers: majiayu000
---
# 工具输出只留在日志里，库里不再存副本；旧副本分批清空

## Context

12-22 本机 `workbench.sqlite` 有 1.36 GB，空闲页只有 112，全是真实数据。来源是回读旧日志（`b1a11ca7`，让 ⌘P 搜到第一次读之前的话）：12-17 晚上库是 73 MB，12-18 换上带回读的版本，第一轮读了 4692 段，当晚 1223 MB。现存记录的文字 764 MB，其中 665 MB 在第一次读的起点之前，是回读读进来的。

最大的一块是 `tool_result` 的文字，499 MB。代码里没有任何查询读它：手机的工具详情、看测试输出都按行里的 `inode`、`offset` 回日志取原文，查询只用这一行的 `call_id`、`exit_code`、时间和位置。搜索只看用户和 Agent 的话，两者合计 31 MB。

## Decision

- `save_records` 写 `tool_result` 时文字留空，行照旧。解析时内存里的记录不变，状态说明仍能引用它。
- 旧库：`reclaim` 每轮先跑 `store::trim`，按 rowid 往后走，一次事务看 250 行，把这一段取出、清掉工具输出、放回表尾，并记下走到哪（旁表 `records_trimmed`）。放回表尾是为了空出整页：原地清空会留下半空的页，文件只降到 1115 MB。中断后接着走；中间退回旧版又写了副本，再升级时也会清掉。随后由原有的增量回收还页。
- WAL 文件大于 16 MB 时截短，拿不到锁就放弃，下一小时再试。12-22 的 195 MB 里在用的约 3 MB，其余是某次大事务撑开后留下的。
- 不删行、不删会话、不按时间清理，和 [11-24](2026-11-24-workspace-retention.md)、[12-02](2026-12-02-forget-removed-logs.md) 一致。
- 布局版本不变：表和列没变，旁表可选，v0.1.4 以来的版本也都不读这段文字。

## Consequences

- 在 12-22 真实库的副本上（1359 MB，24 万份工具输出）：清理 49 秒，还页 9 秒，之后 775 MB。同时每 5 ms 写一次的另一个连接，等待中位 0.1 ms、99 分位 35 ms；清理阶段没有超过 60 ms 的，最长一次 503 ms 出在原有的还页步骤。
- 同一副本前后，4000 多个会话的消息页和工具统计、5406 次工具调用的行、六个搜索词的第一页逐字节相同。搜索五次中位：`mcp-canvas` 159 → 141 ms，「画布」233 → 230 ms，搜不到的词 139 → 131 ms。
- 回读已经做完（剩 0.8 MB 没读），之后只随新对话增长。按 12 月每天约 1.5 万行估，从每天约 33 MB 降到约 19 MB。仍然没有上限。

## Verification

- `cargo test -p fibo-host --lib a_tool_result_is_stored_without_its_output`：`kept_text` 改回原文就失败。
- `cargo test -p fibo-host --lib store::trim`、`store::reclaim`：去掉 `pass` 里的 `trim` 或 `cut_wal`，`a_pass_shrinks_a_database_full_of_tool_output` 失败；放回时改用默认 rowid，`rows_added_after_a_short_table_was_moved_are_still_looked_at` 失败。

## Alternatives

- 回读时不存工具行：回读的游标和手机往上翻共用，读完就不会再读，旧对话的工具次数、改动文件和详情会消失。
- 一次 `VACUUM`：能到 716 MB，但整个过程占着写锁，宿主的写入只等 5 秒。
- 压短 `tool_call`：235 MB 里 166 MB 是 Bash、exec_command 的命令，手机列表要用它起名；其余能省的不到 70 MB。
- 路径换成编号：每行在表和索引里存三到四遍约 114 字节的路径，这是剩下最大的可省项，但旧版读不了，要升布局版本，另议。
- 给总量设上限、按时间删旧对话的工具行：和「不删库」冲突，要用户定。

## More Information

重开条件：有功能要在库里搜或直接显示工具输出。
