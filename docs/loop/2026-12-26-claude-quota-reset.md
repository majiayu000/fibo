# Claude Code 周额度重置后仍显示旧高值

2026-12-26，Fibo 本地修复实验，基于 `4050b6b0`。状态为本地验证，未发布。

## 决定与验收条件

采用[按窗口比较本地请求时间](../decisions/2026-12-26-claude-quota-order.md)的修法。保留[原来的被动读取方式](../decisions/2026-11-27-claude-quota-passive.md)，调整其中同周期取最大值的规则。若重置后更新的低值进不来、旧会话能覆盖新值，或需要读取凭据、增加联网请求，就放弃该方案。

## 现场与复现

12 月 26 日 15:34（北京时间），Claude Code 多个会话报周已用 74%，Fibo 已安装的 claude-quota 0.4.1 汇总为 96%。两边的下次重置时间均为 12 月 29 日 13:00。随后会话读数升至 75%，汇总仍为 96%。这些百分比是当时的本地用量，不能据此还原重置的具体时刻或确认官网余额。

原始状态栏回调分别保存在 `contexts/`。写共享的 `statusline.json` 时，原实现把同一重置时间的较大值留下，却用更新的请求时间标记整份快照。插件照着文件显示，于是旧值看起来也像刚更新。按文件修改时间挑选也会出错，凌晨 02:18 请求的会话在 15:34 又写过文件。

## 同类产品核查

- [PaddleHQ 的说明](https://github.com/PaddleHQ/claude-statusline/blob/7b3fc1aba958feb55fcb092588c742fa30a8c174/docs/how_it_works.md#L206-L207)和[回归用例](https://github.com/PaddleHQ/claude-statusline/blob/7b3fc1aba958feb55fcb092588c742fa30a8c174/internal/statusline/ratelimits_test.go#L31-L50)记录每个会话的上次值。同一会话数值变化时允许下降，重复重绘无效，新会话首次只能上调。借鉴区分重绘和更新的思路。Fibo 已有请求时间估算，新会话也可以直接纠正高值。
- [Magpie 的 Claude 额度缓存](https://github.com/yetone/magpie/blob/c4f870c148dd2451b027f7b76fb8d93fdd6c9b0a/internal/provider/subscription_usage.go#L1191-L1215)按账号保存 Claude Code 回答时提供的读数，也能通过 Claude Code 的 /usage 补读。[调度代码](https://github.com/yetone/magpie/blob/c4f870c148dd2451b027f7b76fb8d93fdd6c9b0a/internal/provider/subscription_usage.go#L1475-L1540)会判断使用和刷新情况。本次无需补读。
- [CodexBar 数据源说明](https://github.com/steipete/CodexBar/blob/main/docs/claude.md)列出了 OAuth、CLI 和 Web 路径。排除直接使用账号令牌的取数方式。以上为文档和源码核读，未运行竞品。

## 为什么没有直接用缓存时间

[Claude Code 文档](https://code.claude.com/docs/en/statusline#prompt-cache-fields)定义了提示缓存寿命和到期时间。两者相减只能推算最近的缓存活动。以会话及输入、输出、缓存创建、缓存读取四项 token 计数关联回复，再以 requestRef 关联到 api-request。配对时没有使用推算时间。

首次采集的 126 份周读数中，有 90 份能对照请求和缓存时间，另有 10 份缺缓存时间、21 份四项全零、5 份未找到可关联请求。90 份中有 26 份推算时间晚了 3 分钟以上。最接近的一组并发反例来自随后观察到的状态栏更新，两次请求只差 191 毫秒，推算时间都是 16:22:34。

## 回放结果

- 重置。12 月 24 日同一周的四份已匹配读数依次为 94%、95%、2%、7%。按请求顺序在隔离目录回放，原安装版写入 94、95、95、95，新实现写入 94、95、2、7。
- 并发。12 月 26 日 16:22:33.635 和 16:22:33.826 的两次请求分别对应 75% 和 76%。用 49 份状态栏样本按观察顺序回放，仅用缓存时间的实验版直到 16:23:38.062 才接受 76%。新实现收到 16:22:50.821 的第一份 76% 就接受了，旧会话重绘的 63% 和 22% 均未覆盖。此处的 47.241 秒是两次回调之间的间隔。
- 有界读取。用回复结束位置重建日志末尾，90 份已配对样本逐一匹配到正确的毫秒时间。随机分给 8 个并发写入者，最后留下请求时间最新的那一份。此项只检查可配对样本，不代表全部请求都能匹配。
- 旧日志。17:18:55 冻结当周 104 份状态栏快照与当时的日志尾部，73 份可匹配，31 份未匹配。以旧版 96% 快照为起点，单路及三次 8 路乱序回放均选中 17:18:46.064 的 76%。直接读取仍在追加的日志时，两次回放也同为 76%，但选到的毫秒时间有差异，因此用固定输入复核。
- 开销。macOS 本地 debug 构建，两个隔离目录、90 组同样输入、交替运行顺序，从启动 status 子命令计至退出，包含进程启动和文件写入。仅用估算时间的实验版与新实现的中位耗时分别为 26.03 和 27.60 毫秒，P95 为 47.48 和 50.63 毫秒。逐对相减的中位数为 +1.58 毫秒。未测发布版、长时 CPU 或电量。

## 验证边界

执行了 `cargo test -p fibo-host --test claude_quota`、`cargo test -p fibo-host --lib agents::claude_quota`、`cargo test -p fibo-core --lib quota`、host 定向 clippy 和格式检查。旧版比较毫秒用例失败，预期 76，实际 75。运行中的缓存只读，所有写入均指向隔离目录。没有请求官方账户、替换 App、做原生界面截图或真机验收。没有上线数据。
