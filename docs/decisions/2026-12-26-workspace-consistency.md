---
status: accepted
date: 2026-12-26
decision-makers: Fibo 项目维护者
---

# 同一范围内，每项状态判断有明确来源，操作只影响原对象

## Context

置顶行显示的时间和排列顺序曾经各取一个时间。另一个更危险的例子是切换布局后，列表属于 B，新建按钮仍指向 A。只检查每个入口内部的计数，发现不了这两种错误。

## Decision

按同一台机器、同一工作区快照、同一时刻和筛选范围，分别检查 **有谁、顺序、数量、选中项、点击目标和最终副作用**。一次只验证一项承诺。行为通过、共享实现、真机验证分别记录。一个入口缺少证据时，不能用其他入口的结果代替。

| 场景 | 谁作决定 | 用什么反例验证 |
|---|---|---|
| 置顶与历史 | 核心会话行的时间，侧栏先限空间再截断。置顶在各机器内从新到旧，运行中按本轮起点，时间相同按快照行序倒排 | 固定顺序与时间相反，同秒，其他空间的历史挤满上限 |
| 新建和更多 | 窗口在布局切换时撤掉已不适用的筛选，点击前核对原主机实例 | A、B 有同名空间，回到 B，过期按钮不能启动。第 101 行仍可从鸟瞰找到 |
| 状态、提问与计数 | 核心 status 与工作区决定是否需处理。桌面把首问信任、审核和会话按目标去重。看板按在线来源计数 | 验收加提问只算一次，静音后可展开处理，全局不响。离线副本不计入在线数 |
| 搜索、通知、返回 | 导航保留原机器、预览和底下的标签页。搜索结果属于发起搜索的工作区 | 同别名机器重连、旧终端复用、旧结果迟到。关闭恢复的预览应回到原标签页 |
| 稍后再看、一起完成 | 表单保留打开时的对象和版本。主机提交时检查原决定和关联 | 两个窗口修改同一项，重开、解绑或替换主机后再提交。无关更新不打断编辑 |
| 完成与关闭终端 | 主机确认待办完成后，才按原请求逐个检查待办版本、关联会话自己的结局版本、执行实例、轮次、输入和后台工作。由父待办关闭的会话提供待办入口 | 拒绝、重复回执、完成后重开再完成、单独修改关联会话，核对原进程是否仍存活 |
| 手机列表与跳转 | 主机向手机提供状态、到期和可用目标。待办按需要处理的顺序选择可打开的目标 | 后台提问优先于在线验收，缺少该目标时选择可用项。仅剩历史时搜索仍限原空间 |

## Consequences

后台等待可以显示在运行组，同时协议阶段为 idle。待验收计入待处理，不能算报错。混排仍保留机器分组。手机与核心的待办优先级仍分别实现，CI 用同一批数据核对同等紧急度下的顺序。旧主机缺少版本或确认信息时，不自动关闭终端。旧主机未提供的到期信息无法由手机补出。

## Implementation Plan

规则改在 `fibo-core` 的 status、sidebar 和工作区编辑函数。主机在 `host/client/edit.rs` 和 `remote/list.rs` 处理写入及读取。窗口复用 workbench 的侧栏、看板、导航和 requests。手机沿用 remote 和 ui 的列表函数。新入口先用既有样例核对，再为独有的交互补测试。避免从图标、文案或行号反推状态和目标。

## Verification

在已完成 bootstrap 和 mobile 依赖安装的工作树运行。跨端检查将主机实际序列化的列表交给 Bun，在 Linux CI 的步骤摘要中列出每个样例，失败时列出差异。

```sh
export MOORING_LANG=zh
cargo test -p fibo-core --test one_owner --test guard
cargo test -p fibo-host --test managed_session todo_close::
cargo test -p fibo-app --features visual-test --bin fibo-app
FIBO_SCOPE_SEED=9 cargo test -p fibo-app --features visual-test --bin fibo-app switch_refresh_replay -- --nocapture
cargo test -p fibo-host --bin fibo remote::consistency_tests::host_and_phone -- --ignored --exact --nocapture
(cd mobile && bun test && bun run typecheck)
```

种子 9 的第 31 步曾在 B 的列表保留 A 的操作。测试默认跑 32 组各 32 步，失败时按日志重放。真实设备走查另见 [手机清单](../phone-app/walkthrough.md)。

## Alternatives

采用版本比较、请求身份和确定性重放。沿用当前主机与存储，不引入 etcd、另一份状态库或单独的规则配置。仅比较两个消费者也可能一起出错，所以保留固定预期和可撤回修复的回归样例。

## More Information

延续[操作目标](2026-12-16-action-targets.md)、[回执](2026-12-16-request-intent.md)与[侧栏归属](2026-12-15-sidebar-owner.md)。跨语言排序出现实际分歧时再评估由主机直接给出优先级。随机场景若无法重放或显著拖慢检查，保留缩减的确定性用例，停止扩展。
