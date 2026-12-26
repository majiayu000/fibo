---
status: accepted
date: 2026-12-15
decision-makers: Codex
---

# 侧栏按对象所属电脑执行同一套操作

## Context

同一个窗口的左边列着几台电脑，右边一次只显示一个工作台。用户在本机点「＋」会进入新对话，在另一台电脑上却要先填名称，原来的鸟瞰还在。此前已统一创建完成后的页面，但两边仍有两套创建流程、筛选状态和菜单。「目录」还另画了一遍另一台电脑的会话。

## Decision

- 侧栏保留一份选中的空间，使用电脑别名和空间 ID 确定目标。本窗口保存输入框、菜单和删除确认。后台返回空间后才聚焦名字，已切换目标时放弃这次聚焦。
- 空间按钮、会话菜单、按目录和按时间分组共用实现。操作指明了对象时交给对象所属的工作台。搜索、设置等没有指定对象的命令跟随右边显示的工作台。鸟瞰里的筛选和实际进入空间是两个操作。
- 工作台各自保管会话、目录、可运行的命令和主机连接。选本地路径可以用访达，选另一台电脑的路径由那台后台列举。判断能否找到 Agent 时通过同一个只读请求询问所属后台。客户端不传脚本。

## Consequences

即使两台电脑上有相同的空间 ID、目录或会话名，也能分别操作。连接失效时保留上次列表，清掉失效的编辑入口。旧后台不能回答 `AgentCommands` 时安装情况未知，仍允许尝试启动。已有工作区不需要迁移。这里不做跨电脑数据同步，也不要求两台电脑安装相同工具。

## Implementation Plan

`sidebar_machines.rs` 根据稳定的电脑别名查找目标，`on_sidebar_owner` 执行操作。`sidebar/space_edit.rs`、`sidebar/space_menu.rs` 和 `sidebar_list/session_menu.rs` 只保留一套事件处理。新增布局调用现有空间按钮和会话分组。命令检测使用 `host/client.rs` 和平台层已有的登录 shell 超时处理，在工作区锁外执行。

## Verification

```sh
cargo test -p fibo-app same_id_on_another_machine_selects_instead_of_cancelling
cargo build --locked -p fibo-host -p fibo-app --features fibo-app/visual-test
bash scripts/hosts-evidence.sh
MOORING_EVIDENCE_PEEK=on bash scripts/remote-sidebar-evidence.sh
MOORING_EVIDENCE_PEEK=off bash scripts/remote-sidebar-evidence.sh
MOORING_UNLINKED_CLICK_EVIDENCE=1 bash scripts/remote-sidebar-evidence.sh
```

双后台脚本让两个登录环境分别只能识别 Claude 和 Codex。对两边重复新建、取消命名、改名、搁置、恢复和删除。另一台放置同 ID 的对照空间，验证它没有被改动。侧栏脚本另查等待答复时的关闭确认、跳转和断线。

## Alternatives

- 单独修正远端新建后的跳转仍会留下两套输入和取消规则。
- 另建一套本地与远端策略接口会重复工作台已有的主机连接和操作。沿用现有工作台，只有访问目标资源的步骤需要知道电脑。

## More Information

补充 [操作跟随工作台](2026-12-13-workbench-command-owner.md)。更新 [电脑下面是空间](2026-11-07-machines-hold-spaces.md) 关于单空间可见性和远端搁置的决定。若以后接入只提供摘要、没有完整工作台的只读连接，再核对其可用操作。

## 2026-12-26　按所属主机选择和启动 Agent

只知道命令名无法区分两台电脑上同名 Agent 的启动参数。挂接窗口从所属后台读取候选和启动命令。旧后台无法提供这些信息时提示更新，停止这次启动。见[跨电脑操作的原目标](2026-12-26-workbench-targets.md)。
