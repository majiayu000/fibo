---
status: accepted
date: 2026-12-15
decision-makers: Codex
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

### 2026-12-16 安装确认跟随原来的包和替换内容

窗口保留用户选中的版本、文件摘要、发布者和权限。挂接时，目标后台先核对包摘要，再按自己的安装目录生成说明。需要确认时，窗口把后台随说明返回的摘要原样带回。确认期间换了版本、开关、权限或将丢失的文件，当前操作停止，窗口说明原因。其他插件的变化不影响这次确认。

本机、挂接后台和命令行共用 `Prepared::commit`。它在安装锁内检查暂存包，重新核对要替换的目录及安装说明。停用插件更新后仍停用。重读失败时保留原操作的结果和错误，用户可以单独重读。

[12-10 决定](2026-12-10-install-plugin-where-window-shows.md)里的 `confirmed: bool` 已由必填包摘要和按需提供的确认摘要取代。旧窗口缺包摘要，旧后台需要原来的布尔值，两种混用都在解析请求时明确拒绝安装。更新版本较旧的一端后重新选择即可。已有插件、开关和安装恢复记录沿用原格式。

可用 `cargo test -p fibo-core --lib -- market:: protocol::plugins` 和上面的挂接、设置页测试复核。
