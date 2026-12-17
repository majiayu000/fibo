---
status: accepted
date: 2026-12-06
decision-makers: [user]
---

# 会话开在 Fibo 自己建的 worktree 里

## Context

#600：同一仓库并行跑几个 Agent 时它们改同一份文件。方案见 `docs/worktree-sessions/spec.md`（A：Fibo 建；B：借 Claude/Codex 的 `--worktree`；C：都做）。

## Decision

12 月 15 日更新：新工作树采用 VS Code 式同级目录 `<仓库名>.worktrees/<名字>`，默认跟随项目所在磁盘，不在仓库内新增文件。原有 `<仓库名>-worktrees` 下的工作树保留原位。桌面分支按钮和命令面板先通过 `WorktreeOptions` 预览，`NewWorktree.base` 可指定本地分支。主机按完整引用解析起点，分支已删除时终止创建。快捷创建、CLI 和手机沿用 HEAD。

- 选 A。host 新请求 `Request::NewWorktree { from, name }`：在 `from` 所在仓库跑 `git worktree add -b fibo/<名字> <路径> HEAD`，回复路径；之后照常 `Launch`，`cwd` 就是新路径。12 种 Agent 都能用，启动前就知道终端在哪个目录。
- 用户 12-06 拍板的四点：
  1. 放仓库旁边：`<仓库父目录>/<仓库名>-worktrees/<名字>`；从已有的 linked worktree 里开，也放主仓库旁边。
  2. 分支统一 `fibo/` 前缀，名字和目录同名；被占就 `-2`、`-3`，不复用不覆盖。
  3. 从当前 HEAD 开（`from` 所在 worktree 的 HEAD）。
  4. 开关默认关，打开后记住（本次窗口运行内）。
- 命名和放哪只在 core 的 `new_worktree.rs`；git 写操作只在 host 的 `client/new_worktree.rs`，一次只建一个，失败时删掉本次建的目录、登记和分支（它们开始前都不存在，才是本次的）。
- 仓库钩子照常跑（LFS 等要 post-checkout）；钩子失败算建失败，按上面回收。
- 空间归属不变（2026-11-27 决定）：从哪个空间开的标签就算哪个空间，worktree 在空间目录外也一样。
- 旧 host 不认得请求时窗口说「后台版本太旧」，不启动终端。

## Consequences

- 第一步只接窗口的两处：空标签页、待办「开始」的 Agent 选择。另一台电脑画在这里时不显示开关（窗口读不到那台的目录是不是 git 仓库）。
- `fibo run <agent> <任务> --worktree` 从调用方终端的目录建立 worktree。可用 `--cwd` 指定起点，用 `--worktree=名字` 指定名称。`--json` 会返回 worktree 路径。
- 建好了但随后 `Launch` 失败，worktree 留着：它是完整的 worktree，进诊断的可回收清单。
- 不自动删、不自动合并。

## 还没做（spec 的后续步）

手机新任务的开关、侧栏会话行显示分支（和 #602 同一处，等它合入后再做）、可回收清单里标「Fibo 为会话建的」、开关跨重启记住。

## Verification

`cargo test -p fibo-core new_worktree`；`cargo test -p fibo-host new_worktree`：临时仓库里建成、名字被占时顺延且不动原目录、钩子失败后不留目录和分支、非 git 目录报错。
