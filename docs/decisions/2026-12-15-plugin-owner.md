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

### 2026-12-16 变更只作用于列表中看到的副本

窗口获取安装清单时记下目录身份、清单信息、开关和安装步骤的摘要。用户第一次点安装或更新时就指定预期副本，首次安装要求该插件仍未安装。开关、卸载和撤回失败后的强制重试都带原目标。执行端在安装锁内比对，无法确认或副本变化时说明原因并停止。命令行仍可明确指定旧版，也可预先停用一个尚未安装的插件。

挂接清单只传摘要。旧清单没有摘要，无法用于变更。旧的 `ChangePlugin` 请求缺少目标，新请求不再提供旧后台需要的顶层 `id`，所以混用时不会执行。无需修改磁盘上的插件。验证用 `cargo test -p fibo-core --lib -- plugin::tests market:: protocol::plugins` 和上面的挂接测试。

### 2026-12-16 插件声明和额度读数跟随发布它的后台

首次读取也要记录后台实例和插件修订，修订为零有效。第一次变化、相同修订换后台、挂接切换都能使旧声明失效。旧后台没有修订时只能根据实例更换判断。桥接端每次解析依赖插件的命令前，先取得对应后台的声明，用户无需先打开列表。本机收到挂接电脑的变化时只更新挂接电脑的结果。

Host 按顺序读入并发布插件变化，查目录时不占工作区锁。额度来源和修订一起发布。读盘、转发请求晚到时，只有来源和请求仍在使用，结果才可见。安装和刷新各自回报结果，关闭设置也不取消已提交的刷新。无需修改用户配置或另设采样周期。

验证用 `cargo test -p fibo-host --lib -- quota reload` 和 `cargo test -p fibo-app --features visual-test --bin fibo-app -- quota plugin`。
