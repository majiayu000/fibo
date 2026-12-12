---
status: accepted
date: 2026-12-13
decision-makers: Codex
---

# 操作跟随工作台，新空间打开自己的空标签

## Context

同一扇窗口可以保留本机的侧栏，在右边显示另一台电脑的工作台。每个工作台各自记住上次的页面。在 `2369da21` 上让远机停在鸟瞰，再从本机侧栏在远机新建空间，右边会把新空间当成鸟瞰筛选条件。本机从鸟瞰新建也会留在原页。

## Decision

| 操作 | 谁决定结果 |
| --- | --- |
| 新建空间 | 目标工作台执行 `create_and_open_space`，选中空标签。保留「点已有空间」在鸟瞰里的筛选行为 |
| 搜索、标签、分屏、设置和终端菜单 | 由 `on_shown` 交给主体显示的工作台。带有明确对象的操作仍跟随对象 |
| 关闭、切换侧栏、下一个要你处理、回到刚才 | 窗口处理。关闭先处理最上层，再交给主体 |
| 全局鸟瞰 | 窗口记住入口，汇总各工作台的卡片。内容变化用同一个截止时间，验收按主机分别进入已有队列 |
| 目录、Git 和上下文 | 路径与会话标识只对所属主机有意义。另一台的同名文件或插件读数不能代替它 |

## Consequences

空标签提供 Agent 选择器，不自动启动终端。「偷看」仍用于已有终端。远机缺少分支查询能力时不显示依赖分支的开关。明确请求独立工作树时，创建失败会停止该次启动。

## Implementation Plan

新增入口先分清窗口操作、当前工作台操作和带目标的操作。页面变化走 `workbench/nav/transition.rs`。主机差异放在数据读取和请求发送处。界面入口可参照 `workbench/hosts.rs`、`sidebar/space_edit.rs` 和 `review_queue.rs`。

## Verification

在仓库根目录运行下面的命令。两个脚本分别启动隔离后台，用临时套接字代替 SSH 转发。它们能验证请求归属和最终页面，实际网络耗时需要单独测量。

```sh
cargo build -p fibo-host -p fibo-app --features fibo-app/visual-test
MOORING_EVIDENCE_TMP="$(mktemp -d /tmp/fibo-hosts.XXXXXX)" bash scripts/hosts-evidence.sh
MOORING_EVIDENCE_TMP="$(mktemp -d /tmp/fibo-board.XXXXXX)" MOORING_FIXTURE_PR=1 bash scripts/remote-board-evidence.sh
```

每次增加入口，都让两边先停在不同页面，再核对选中的主机、空间、标签和发出请求的后台。确认另一边的标签和队列保持原状。

## Alternatives

把所有选空间动作都改成退出鸟瞰会破坏已有筛选。按本机和远机各写一份页面跳转会让入口再次分叉。混合验收队列也无法仅凭会话标识区分不同主机。

## More Information

延续[窗口焦点归属](2026-12-03-workbench-focus-owner.md)。如果未来一个窗口能同时显示多台机器的完整主体，需要重新定义未指定目标的命令跟随哪个主体。
