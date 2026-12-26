---
status: accepted
date: 2026-11-08
decision-makers: 用户（要应用内更新）、Claude（做法）
---

# 发布版从 GitHub Releases 自己更新，换包靠改名，终端靠后台交接

## Context

第一个公开版 v0.1.0 要发了，项目每天在变；没有应用内更新，用户会一直停在旧版。发布约定：tag `vX.Y.Z`，资产 `Mooring-X.Y.Z-arm64.zip`（`ditto -c -k --keepParent` 打的、Developer ID 签名并公证的 Mooring.app）、`.dmg` 和 `SHA256SUMS`，团队 `C5UWZ934C2`，包标识 `local.mooring.workbench`。

## Decision

- **查**：只有从 `.app` 包里跑、包标识对的才查和装；`target/` 下的开发版永远不查（`update::packaged_bundle`）。每天最多一次（启动约一分钟后第一次），外加「设置 › 关于 › 检查更新」。开关「自动检查更新」默认开，存在 `~/.config/mooring/update-check`；文件读不了当作没开，不联网。自动检查失败不出声，手点才报错。
- **装**：zip 下到 `~/Library/Caches/Mooring/updates/<版本>/`，对 `SHA256SUMS`；解到正在运行的包旁边的隐藏目录 `.Mooring.app.update/`；在那里查包标识、版本、`codesign --verify --deep --strict` 加 Developer ID 且 OU=团队的要求、Team ID、`spctl --assess`；全过才改名换包（旧包先改名成 `.Mooring.app.retired`，新包放进原位，失败就改回去），再删旧包。任何一步失败都清掉解出来的和下载的，原 App 一字不动。
- **重启**：换包后用 `start_after_exit` 等本进程退出再启动新包里的 `fibo-app`（带原参数），本进程退出。新 App 的 `ensure_host` 发现后台跑的是旧代码且能交接，就起新后台 `--takeover` 接走全部终端——和手动换包后重开 App 走的是同一条路，不另写交接。
- **不装的情况**：Homebrew 装的（包在 Caskroom 里或有 `mooring` cask）只提示 `brew upgrade --cask mooring`，按钮拷贝命令；包不属于当前用户或目录写不了、发布里没有这台 Mac 架构的 zip 时，按钮改成打开发布页。
- **界面**：状态栏右侧在有新版本时多一项「新版本 X · 更新」，点了就装；装不了的点开「设置 › 关于」看原因。侧栏不动。
- **联网**：这次核对了代码，App 自己发出的网络请求只有这一个检查；手机中继要开了才连，远程插件目录要点了才取，webhook、SSH 电脑、装的插件都是用户自己加的。README 常见问题写了这句。

## Consequences

- 每个公开版都必须带这份更新代码，否则用户卡在它上面；v0.1.0 起就有。
- 新版要是升了协议大版本，新 App 连旧后台会走现有的「后台版本过旧」提示（和手动换包一样），不是更新器的事。
- 自动检查和安装时 App 在后台、屏幕关着会被系统限速：本机 debug 包实测启动后 2–4.5 分钟才发出第一次检查，45 MB 的 SHA-256 算了约 6 分钟。发布版是优化编译，前台点「更新」时没有这个限速，没实测。

## Implementation Plan

- 规则和流程：`crates/fibo-core/src/update/`（`install.rs` 经 `Tools` 做每一步，测试换成假的）。
- 系统调用：`crates/fibo-platform/src/app_bundle/`（macOS 用 curl、ditto、plutil、codesign、spctl；其他系统 `SUPPORTED=false`）。
- App：`crates/fibo-app/src/update.rs`（全局状态、每日检查、安装、重启），`workbench/statusbar_update.rs`，`workbench/settings/updates.rs`。
- 只给本机假发布用的环境变量（真地址下全部不生效）：`MOORING_UPDATE_API`（换 API 地址并允许 http）、`MOORING_UPDATE_UNNOTARIZED_OK`（只放行 spctl 因「没公证」拒绝的）、`MOORING_UPDATE_AUTO_INSTALL`（查到就装，给锁屏的端到端测试）。
- 不要往正在运行的包里写文件，也不要在包外的另一个卷上解压再跨卷移动。

## Verification

- `cargo test -p fibo-core --lib update::`：版本比较、发布 JSON、资产选择、SHA256SUMS、各种校验失败原包不动、只读目录、Homebrew、开发版不更新（`dev_builds_never_update_themselves`）。
- 端到端：本机打两个签名包（0.1.0 和 0.2.0，host 二进制不同），本地 HTTP 假发布，隔离 HOME 和运行目录，开着终端从旧包更新，看终端进程号不变、新后台接手。

## Alternatives

- Sparkle：要引入 Objective-C 框架和 appcast 签名，现有发布约定已经有签名、公证和 SHA256SUMS，够用。
- 让 Homebrew 装的也自己更新：cask 的版本记录会和实际不一致，`brew outdated` 会一直说旧；等真有 cask 再看要不要标 `auto_updates true`。
- 在 App 里另写一遍后台交接：已有的启动流程会做，另写一份就有两处要一起改。

## More Information

重开条件：发布改用 dmg-only、或开始出 Intel 包、或 cask 上线。

## 2026-12-16 补充 · 换包成功后只重试重启

macOS 换包完成后，如果 `start_after_exit` 连等待退出的辅助进程都没能启动，设置和状态栏显示已安装的版本、重启失败的原因，点「重启」只重试这一步。手动检查更新也保留该状态，直到当前进程退出。它只存在内存中，旧版没有需要迁移的记录。辅助进程启动后，新 App 能否打开由下一次启动决定，当前进程无法确认。

Windows 此时还要运行安装包，启动安装程序失败时仍引导用户打开发布页。用 `cargo test -p fibo-app update::tests::` 核对这两种结果。

### 2026-12-16 窗口确认重启只针对原后台

窗口把发起操作时看到的后台实例带到重启确认和接管进程。候选进程在发送交接请求的同一条连接上核对实例。交接确认后还要等新后台以预期进程、构建和新实例答复。等候超时时，候选可能已经接手终端，不能因超时把它结束。命令行显式使用不带实例的 `--takeover` 时仍以当前后台为目标。

需要停止原后台时，窗口核对实例、进程号和进程创建时间。旧后台缺乏这些依据时提示人工检查。Windows 用同一句柄核对和停止，Unix 在每次发信号前核对创建时间，最后一次核对与信号之间仍有短暂间隙。见 `cargo test -p fibo-app --bin fibo-app -- lifecycle::` 和 `cargo test -p fibo-host --test managed_session -- handoff`。

## 2026-12-26 补充 · 本机试用包和应用内升级共用换包顺序

在 macOS 27.2.1 上，让一次目录交换落在签名校验过程中，可以复现 `-67061`。先完成交换再开始校验的对照组全部通过。这支持了时序冲突的判断，无法还原当时系统校验的确切起止时间。

这两条路径都在旧窗口运行时用 `update::swap_staged` 验证待装包，读取本机运行中的终端，再用现有的 `renameatx_np(RENAME_SWAP)` 一次交换两个目录。上文最初的两次改名已由原子交换取代。交换完成才请求旧窗口退出。还是由新窗口复用相同的后台，或通过原有的 `--takeover` 交接。不要先给旧窗口发退出信号再改包，也不要在交接结果不明时自动再换一次。

应用内升级把运行中终端的 ID 和 PID 写到本机运行目录下的私有文件 `update-terminals.json`。读不到本机工作区或无法记录时中止安装，交换失败就清理记录。新窗口第一次读到本机工作区时消费该文件，逐个核对，允许新增终端。原终端已退出或进程号改变时会在状态栏提示并写日志，期间自行结束的任务也会被计入。通过时只记核对数量。远程窗口不核对远端终端。旧版升级到首个带这项检查的版本时没有记录，从这个版本发起的升级才有。

### 本机换包

使用已运行的独立安装版和另一个目录下用本团队 Developer ID 签名的试用包。先在隔离副本演练。最后一行会实际替换第一个参数指向的应用。

```sh
cargo build --locked --release -p fibo-app -p fibo-host
python3 package-macos.py --output target/bundle/Fibo.app
cargo run --locked -p fibo-core --example install_local -- "$HOME/Applications/Fibo.app" target/bundle/Fibo.app
```

本机工具通过 `scripts/relaunch-local-macos.swift` 在交换前定位指定路径的窗口，交换后请它正常退出，由 Launch Services 打开新包。工具在进程内保存原终端清单，等目标后台就绪后核对，失败返回非零。交换后旧包保存在应用旁的 `.fibo-backups/<uuid>/Fibo.app`。本机允许已签名但尚未公证的构建，正式下载仍要求原来的校验和、签名及 Gatekeeper 检查。

用 `cargo test -p fibo-core --lib update::` 检查清单核对和换包前中止。升级演练还要核对持续输出的进程在后台复用和后台交接两种情况下都保留原 ID、PID，且输出继续增加，见[发布验收](../release/acceptance.md)。
