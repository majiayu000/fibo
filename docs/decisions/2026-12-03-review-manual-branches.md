---
status: accepted
date: 2026-12-03
decision-makers: majiayu000
---

# 验收支线由用户按会话明确关联

用户可能在另一窗口或换一个 Agent 做独立复核。验收卡需要让用户指出哪条现有会话是这次复核的支线，并能读回它的结果。

「逐个验收」复用会话搜索来选择支线。宿主按 Fibo 的两个会话 ID 保存关系。一条支线有一个直接父会话，关联拒绝成环。解除时核对现有父会话，避免旧窗口拆掉后来建立的关联。CLI 日志里的子任务继续由各自的适配器解释。

父项显示关联会话的状态和最新可见回复。回复是 Agent 的原话摘录。用户仍在原有流程里决定是否通过验收。归档关系留在 SQLite，支线当前不在列表时允许解除。标题、文件夹和执行程序用于在选择时辨认会话。

涉及 `crates/fibo-core/src/model/workspace_edit.rs`、`crates/fibo-host/src/store.rs` 和 `crates/fibo-app/src/workbench/review_branches.rs`。用 `cargo test -p fibo-host --lib manual_branch_keeps_its_exact_parent_across_reopen` 验证旧库启动、精确关联、工作区增量和重启。沿用 `scripts/todo-demo.py`，用 `MOORING_REVIEW_QUEUE_EVIDENCE=branch` 走查同名候选、回报、打开和解除关联。
