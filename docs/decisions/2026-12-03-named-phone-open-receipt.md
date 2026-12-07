---
status: accepted
date: 2026-12-03
decision-makers: majiayu000
---

# 手机开工回执由宿主随标签一起保存

## 背景

手机第一次开工已经启动 PTY，重连接着重发时，桌面可能已修改待办。旧桥会按新待办拼命令，于是同一开工请求收到了「参数不同」，宿主实际保留了原 PTY。

## 决定

具名开工沿用宿主的一天请求回执。回执按认证配对的 ID 和请求 ID 查找，独立于本机 stdio 调用方。只对客户端显式给出的七项输入取指纹。在终端和标签提交的同一次 SQLite 事务内，记下指纹和终端 ID。

重发先查回执。请求内容一致就返回终端当前所在标签，内容变化就拒绝。标签关闭后给出已无窗格的结果。首次执行仍按当前待办和目录启动，并在持有工作区锁时复核回执，防止两个连接同时创建标签。

旧桥仍可用原有启动请求。新桥只在宿主明确拒绝新的只读查询类型时走旧协议。升级前已经启动的终端仍按原参数验证。已有成功的终端在升级后先以原始参数重放一次，即可写入回执。

## 验证

- `cargo test -p fibo-host --test remote_open_start named_open_replays_the_original_terminal_after_the_todo_is_edited` 覆盖改待办、切连接、换标签、关闭与显式参数变化。
- `cargo test -p fibo-host --test remote_open_transaction` 覆盖 SQLite 拒写后终端和回执一同回滚。
- `cargo test -p fibo-host --test managed_session named_opens_are_owned_by_the_authenticated_pairing_across_connections` 走实际环回中继，检查两个配对的原进程和标签。

## 重新评估条件

若回执与标签能分别落地，或者同一配对的同一请求能再启动一次，重新打开本决定。仅凭生成的终端名无法区分显式输入变化和待办内容变化。
