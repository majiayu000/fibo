---
status: accepted
date: 2026-12-02
decision-makers: majiayu000
---
# 日志删了，它在库里的行全清；旧版留下的，host 启动时按同一条规则清

## Context

#607：旧版看到日志不在了，只删 `log_files` 一行。同一路径在 `session_content`（卡片和解析状态）、`session_records`（用户和助手的原文，8 KiB 以内原样的工具参数）、`subagent_links`、`log_backfill`、`log_generations` 里的行一直留在 `workbench.sqlite`，库只增不减。用户为清掉误贴的密钥删了 transcript，库里还有原文。

#663 定了删除规则：确认删除才删（路径上没有普通文件，它所在的日志根目录在），六张表在同一事务里清，读取按 `log_files` 的归属过滤。旧库里已经留下的行它没有清，两个提交的 `Rejected:` 都写了「不清扫历史残留」，理由只是不扩大那次改动，留给 #607 跟踪。

## Decision

- 不是有意保留。日志确认删除，它在六张表里的行全清（`Index::delete_log`）。
- 旧版留下的行：`log_files` 里没有这个路径，读取早已够不到。host 每次起日志订阅，`bootstrap` 走完目录后逐个看这些路径，确认删除的交给 `delete_log`，和当场看到删除一样，之后由 `apply_removals` 让工作区放开这个路径。
- 找这些路径只看每个日志一行的四张表，不扫 `session_records`：记录总是和卡片同时或在卡片之后写，#663 之前没有哪个版本单独删过卡片，所以有残留记录的路径一定有残留卡片。
- 不删：文件还在的（旧版在根目录暂时不在时也会丢掉 `log_files` 行）；根目录不在的（卷没挂上、目录挪走了）；查不了的（权限之类的错误是「不知道」，不是「没有」）。留着，下次启动再看。
- 不做：设置或诊断里的「清除已删对话的记录」；把文件还在的残留重新读进索引（那是修索引，不是删除，文件下次有事件就会重读）。

## Consequences

- 升级后第一次启动清掉旧残留，之后每次起订阅只多四个小查询，没有残留时不写库。合成的大库（3.4 万个日志、200 万条记录，其中 6000 个日志的残留）第一次 2.6 秒，之后 43 ms。
- 被清掉的路径如果还挂在内存里的会话上，这个会话的 transcript 被清空、卡片撤下，结局和名字留着，和 #663 当场看到删除一样。
- 退回 #663 之前的版本：旧版只是多读不到这些行，没有别的影响。

## Implementation Plan

- `crates/fibo-host/src/log_index/deletion.rs`：`KEPT_BY_PATH` 列出按路径存行的表，`delete_log` 和启动清扫共用；`regular_file` 判断路径上还有没有普通文件，文件事件、补扫、启动清扫三处共用。
- `crates/fibo-host/src/log_index.rs`：`bootstrap` 走完目录后调 `forget_left_behind`。
- 避免：新加按路径存行的表时只改 `delete_log` 的语句；把读不到当成已删除；只写记录、不写卡片。

## Verification

- `cargo test -p fibo-host --lib log_index::tests::left_behind`：撤掉 `bootstrap` 里的 `forget_left_behind`，两例失败；把读错误当成文件不在，`a_log_that_cannot_be_checked_keeps_its_rows` 失败；去掉根目录检查，`rows_stay_while_their_log_root_is_away_or_their_file_is_there` 失败。
- 旧版（232738fc）在本机真实 transcript 的克隆上导入、再删掉其中 63 个（含一整个项目目录），写出的库里 `session_records` 有 432 行没有归属。复制一份用这一版启动：清掉 63 个，#607 的核对查询为 0；只剩 3 个文件还在的路径。Claude 根目录挪走时启动，那 35 个 Claude 日志的行都留着，挪回来再启动才清。

## Alternatives

- 只靠读取过滤、不清：#663 之后的状态，原文还在库里，库也只增不减。
- 每次启动也扫 `session_records`：上面的大库每次 5.8 秒（整个主键索引读一遍）；逐路径跳着找冷读也要 2.8 秒。
- 在 `Index::open` 里清：接管时旧 host 还在用同一个库，而且挡在窗口等 host 起来的路上。
- 文件还在的残留也重新读进索引：变成修索引，路径不在任何日志根目录下时也读不了。

## More Information

来源：#607、#663（`1aaccee2`、`e1e6962a` 的 `Rejected:`）。重开条件：又找到只删 `log_files`、不删其余各表的路径，或者有了只写记录不写卡片的路径。
