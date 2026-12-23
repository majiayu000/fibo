# 手机 App 对外发布准备

**要支撑的决定：** 手机 App 要不要给外部用户装，给的话先开哪一步。

**放弃条件：** 不愿意长期保管签名密钥，或不愿意在每次桌面发版时同时出手机包，就不发安装包，维持「自己编译」。

核对日期 2026-12-22，以代码、发布记录和走查结果为准。中继的方案在 [official-relay-plan.md](../relay/official-relay-plan.md)，给用户看的说明草稿在 [install.md](install.md)。

## 现状

| 项 | 实际情况 |
|---|---|
| 安卓包 | 一直在本机出，没有上传到 Release 或商店。CI 原来不构建安卓，现在有 `.github/workflows/android.yml` |
| 安卓签名 | 历次测试包都用 React Native 模板自带的调试密钥。这把密钥是公开的，任何人都能用它签出「更新包」 |
| iOS | CI 编模拟器包并冷启动两次，另编无签名的设备归档。没上过真 iPhone，没提交过 TestFlight |
| 推送 | 代码在 main。vivo 上用带推送配置的 0.1.10（9）验过等待提醒和「允许一次」（12-20）。普通构建没有推送 |
| 最近一次真机整表 | 12-21，38 项：过 32，跳过 2（那台手机的包没有推送配置），没验 4（`new.task`、`new.worktree`、`new.dirs`、`chat.voice`，手机中途断开） |
| 版本配套 | 手机和电脑协议不一致时会拒绝连接，并提示更新两端。手机上的一批修复晚于桌面 v0.1.10，要跟下一个桌面版本一起发 |

### #513 还差什么

[#513](https://github.com/majiayu000/fibo/issues/513) 里 12-16 的评论说缺 Expo 项目、FCM 配置和真机验收。安卓这部分已经过时：[0.1.9 的发布记录](../release/v0.1.9-rc1.md)写着推送构建在用，[真机记录](real-device-findings.md)里有 12-20 的复验。剩下：

- iOS 推送要 APNs 密钥和一台真 iPhone。
- vivo 打开锁屏通知开关后，通知在锁屏上实际显示出来的样子没再核对。
- 一次在带推送的包上连着走完的整表。
- 推送凭据只在本机构建时提供：`FIBO_PUSH_PROJECT_ID`、`FIBO_PUSH_GOOGLE_SERVICES_FILE`，见[手机说明](../../mobile/README.md#optional-phone-notifications)。中继另要 `RELAY_EXPO_PROJECT_ID`、`RELAY_EXPO_ACCESS_TOKEN`。

**推送和自建中继是绑在一起的：** 公开包里只能写一个 Expo 项目，给它发推送要这个项目的访问令牌，令牌又不能给别人。所以自建中继的用户装公开包收不到推送，只有官方中继的用户能收到。

## 安卓

### 出包

```sh
bash mobile/tools/build-android.sh        # 本机：JAVA_HOME 指向 JDK 17，ANDROID_HOME 指向 SDK
```

CI 上在 Actions 里手动运行「Android package」，产物留 14 天，不进 Release。默认只出 arm64-v8a，约 41 MB；四种架构全带约 122 MB。改到打包脚本、`app.json` 或依赖的 PR 也会跑一次。

出来的文件名带 `-test`，用的是公开的调试密钥，只能自己测试，不能发给别人。

### 正式签名

还没有正式密钥，这里没有替你生成。要你在自己的电脑上做一次：

```sh
keytool -genkeypair -v -keystore fibo-release.keystore -alias fibo -keyalg RSA -keysize 4096 -validity 10000
```

1. 密钥文件和密码各存两份，至少一份离线。丢了就再也不能更新已装的 App，所有用户都得卸载重装。
2. 在仓库 secrets 里放 `FIBO_ANDROID_KEYSTORE_BASE64`（`base64 -i fibo-release.keystore`）、`FIBO_ANDROID_KEYSTORE_PASSWORD`、`FIBO_ANDROID_KEY_ALIAS`。
3. 在 main 上手动运行「Android package」，勾选 release_key。签名在单独的机器上做，那台机器不运行构建和依赖代码。没放密钥时这一步会报错并写明缺哪几个。

也可以不把密钥放到 GitHub：下载测试包，在本机用 `mobile/tools/sign-android.sh` 换签名。

### 手机上现有的包能不能直接覆盖

| 手机上的包 | 装什么 | 结果 |
|---|---|---|
| 历次测试包（调试签名） | CI 或本机新出的测试包 | 直接覆盖，配对保留。`versionCode` 不能比手机上的低 |
| 历次测试包（调试签名） | 正式签名的包 | 系统拒绝：`INSTALL_FAILED_UPDATE_INCOMPATIBLE`。要先卸载，配对、草稿和设置都会清掉，要重新扫码 |
| 带推送的测试包 | 没有推送配置的包 | 能覆盖，但推送没了 |

前两行在 Android 16 模拟器上实测：0.1.8 测试包配对后覆盖成新包，自动连回；换一把临时密钥签的包被拒绝，卸载后能装，首页回到「还没有配对电脑」。第三行按构建配置推断，没有实测。

Android 能用旧密钥给新密钥作保来换签名。这里不这么做：旧密钥是公开的，不该让正式包跟它有关系。你自己的手机重新配对一次就行。

### Google 的开发者验证

- 2026-09-30 起，巴西、印尼、新加坡、泰国的认证安卓设备上，普通安装要求 App 由验证过的开发者登记；2027 年推广到全球（[说明](https://developer.android.com/developer-verification/guides)，[帮助页](https://support.google.com/android-developer-console/answer/16561738)，后者没列巴西）。
- 没登记的 App 仍能用 ADB 装，或走系统里多几步确认的安装方式。
- 完整账号一次性 25 美元，要验证身份。免费的有限账号不验身份，最多 50 台设备。
- 登记包名要交一个用自己私钥签的 APK，所以要先有正式密钥。
- 包名 `dev.mooring.mobile` 按[兼容约定](../../CLAUDE.md)保留。对外发出去之后再改，等于另一个 App。

## iOS：TestFlight 要什么

这里只列步骤，没有提交。

| 要什么 | 说明 |
|---|---|
| Apple Developer Program | 付费会员。Mac 版已经用 Developer ID 签名和公证，可以先看同一个团队能不能直接用，App Store Connect 的协议要是最新 |
| Expo 账号和项目 | EAS 云端构建用。项目编号要写进配置，自动递增的 build 号也记在那里。[免费额度](https://expo.dev/pricing)写的是 15 次 iOS 构建 |
| 分发证书、描述文件 | 第一次 `eas build` 时登录 Apple 账号由 EAS 生成和保管，不进仓库 |
| App Store Connect 里的 App | 包名 `dev.mooring.mobile`，第一次提交时可以自动建 |
| 加密申报 | App 自带 Noise 加密，不是系统提供的，不能直接填「没用加密」。[Apple 的表](https://developer.apple.com/help/app-store-connect/reference/app-information/export-compliance-documentation-for-encryption/)写着，这种情况在法国上架要交法国的加密申报。`app.json` 里有意没填，等你定 |
| 隐私政策网址、测试说明 | 外部测试要审核。审核员没有电脑端就只能看到配对页，要准备演示视频或测试电脑 |
| 真 iPhone | 先走一遍[整张清单](walkthrough.md)。iOS 真机一次都没走过 |

步骤：

1. `cd mobile && bunx eas-cli init`，登记项目。
2. `bunx eas-cli build --platform ios --profile preview`，装到登记过的 iPhone 上走整表。
3. 定好加密申报，再 `bunx eas-cli build --platform ios --profile production`。
4. `bunx eas-cli submit --platform ios`，先发给内部测试员（最多 100 人）。
5. 再开外部测试（最多 10,000 人），第一个构建要审核。每个构建[90 天后过期](https://developer.apple.com/help/app-store-connect/test-a-beta-version/testflight-overview/)，要持续出新包。

## 要你决定或亲自做的事

**12-23：** 用户对「先发安卓预览包还是冻结手机新功能」回复「都做了吧」，按发安卓预览处理，其余照下表推荐。第 2 项（生成并保管正式密钥）和第 8 项（用正式签名的包走真机）只能由用户来做，做完之前不对外发包。

| # | 事项 | 推荐 |
|---|---|---|
| 1 | 手机 App 要不要对外发 | 先只发安卓，标明是预览版，跟下一个桌面版本一起出 |
| 2 | 生成并保管安卓正式密钥 | 做。这是发安卓包的前提，而且只能你做 |
| 3 | 密钥放 GitHub secrets，还是只在本机签 | 先在本机签。发得多了再放 GitHub，那时给签名任务加一道人工批准 |
| 4 | 第一个公开包带不带推送 | 不带。自建中继的用户用不上，等官方中继有了再加 |
| 5 | 默认中继 | 先靠一条命令自建，再开 10–20 人的邀请制，见[方案对比](../relay/official-relay-plan.md#方案对比12-22) |
| 6 | Google 开发者账号 | 先用免费的有限账号登记包名。要给 50 台以上设备装时再付 25 美元 |
| 7 | iOS | 往后放。先借到或备好一台 iPhone 走完整表，再定要不要开 TestFlight |
| 8 | 发布前的真机验收 | 用正式签名的包在你的手机上走整表。要卸载旧包并重新配对，得你同意 |

## 已验和没验

- 已验：从新克隆的仓库在本机出了 41 MB 的 APK。它在 Android 16 模拟器上覆盖 0.1.8 后首页打开、显示绿点，隔离后台显示这台手机在线。
- 没验：真手机、正式密钥、CI 的签名任务、Google 登记、TestFlight 的任何一步。
- 相邻情况：带推送的包只在本机出过，CI 流程不出这种包。32 位手机和 x86 设备没有测。
