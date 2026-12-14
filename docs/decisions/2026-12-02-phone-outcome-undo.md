---
status: accepted
date: 2026-12-02
decision-makers: Fibo 维护审计
---
# 手机只能撤销自己写下的那次结局

手机标记已完成后，桌面可以重开并再次标记已完成。两次结局的值相同，也可能还在同一轮会话。手机只能撤销它写下的那次决定。

宿主发出包含当前实例、对象身份和结局变化位置的版本。会话复用结局历史里的位置，待办只在内存记录变化次数。宿主在同一个锁内检查版本、原结局和会话轮次。重启或后台交接开始新的实例，之前的撤销须刷新后重新操作。

有效写入的回执带上这次落地的版本。携带请求号的写入在保存结局时同时保存回执。重发取该回执原值。同值操作和升级前的成功回执没有撤销版本。只读和仅回复权限看不到版本。

手机结局操作统一发 `next_outcome` 和 `version`，宿主用独立的 `DecideOutcome` 请求处理。较旧的手机或电脑仍能读状态，双方都能比较版本时才能从手机改结局。逐条持久化待办历史的方案留给确有跨重启撤销需求时再评估。

防回归用例在 `crates/fibo-host/tests/remote_typing.rs`、`crates/fibo-host/tests/remote_todos.rs` 和 `mobile/test/outcome.test.ts`。关键信号是旧撤销被拒，随后读回的结局仍是桌面写下的已完成。

## 2026-12-14 桌面看板沿用同一条规则

本机和远端的会话拖卡都由卡片所属的工作台发送带版本的 `DecideOutcome`。看板按请求号消费回执。仅当这次写入仍生效时，才展示撤销和关联待办。重试沿用请求号，撤销用新请求号、原轮次和原回执版本。换机、重排、同一轮改走又改回，都不能把旧按钮变成对新状态的写入。

入口在 `crates/fibo-app/src/workbench/board_drawer/decision.rs`，回执在 `workbench/requests.rs`。运行 `cargo test -p fibo-app --bin fibo-app -- board_drawer:: requests::tests::` 和 `cargo test -p fibo-core --lib -- delivery::`。复核时在拖卡和撤销之间从第二个客户端重开并再次完成，旧撤销应被拒，读回仍为已完成。
