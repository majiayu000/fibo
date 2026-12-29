---
status: accepted
date: 2026-12-29
decision-makers: majiayu000
---
# 重启后，没有东西可接着做的标签由 host 收掉

## Context

host 重启（电脑重启、后台被杀、交接失败）后，终端进程都没了，标签全部留着。用户 12-29 问「怎么会开非常多的额外的终端呢」：131 个标签里 92 个没有进程，46 个是空 shell，另有 25 个的对话早标了完成。留下来的对话标签又都叫「zsh」，因为标签名只看 `current` 的会话，重启会把它清掉。关掉一个标签落到旁边的旧标签上，还会当场起一个 shell。

## Decision

- host 启动时收掉没有东西可接着做的标签，规则只在 `Workspace::close_dead_tabs`：标签里每个终端都已中断，而且要么是空 shell，要么它的对话已经「做完了」。更早那次重启留下的也一起收。
- 整个标签一起留或一起走。里面只要有一个没做完的对话，旁边的空 shell 和分屏都不动。
- 三种不收：用户自己起过名字的，挂着没关的待办的，总管的（它自己换掉旧标签）。`fibo split` / `run` 开的旁屏只忽略默认标题。改成自己的名字后，重启也保留整个旁屏。
- 留下的标签叫对话的名字。
- 关掉一个标签后落到的旧标签不自动启动，等用户点标签、点侧栏那行或点窗格里的按钮。直接切到旧标签仍然自动恢复。

不做：删会话、改结局。对话仍在侧栏里，点它会在新标签里恢复。

## Consequences

- 重启后空 shell 所在的目录和分屏位置不再保留，用户 12-29 知道并同意。
- 后台中途被杀时，窗口正显示的空 shell 也会被收走，窗口落到旁边的标签上。

## Implementation Plan

- `crates/fibo-core/src/model/dead_tabs.rs`：规则，和「丢失的终端要接哪个对话」的唯一判断 `lost_conversation`。
- `crates/fibo-host/src/store/startup.rs`：启动时在同一个事务里收，日志记一行数量。
- `crates/fibo-app/src/workbench/pane_sync.rs`：`resuming.held` 是关标签落到的那个旧标签。新增「替用户换到另一个标签」的路时要设它。
- 避免：在窗口里另写一份「这个标签还有没有用」。

## Verification

- `cargo test -p fibo-core --lib dead_tabs`
- `cargo test -p fibo-host --lib a_restart_closes_the_tabs_with_nothing_to_pick_up`
- `cargo test -p fibo-app --lib interrupted_tests`
- `MOORING_RESUME_EVIDENCE=1`：真实 host 被杀后重开，逐步截图（见 `resume_evidence.rs` 开头）。

## Alternatives

- 只改名字、不收标签：名字对了，46 个空 shell 还在。
- 空 shell 留着但不自动启动：标签栏还是那么长，留着的只是一个目录。
- 按时间收（满 N 天）：重启当天正是最乱的时候。

## More Information

重开条件：用户重启后找不回某个 shell 的目录，并说需要它。
