---
status: accepted
date: 2026-12-15
decision-makers: majiayu000
---

# 「已安装」和插件操作跟随设置窗口里的电脑

## Context

用户要求消除本机与 Agent OS 之间的操作差异。[12-10 的决定](2026-12-10-install-plugin-where-window-shows.md)让安装跟随工作台，管理仍指向本机。同一个插件在两边都装着时，远端页的开关会改掉本机。

## Decision

打开设置时记住工作台的电脑和后台实例。「发现」、已安装数量、开关和详情使用这台电脑的清单。安装、确认、更新、停用、启用、卸载和重新读取都发给它。连接中断或实例被替换时显示错误，重新打开设置才能管理新实例。

## Consequences

继续由插件所在的后台执行安装和卸载步骤，沿用确认和撤回失败的处理。远端只返回展示所需的清单字段。密钥、选项值、运行记录和本机专属的动画编辑器留在各自的电脑上。后台不支持操作时提示更新。

## Implementation Plan

`workbench/settings/plugins` 共用列表和操作入口。`delivery::attempt_on` 在发送请求的同一条连接上核对实例。`host/client/plugins.rs` 通过现有的插件函数修改并重载。

## Verification

- `cargo test -p fibo-host --test declared_agent install_here`
- `cargo test -p fibo-app settings::plugins::machine`
- `cargo test -p fibo-core a_reused_socket_never_receives_the_old_windows_decision`

## Alternatives

把两台电脑的清单混在一页需要给每个操作再选一次目标。仅在操作时查找转发地址会在断线后丢失归属。

## More Information

若要远程编辑插件选项，需另行决定哪些值可以离开插件所在的电脑。
