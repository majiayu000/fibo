---
status: accepted
date: 2026-12-27
decision-makers: Fibo
---

# 在日常窗口连接已有总管

## Context

总管可以在另一个运行目录值守。此时日常窗口的本地工作区可能从未启动过总管。直接展示本地新建页会让用户误以为已有任务消失了，还可能让两个会话同时接单。

## Decision

配置关联后，标题栏「总管」和 ⌘L 进入同一条值守对话，沿用该对话的任务步骤。普通工作区仍使用原来的会话和侧栏。未设置关联时继续使用本机总管。

点步骤或其下方说明，在「进度」顶部展开完整详情。点「去回答」保留提出问题的总管，在输入框上方显示问题。另点「带入题目」才填入任务和步骤名，用户决定何时发送。

## Implementation Plan

- 值守机的日常运行目录下，符号链接 `manager-host` 指向实际值守目录。仅关联自己信任的目录和设备，访问者可以看到工作区并向总管输入。
- 另一台设备在自己的运行目录内建立私有目录 `manager-on-<SSH 主机名>`，并用相对符号链接 `manager-host` 指向这个目录。主机名与 Fibo 已连接的 SSH 主机名一致。建立关联后重新连接。
- `attach/supervisor.rs` 在同一 SSH 连接上转发额外的 Unix 套接字。常规工作区身份核对通过后再公布连接。`workbench/hosts/manager.rs` 读取值守工作区，确认总管在运行后复用内嵌视图。

## Consequences

关联离线时提示重试，不启动新的总管。多窗口沿用终端输入权交接。此变更不增加网络监听端口，不改变手机配对，也没有给仅经中继连接的设备增加转发能力。

## Alternatives

在每台机器分别启动总管会分散会话和进度。复制任务快照无法回答原会话的问题。两者都放弃。

## Verification

```sh
cargo test -p fibo-app --features visual-test --bin fibo-app -- workbench::overview::manager only_the_selected_ssh_link_carries_the_running_manager
```

从本地和远端工作区分别进入，核对同一会话、终端和步骤。断开关联目标，确认没有新建入口。未关联时仍可正常开始本机对话。

## More Information

2027-01-02：页面换了样子（[总管这一页](2027-01-02-manager-chat-page.md)），「去回答」和「带入题目」没有了，要你定的直接在输入框上面答，回答仍发给提问的那个会话。关联的规则不变。

沿用[总管和待办步骤](2026-12-25-todo-steps.md)的任务模型。需要支持仅通过中继连接的桌面时，重新评估关联方式。
