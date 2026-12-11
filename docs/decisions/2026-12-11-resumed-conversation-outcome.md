---
status: accepted
date: 2026-12-11
decision-makers: Fibo
---

# 继续对话等到原会话可输入才撤销结局

一次恢复会先开 shell，Agent 可能随后找不到命令、停在登录界面或者退出。窗口过去在点击继续时就写入「重新打开」，这些失败也会撤销已经完成的结局。

显式继续将用户当时看到的结局历史位置交给宿主的 `AgentStart`。宿主看到目标终端绑定原会话并显示 Agent 输入框之后，才清除仍匹配该位置的结局。新的人工作业结局优先，真正开始新回合仍沿用宿主已有规则。普通浏览和自动恢复无此意图。

这项意图随 `agent_starts` 留在工作区，暖接管后的宿主沿用。同一尝试退出后释放意图，冷启动不会把一个已失去终端的尝试视为成功。旧记录缺少该字段时维持原有绑定语义。

对应路径是窗口的 `workbench/resume.rs`、宿主的 `recognition/launched.rs` 和核心的 `model/agent_start.rs`。以 PTY spawn 或桌面回执作为成功信号，无法识别适配器随后失败的情况。

验证用 `cargo test -p fibo-host --test managed_session continue_preserves_a_failed_resume_and_reopens_the_ready_one_after_takeover`，覆盖原结局、实际启动失败、输入尚未出现的进程、热接管与最后的成功恢复。原生恢复证据同时检查搜索打开已有终端后，标签沿用终端所属空间。
