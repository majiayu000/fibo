---
status: superseded by 2026-12-15-plugin-owner.md
date: 2026-12-10
decision-makers: majiayu000
---

# 挂接窗口里装插件，装到窗口看的那台电脑

## Context

todo `5aebd283`：在 apple 的窗口挂接 agentos，右下角说「没有装 claudequota」，在插件页装了还是没有：插件装进了 apple 的 `~/.config/fibo/plugins`，额度却是 agentos 的后台读它自己的插件（`Request::Quotas`）。

#785（`d0d42149`）只把这件事写在页面上，让用户去 agentos 的终端敲 `fibo plugins install`，并把「经 ssh 在那台装」否了：理由是这让一个窗口往别的电脑上放会运行命令的插件，算安全和产品决定，留给用户。

2026-12-10 用户对这一项回复「全部按建议」，建议是：窗口挂接的是哪台就装到哪台，用户不该去另一台的终端里敲命令（面向用户的功能要能在 App 里做）。

## Decision

- 原生协议加两个请求：`Plugins`（列出这台装了哪些插件）和 `InstallPlugin { id, version, confirmed }`（照 `fibo plugins install <id>@<version>` 在这台装，装完重新加载插件）。走挂接用的那条连接，ssh 和中继都能用；不用 `Host::run`，它经中继不可用。
- 要问的插件（会运行命令，或更新多了要运行的东西），未确认时那台回 `PluginInstall::Ask`，带的是**那台**算出来的说明（和它已装的版本比），窗口照常显示「确认安装」，确认后再发一次 `confirmed: true`。
- 版本先在那台自带的目录里找，找不到再取远程目录：窗口可能比那台新。
- 旧版 host 不认识这两个请求，回 `unsupported or invalid request`；页面改说「{host} 上的 Fibo 太旧……先更新」，不显示协议原文。

**不做（这一步）：** 卸载、开关和插件选项仍改这台电脑的，页面在挂接窗口里写明；「已安装」仍列这台的。窗口自己的插件（主题、完成动画）装到那台没有用，也照样装到那台：规则只有一条，「窗口看的是哪台就装到哪台」。

## Consequences

- 安全：挂接只给完全控制（ssh，或中继上 `role == full` 的电脑，见 [11-27](2026-11-27-computers-over-relay.md)），这条连接本来就能在那台开终端、跑任何命令；装插件没有多给权限。要问的插件仍先问。
- 看到额度：装完窗口让下一帧就重新问那台的 `Quotas`，不等 30 秒的周期。

## Implementation Plan

- `crates/fibo-core/src/protocol/{request.rs,plugins.rs}`、`protocol.rs` 的 `Reply`。
- `crates/fibo-host/src/host/client/plugins.rs`（`ReloadPlugins` 也挪到这里共用）。
- `crates/fibo-app/src/workbench/settings/plugins/machine.rs`（`install_there`、`Confirm`、页面说明），`actions.rs` 的安装入口。

## Verification

- `cargo test -p fibo-host --test declared_agent install_here`
- `cargo test -p fibo-app workbench::settings::plugins::machine`

## Alternatives

- 经 ssh 跑 `fibo plugins install … --yes`（#785 否掉的那条）：中继连的电脑用不了，确认说明也只能在这台算。
- 把整页（卸载、开关、选项、已安装）都改成读写那台：工作量是整页，先做用户碰到的安装。重开条件：有人在挂接窗口里要卸载或开关那台的插件。

## More Information

推翻 #785 `Rejected:` 的一半（安装那部分）；来源会话见提交的 `Agent-Session`。

2026-12-15 用户要求把开关和卸载也交给插件所在的电脑。[新决定](2026-12-15-plugin-owner.md)保留安装和确认规则，替换「不做」里的管理范围。
