---
status: accepted
date: 2026-12-12
decision-makers: Codex
---

# 原生和远端协议共用 Core 数据类型，外部工具交给平台

## Context

[#524](https://github.com/majiayu000/fibo/issues/524) 提到 Core 为了子 Agent 类型依赖手机协议。原生审批、Git 改动回复、手机和桌面共用的会话卡片也用了同一批类型。中继单独打包，没有桌面端和终端依赖。

插件安装、卸载、额度和装饰在窗口与宿主都会用到。Core 原本还会启动 curl、插件子进程和登录 shell，构造 Git 命令，并选择钥匙串地址。

## Decision

`crates/fibo-core/types` 是仅依赖 serde 和 serde_json 的 `fibo-core-types`。Core 和 Remote 都引用它。Remote 继续导出原来的模块和类型，卡片计算、状态词、工作流收尾和本地化错误仍由 Core 定义。中继构建只增加这个子目录。

`fibo-platform::process` 统一构造 Git 命令、启动和回收插件进程组、查询并缓存登录 PATH、下载目录和插件文件。`fibo-platform::keychain` 选择隔离钥匙串和沿用的服务名。Core 的现有入口保留，测试替身仍拦在接触钥匙串之前。

## Consequences

旧 host 的 JSON、工作流子记录、插件配置和钥匙串条目无需迁移。协议号不变。目录下载沿用 PATH 查找和用户的 curl 配置。地址前使用 `--` 防止把地址当选项，首个地址允许 HTTPS 和本地文件，重定向只允许 HTTPS。

Core 仍维护跨调用的领域状态，包括插件注册表、额度快照和规则匹配记录。它仍调度额度轮询、未命中规则的异步记录和减少动效查询，并通过平台接口访问文件和本地 IPC。把额度合并规则或插件重载状态放进操作系统层会让该层反向认识领域模型。

## Implementation Plan

新增共用字段时只在 types 中定义一次，补旧版本缺字段的样本。新增仅远程使用的操作或消息仍放在 Remote。修改共用包路径时同步修改中继的 Dockerfile 和 Dockerfile.dockerignore，并单独构建中继。

插件命令由平台在应用插件环境后统一设置 Git 保护项。超时、退出状态、输出上限和保留后台进程的选择沿用原约定。

## Verification

- `cargo test -p fibo-core --test dependency_boundary --test no_console` 检查依赖方向与工具调用位置。
- `cargo test -p fibo-core -p fibo-remote -p fibo-platform --lib` 覆盖消息兼容、离线目录、子进程、Git 和钥匙串地址。
- `cargo test -p fibo-remote --test vectors` 检查跨语言向量。
- `docker build -f crates/fibo-relay/Dockerfile -t fibo-relay:check .` 验证独立构建上下文。

## Alternatives

让 Remote 依赖整个 Core 会把平台和桌面工作区的依赖带进中继。维护两份结构体再互相转换，容易在新增可选字段时造成端间分歧。只把命令执行移进宿主则会要求本来离线可用的窗口先连接宿主。

## More Information

当插件运行只剩一个执行者，或准备按工作区隔离额度与配置读数时，重新评估这些状态的生命周期。卡片归属沿用[一个窗口只有一套界面](2026-11-15-one-ui-many-hosts.md)的决定。
