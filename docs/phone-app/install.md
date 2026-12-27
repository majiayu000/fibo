# 在 Android 上安装 Fibo 并连上电脑

[English](install.en.md)

目前没有公开 APK 或默认中继。你需要在电脑上编译自己的测试包，再让手机和电脑连到同一台[自建中继](../relay/self-host.md)。Agent 在电脑上运行，连接时电脑要保持唤醒并打开 Fibo。

## 1. 编译并安装

以下命令面向 Android 7 及以上的 64 位 ARM 手机。电脑上准备好 Git、Bun、Node.js（例如 24.14）、JDK 17 和 Android SDK（含平台 37 和 Build Tools），将 `JAVA_HOME` 和 `ANDROID_HOME` 分别指向 JDK 和 SDK 目录。手机和桌面用同一个 Git 提交，选下面一条路径。

**安装了桌面版 v0.1.10**，用对应的[标签源码](https://github.com/majiayu000/fibo/tree/v0.1.10/mobile)。这个版本还没有一键打包脚本。

```sh
git clone --depth 1 --branch v0.1.10 https://github.com/majiayu000/fibo fibo-phone &&
cd fibo-phone/mobile &&
bun install --frozen-lockfile &&
CI=1 bunx expo prebuild --platform android --no-install &&
cd android &&
./gradlew assembleRelease --no-daemon -PreactNativeArchitectures=arm64-v8a
```

生成的 APK 在当前目录下的 `app/build/outputs/apk/release/app-release.apk`。

**从源码编译了桌面版**，如果同一提交包含打包脚本，在干净的仓库根目录运行以下命令。脚本会重建 `mobile/android/` 和 `target/android/`，生成 `target/android/Fibo-Android-<版本>-arm64-v8a-test.apk` 和 `build-manifest.txt`。

```sh
bash mobile/tools/build-android.sh
```

把自己生成的 APK 传到手机，打开文件并按 Android 提示安装。两种构建都使用公开的调试签名，仅供自己测试。不要分发，也不要安装别人提供的同签名更新。遇到签名冲突先核对旧包来源，卸载会清除本地配对和草稿。

## 2. 让电脑连上中继

根据网络环境选一种部署方式。

- 第一次试用，可按[局域网或 Tailscale](../relay/self-host.md#只走局域网或-tailscale)在自己的电脑上跑中继。只在可信网络内使用明文 HTTP，保留地址里的 `http://` 和端口。
- 需要公网访问时，按[自建 HTTPS 中继](../relay/self-host.md)单独检出当前主线。v0.1.10 标签里没有 `packaging/relay/up.sh`。

在电脑上打开「设置 › 手机与远程」，填入中继地址和注册密钥，启用后等到显示「中继已连上」。注册密钥只填在电脑上。

## 3. 扫码配对

1. 在电脑上点标题栏的手机按钮，选「配对新手机…」，确认手机名称和权限，生成二维码。
2. 在 10 分钟内用手机打开 Fibo，点「扫码配对」，允许用相机，扫电脑上的二维码。
3. 核对电脑名字和中继地址，点「配对」。手机应能打开这台电脑的会话列表。

**配对码首次使用后会一直有效，直到取消配对。** 默认权限为「完全控制」。只想看进度时，配对前选「只看」。不要分享二维码，泄露后立即取消这台手机的配对。

## 连不上时

| 现象 | 怎么办 |
|---|---|
| 电脑没显示「中继已连上」 | 在中继地址后加 `/healthz`，应看到 `"ok":true`。打不开就查地址、证书和端口 |
| 提示密钥不对 | 重新填搭中继时的那个密钥 |
| 提示两端版本或协议不一致 | 将两端更新到同一提交，重新打开桌面 Fibo，保留原配对 |
| 手机显示电脑没连上 | 从手机打开中继的 `/healthz`，确认能访问，再检查电脑是否唤醒、Fibo 是否打开 |
| 手机丢了 | 在电脑上打开标题栏的手机按钮，取消那台手机的配对。它会马上断开 |

## 隐私

- 终端内容、你打的字、审批内容在电脑和手机之间加密，中继解不开。
- 中继能看到两端的 IP、连接时间和流量大小。
- 普通源码构建没有锁屏推送，打开 App 查看新消息。
