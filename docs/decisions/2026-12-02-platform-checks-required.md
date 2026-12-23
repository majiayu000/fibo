---
status: accepted
date: 2026-12-02
decision-makers: majiayu000
---

# Linux、Windows 检查也是必过项；没改到它们路径的 PR 报跳过

## Context

[2026-11-06](2026-11-06-main-requires-ci.md) 起 main 只要求 `Workbench Rust checks`。Linux、Windows 的检查（`platform-linux.yml`、`platform-windows.yml`）只在路径匹配的 `pull_request` 上触发，红了也不挡合入。#507 查到 11-10 到 11-23 的 1508 个 run 里它们在 main 上一次没跑过，20 个 PR 合入时平台 job 最后一次是红的。

11-24 加了夜跑（`d3b06adb`），当时否掉「现在就设为必过」：ghostty/zig 下载还有 504，要先看一周夜跑。11-24 到 12-01 两边各 8 晚全绿。12-01 PR #689 的 Windows 检查红在「Host tests skipped on Windows stay counted」（run 46695898137），这一项不必过，红着也挡不住自动合并。用户看完建议后拍板：「按这几条来」。

## Decision

规则集 `main requires CI`（26698121）的必过检查加上 `Shared crates on Linux`、`Shared crates on Windows`，和 `Workbench Rust checks` 一样要求来自 GitHub Actions（`integration_id` 15368）。规则集的其他规则不动。

前提是每个 PR 都有这两项的结果。工作流级的 `on.pull_request.paths` 做不到：没碰到路径的 PR 根本没有这两项，必过检查会一直等。所以两个工作流对每个 PR 都启动，由 ubuntu 上的 `changes` job 用 `scripts/ci-path-filter.py` 按原来的路径和 `!` 排除项判断：没改到就跳过检查 job，GitHub 把跳过算作通过（#664、#666 只改文档，`Workbench Rust checks` 是 skipped，在这个规则集下合入了）。判断失败时检查照样启动并在第一步失败，不以跳过通过。目录签名的 PR 由 `GITHUB_TOKEN` 开，不触发 `pull_request`；它只改 `plugins/index.json` 和 `index.sig`，按路径本就跳过，所以 `sign-catalog.yml` 在提交上写这两个名字的成功状态，和它给 `Workbench Rust checks` 写状态的做法一样。

不做：安装包工作流（`package-linux.yml`、`package-windows.yml`）设成必过；这次不改平台检查的路径范围；`ci.yml` 的另外三个 job 仍不必过（12-23 起手机检查也必过，见文末）。

## Consequences

- 改到共享 crate 的 PR 要多等 Linux 和 Windows runner。两边最近 30 次通过的 PR 运行，从创建到结束的中位数都是约 10 分钟（Linux 最长 19 分钟，Windows 最长 11 分钟）；`ci.yml` 最近 30 次通过的 PR 运行中位数 15 分钟，所以通常不拖长合入，Windows runner 排队时会。
- 平台检查红了就挡合入，偶发的失败也挡。11-25 以来 PR 上各 100 次运行：Linux 失败 15 次，Windows 7 次。Linux 那 15 次里有 clippy 报错（含编译不过）、guard 测试这样改动本身的问题，也有几次 `managed_session`、`remote_todos`、`fibo` 程序自带测试的失败，没有逐个判定是改动的问题还是偶发。偶发的要修测试，不放宽规则；平台检查不像 `ci-test.sh` 那样给 `managed_session` 重跑一次。
- 每个 PR 多两个十几秒的 ubuntu job。只改文档的 PR 照样快：两项很快报跳过。
- 两个检查 job 的名字成了规则集的一部分，改名要同时改规则集和 `sign-catalog.yml`，否则 PR 一直等。`scripts/test_ci_path_filter.py` 钉住这两个名字。
- 改规则集时还开着、头提交在第 1 步合入前推送、又没碰到这些路径的 PR，没有这两项结果，要再推一次提交才能合入。

## Implementation Plan

受影响：`.github/workflows/platform-linux.yml`、`.github/workflows/platform-windows.yml`、`.github/workflows/sign-catalog.yml`、`scripts/ci-path-filter.py`、`scripts/test_ci_path_filter.py`、规则集 26698121。

要避免：在 `on.pull_request` 上加回 `paths`；检查 job 用 `always()`（新提交取消整轮后它仍会跑完，`ci.yml` 现在就是这样）；判断出错时让检查跳过；改 job 名字却不改规则集。

## Verification

- `python3 -I scripts/test_ci_path_filter.py`
- `gh api repos/majiayu000/fibo/rulesets/26698121 --jq '.rules[] | select(.type == "required_status_checks") | .parameters.required_status_checks'` 列出三项。
- 一个不碰这些路径的 PR：两项报 skipped，不因它们卡在 BLOCKED。

## Alternatives

- 不设必过，只看夜跑：红色要进了 main 才被夜跑发现，晚一天，而且挡不住。
- 保留工作流级路径过滤再设必过：没碰到路径的 PR 永远等不来结果。
- 判断写在检查 job 的第一步、后面每步加 `if`：Windows 要先排到 runner 才能跳过。
- 目录 PR 也用 `workflow_dispatch` 真跑一遍平台检查：按路径本就跳过，多跑十分钟 Windows 只换来同一个结论。

## More Information

第 1 步：PR #706（路径判断挪进 job），之后改规则集，改前的规则集内容贴在 #507 的留言里。重开条件：平台检查的偶发失败经常挡合入、短期修不好，或 Windows runner 排队明显拖慢合入。

## 2026-12-23 追加：手机检查也是必过项

规则集再加上 `Phone app tests and typecheck`（同样要求来自 GitHub Actions）。Window performance gate 和 Relay image for self-hosting 仍不必过。

- **新证据**：PR #594 在 11-26 合入时这一项是红的（`test/relays.test.ts` 类型错误），之后主线连续 5 次运行都红在 Typecheck，约三个半小时，三个不相关的 PR 跟着变红。之前两份记录把它排除在外，没有写理由。
- **代价**：抽 60 次通过的运行，这个 job 中位 0.8 分钟，跑在 ubuntu 上，不占 macOS runner。
- **每个 PR 都有结果**：这个 job 没有路径过滤，也没有 `needs`。目录签名的 PR 用 `workflow_dispatch` 跑 CI，GitHub 不把那次结果算给 PR，所以 `ci.yml` 的 `mobile-status` 在它通过后写同名状态。它是单独的 job：手机 job 会装 npm 包，不给写权限。
- **先后**：先合入带 `mobile-status` 的 PR，再改规则集，否则目录签名的 PR 会一直等。
- 改这个 job 的名字要同时改规则集和 `mobile-status`，`scripts/test_ci_path_filter.py` 钉住它们。
- **重开条件**：npm 或 bun 下载失败经常挡合入。
