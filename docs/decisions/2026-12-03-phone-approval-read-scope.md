---
status: accepted
date: 2026-12-03
decision-makers: majiayu000
---

# 手机按卡片所属对话和轮次读取审批详情

## Context

终端先换绑到 C，手机还在显示 B 时，首页、聊天和审批详情都有可能把 C 的审批标的放在 B 卡片下。两轮可以在同一秒使用相同问句。手机界面更新后的回包校验覆盖不了宿主已换绑、卡片仍待刷新的时段。

## Decision

宿主在同一次读取中校验终端当前的会话和轮次，再取 CLI API 说明或拷贝终端画面。画面解析沿用远程审批已有的规则。CLI API 的结果也带归属，回来的会话、轮次及进程应仍与发起时一致，且屏幕仍在等待。手机仅在问题、会话和轮次都与卡片相符时显示详情。

## Consequences

轮次未开始的已绑定会话用空轮次。新版手机连旧版宿主或旧版中继进程时保留通用问句。老客户端只按终端读取的报文仍可用。无需改变配对或文件格式。

## Implementation Plan

`host/client.rs` 在宿主边界读取，`host/http_ask.rs` 保存 CLI API 结果的归属，`remote/asks.rs` 为已核对的回复添加身份。三个手机入口共用 `mobile/src/remote/useAsk.ts`。

## Verification

`cargo test -p fibo-host --lib scoped_approval_requires_the_current_conversation_and_turn`。同一终端在新旧宿主协议中读 B、换绑 C，再以旧 B 和当前 C 分别读取。Expo 用相同问句、同一终端验首页、聊天、审批详情及同会话换轮。实体手机验收随系统审计 D69 走查。

## Alternatives

只给手机缓存加会话键无法区分卡片到达前的错回。先读列表再单独读终端会在两次读取之间留下换绑窗口。

## More Information

系统审计 D66、D67 处理页面生命期，D69 处理宿主读取的归属。若再增加审批详情入口，应复用当前卡片的读取范围。

## 12 月 3 日追加

审批写入沿用同一会话和轮次。手机在读到 `approvalscope` 后才提供按钮，发送与重连都核对能力。宿主对新的写入在落动作前核对原范围、已经展示的标的、详情和已确认的「不再询问」文案。设备的重复请求走已经存在的具名回执，读取已完成的回执优先于查看终端当前画面。
