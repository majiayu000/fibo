---
status: accepted
date: 2026-12-12
decision-makers: Codex
---

# 手机按配对选择提醒，通知中的一次许可须回到前台确认

## Context

[#513](https://github.com/majiayu000/fibo/issues/513) 要求手机断开后仍能收到等待提醒。通知由系统和第三方投递，可能延迟、重复，或者在手机重新配对之后才出现。一个终端也可能在同一轮先后出现两次完全相同的审批问句。

## Decision

手机默认关闭提醒。电脑和经注册密钥验证的加密中继协商隧道协议 4。配置了项目和 Expo 访问令牌的中继才声明推送能力。手机沿用远程协议 2，按 `hello.ops` 识别 `push`、`pushopen` 和 `pushanswer`。一个配对只选择一条中继投递，电脑在自己的私有配对文件里保存本次登记。

电脑通过已有的状态订阅读取新事件，忽略初始快照，合并同一提示的重复事件。中继只接受当前路由所属电脑的请求，只允许固定 Expo 端点和预设文案。通知数据里只有版本号、短期随机编号及配对密钥生成的校验值。令牌与事件类别由中继和 Expo 处理，命令、路径和审批凭据留在加密通道内。

通知只用于找回原会话。用户点「允许一次」时，手机回到前台，核对原配对、会话、轮次及当前审批，展示要读取的文件并等待第二次明确点击。宿主只接受已认证的 CLI 接口、主会话、唯一请求编号和完整的单个读取目标。现有实现对应 OpenCode 的权限接口，默认启动未提供该接口时只有普通提醒。没有键盘模拟、通用允许或始终允许的回退。

## Consequences

协议 3 中继仍能连接。旧手机和旧配对记录默认没有推送，旧电脑只提供原有功能。旧版程序重新保存配对文件时可能丢掉新字段，恢复新版后，已授权的手机会在重新连接时再次登记。设备撤销、权限变更、失效令牌会使原登记失效。停发通过原配对的任一可用连接处理，移除或换绑前先等回执。不确定时由用户选择保留配对等待重试，或仅从本机移除并在电脑上撤销旧配对。电脑保存停发代次以拒绝旧连接迟到的登记。只换中继保留登记版本，未过期的通知仍有效。最后一台停发或系统权限被撤回时，手机清除 Expo 自动登记，未完成的令牌请求结束后还要复查。

未经签名的普通构建不启用 APNs。代理商受理通知、手机实际收到和用户批准分别确认。通知最多有效五分钟。只在服务明确拒绝且仍有时间时重试发送。回执查询独立限流，延迟出现的无效设备回执只送给当前仍拥有同一路由的原电脑，并在本机复核登记版本。电脑或后台重启时放弃未使用的确认，用户可在对话中重新查看。

## Implementation Plan

- `mobile/src/push` 和 `mobile/app.config.js` 管理原生配置、登记、校验及前台确认。
- `crates/fibo-host/src/relay/push` 订阅状态并通过有权限的配对找回目标。`host/http_ask/phone.rs` 将一次许可绑定到本机 CLI 的操作。桌面通知保留独立的领取流程。
- `crates/fibo-relay/src/server/push` 负责限流、HTTPS 投递和回执。`crates/fibo-remote/src/ops/push.rs` 定义传输字段。

## Verification

```sh
cargo test -p fibo-remote -p fibo-relay
cargo test -p fibo-host --lib --bin fibo -- push http_ask::phone
cd mobile
bun run typecheck && bun run lint && bun test
```

上线前按[完整走查](../phone-app/walkthrough.md)在真实手机上验证。另用授权测试账号和测试会话检查前后台、冷启动、免打扰、权限拒绝、取消订阅、过期、换绑和重复点击。针对单文件读取，确认系统按钮只会打开核对界面，取消后没有写入，确认后原请求只收到一次许可。对无法认证的 CLI 只检查普通提醒能找回对话。

## Alternatives

后台常驻 WebSocket 无法保证锁屏投递。把目标路径写进通知会泄露内容。直接执行按键可能批到后来的请求。复用桌面的领取记录会让一个设备占掉另一个设备的提醒。

## More Information

[中继配置说明](../relay/self-host.md) · [手机构建说明](../../mobile/README.md) · [审批归属校验](2026-12-03-phone-approval-read-scope.md) · [Expo SDK 58 通知模块](https://docs.expo.dev/versions/v58.0.0/sdk/notifications/)
