---
status: accepted
date: 2026-12-26
decision-makers: Fibo
---

# 远程新建在同一条连接上完成，首字等写权

## Context

普通新标签和分屏曾逐步询问目录、启动、安放、接入。即使复用一条连接，用户仍要等多次往返。分别测量从触发到窗口收字、收到 READY、远端回显。首项目标为 100 毫秒以内。若有错发、额外执行、失焦后补发或重复创建，即使更快也放弃。

## Decision

可见远端预留一条已核对实例的独立连接。请求到来时直接取走，未就绪就新连，不排队。后台只读连接留给工作区、目录、消息和改动查询。

普通远程新建用 OpenTerminal。Host 先按原请求查回执，再读源目录、启动和安放。成功发回工作区后同一连接直接给出 Attached 和屏幕。重放须匹配原请求且终端仍在原标签，不抢已有写权。增量基准失效时另走只读连接补工作区。

等待中的窗格沿用同一个输入焦点，仅收已提交的普通文字。只有原实例、原焦点、首个可写屏幕齐备才发送一次。回车须就绪后重新按。切走、拒写或掉线会丢弃暂存。关闭等待中的窗格不会撤销已经送达 Host 的创建。

已有远端窗格用 WatchPane 旁观，用户实际输入或明确接管时再在同一流上申请写权。普通 Watch 不可申请。命令、恢复、任务和工作树各自保留原有授权边界。

## Consequences

先更新远端 Host 再用新版桌面。旧 Host 不认识 OpenTerminal 和 WatchPane，会明确拒绝。每个可见远端多一条空闲连接，连续创建可能来不及补充。网络往返仍决定远端真正就绪和回显的下限。

## Implementation Plan

入口在 workbench/launch_slot.rs、host/store.rs 和 attach/launch.rs。Host 经 host/client/launch/desktop.rs 核定位置，host/brief.rs 只在成功回执后切流。terminal/pane_opening.rs 和 connection/claim.rs 分开处理新旧窗格。新建请求交给 Host 后不再从桌面发送第二次 Attach。

## Verification

- `cargo test -p fibo-host --test remote_open_transaction`
- `cargo test -p fibo-host --test managed_session -- a_desktop_pane_claims`
- `cargo test -p fibo-app --features visual-test --bin fibo-app -- host::store_launch_tests terminal::pane:: workbench::launch_slot::tests attach::launch`
- `cargo test -p fibo-core --lib -- delivery::`

## Alternatives

借用共用读池会让长驻终端占用刷新通道。焦点变化自动抢写可能改掉另一台电脑上的终端尺寸。预先在后台启动 Shell 会在用户没操作时引入进程和目录副作用。

## More Information

参见 [跨机器的同一窗口](2026-11-15-one-ui-many-hosts.md)。若预热带来长尾等待或路由变更后取到了旧实例，重新评估预留连接的生命周期。
