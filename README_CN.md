<h1 align="center"><img src="assets/fibo-1024.png" alt="" width="40" align="absmiddle" /> Fibo</h1>

<div align="center">

### 8 个 Agent 同时跑，只有 1 个在等你。

Fibo 是原生 macOS 工作台，能在独立终端里运行 Claude Code、Codex 等 [12 种 Agent](#03--什么-agent-都能接)。

[![Release](https://img.shields.io/github/v/release/majiayu000/fibo?style=flat-square&label=release)](https://github.com/majiayu000/fibo/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/majiayu000/fibo/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/majiayu000/fibo/actions/workflows/ci.yml)
[![Last commit](https://img.shields.io/github/last-commit/majiayu000/fibo?style=flat-square)](https://github.com/majiayu000/fibo/commits/main)
[![Commit activity](https://img.shields.io/github/commit-activity/m/majiayu000/fibo?style=flat-square)](https://github.com/majiayu000/fibo/pulse)
[![License](https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square)](LICENSE)

[![macOS 14+](https://img.shields.io/badge/macOS-14%2B%20·%20Apple%20silicon%20%26%20Intel-black?style=flat-square&logo=apple)](https://github.com/majiayu000/fibo/releases/latest) [![Windows preview](https://img.shields.io/badge/Windows-x64%20preview-black?style=flat-square)](https://github.com/majiayu000/fibo/releases/latest) [![Linux preview](https://img.shields.io/badge/Linux-Ubuntu%2024.04%20preview-black?style=flat-square)](https://github.com/majiayu000/fibo/releases/latest)
[![Homebrew](https://img.shields.io/badge/brew-majiayu000%2Ftap%2Ffibo-orange?style=flat-square&logo=homebrew)](https://github.com/majiayu000/homebrew-tap)
[![Rust](https://img.shields.io/badge/Rust-1.99-B7410E?style=flat-square&logo=rust&logoColor=white)](rust-toolchain.toml)
[![GPUI](https://img.shields.io/badge/UI-GPUI-084CCF?style=flat-square&logo=zedindustries&logoColor=white)](https://github.com/zed-industries/zed/tree/main/crates/gpui)
[![libghostty](https://img.shields.io/badge/terminal-libghostty-3551F3?style=flat-square&logo=ghostty&logoColor=white)](https://github.com/ghostty-org/ghostty)
[![Website](https://img.shields.io/badge/website-fibo.page-111111?style=flat-square)](https://fibo.page)

[![12 agents built in](https://img.shields.io/badge/agents-12%20built%20in-555?style=flat-square)](#03--什么-agent-都能接)
[![Claude Code](https://img.shields.io/badge/-Claude%20Code-D97757?style=flat-square&logo=claude&logoColor=white)](#03--什么-agent-都能接)
[![Codex](https://img.shields.io/badge/-Codex-412991?style=flat-square)](#03--什么-agent-都能接)
[![Gemini CLI](https://img.shields.io/badge/-Gemini%20CLI-8E75B2?style=flat-square&logo=googlegemini&logoColor=white)](#03--什么-agent-都能接)
[![Cursor Agent](https://img.shields.io/badge/-Cursor%20Agent-000000?style=flat-square&logo=cursor&logoColor=white)](#03--什么-agent-都能接)
[![Grok Build](https://img.shields.io/badge/-Grok%20Build-000000?style=flat-square&logo=x&logoColor=white)](#03--什么-agent-都能接)
[![DeepSeek](https://img.shields.io/badge/-DeepSeek-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](#03--什么-agent-都能接)
[![Kimi Code](https://img.shields.io/badge/-Kimi%20Code-1A1A1A?style=flat-square)](#03--什么-agent-都能接)
[![Qoder CLI](https://img.shields.io/badge/-Qoder%20CLI-2E7D32?style=flat-square)](#03--什么-agent-都能接)
[![and more](https://img.shields.io/badge/-%2B%20Hermes%2C%20Droid%2C%20Pi%2C%20OpenCode-777?style=flat-square)](#03--什么-agent-都能接)

[安装](#安装) · [界面](#能做什么) · [官网](https://fibo.page) · [博客](https://fibo.page/blog/zh.html) · [问答](#常见问题) · [English](README.md)

<img src="docs/readme/eight.svg" alt="天台上从 1 只兔子变成 2、3、5、8 只。戴耳机的那只举手了，它有个问题要问你。" width="960" />

</div>

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/readme/jump.svg" alt="四个终端里有一个亮起问号，按下 ⌘J 后跳到提问的会话。" width="100%" /><br />
      <b>谁在等我？</b> 按 <kbd>⌘J</kbd> 跳到下一个等你的会话。
    </td>
    <td width="50%" valign="top">
      <img src="docs/readme/background.svg" alt="关掉窗口，兔子还在敲键盘。再打开时，测试已经通过。" width="100%" /><br />
      <b>关掉窗口。</b> 终端还在，测试在后台接着跑。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/readme/resume.svg" alt="电脑重启后，点击接着聊。之前讨论的 login.ts 和新回复出现在同一段对话里。" width="100%" /><br />
      <b>重启后点「接着聊」。</b> 回到讨论 <code>login.ts</code> 的那段对话。
    </td>
    <td width="50%" valign="top">
      <img src="docs/readme/delegate.svg" alt="Claude 把审查任务交给 Codex，Codex 完成后把结果送回。" width="100%" /><br />
      <b>Claude 派活，Codex 审代码。</b> 可配置自动汇报。
    </td>
  </tr>
</table>

<div align="center">

<img src="docs/readme/phone.svg" alt="去喝咖啡时，手机收到提醒。打开会话核对读取 login.ts 的请求，确认后电脑上的 Agent 继续工作。" width="960" />

**咖啡还没喝完，Agent 又开工了。** 在[配对的手机](mobile/)上打开提醒，核对文件，再点「允许一次」。

<sub>手机端需自行构建并自建中继，接收提醒还需配置推送。图中是 OpenCode 的单文件读取请求。</sub>

<sub>如果 Fibo 让你少漏了一个 Agent，给这个仓库点个 ⭐，能让更多人找到它。</sub>

</div>

---

> 最新版 [v0.1.10](https://github.com/majiayu000/fibo/releases/latest) 支持 macOS 14 及以上的 Apple 芯片和 Intel Mac，已签名并通过 Apple 公证。Windows x64 和 Ubuntu 24.04（x64、arm64）为预览版。本次在 CI 上验证，Windows 旧版也做过实机测试。Windows 安装程序尚未签名。Fibo 原名 Mooring，更早叫 Keepline，之前放在 [majiayu000/keepline](https://github.com/majiayu000/keepline) 的 `next/` 目录里；那个仓库保留上一代（Bun 命令行、网页仪表盘、Tauri 菜单栏）。

## 安装

从[最新发布](https://github.com/majiayu000/fibo/releases/latest)下载：Apple 芯片用 `Fibo-<版本>-arm64.dmg`，Intel 的 Mac 用 `Fibo-<版本>-x86_64.dmg`，把 Fibo 拖进「应用程序」；或者用 Homebrew，它会自己选对的那个：

```sh
brew install --cask majiayu000/tap/fibo
```

打开 Fibo，在它的终端里运行 `claude` 或 `codex`，会话就会出现在左栏。从 GitHub 下载的发布版会自己更新，用 Homebrew 装的用 `brew upgrade --cask fibo` 更新（见[常见问题](#常见问题)里的「怎么更新」）。

**Windows（预览版）：** 运行 `Fibo-Setup-<版本>.exe`，只装给当前用户，不用管理员权限。安装程序还没有代码签名，SmartScreen 会提示「未知发布者」：点「更多信息」，再点「仍要运行」。Windows 版不会自己更新，要更新就运行新版安装程序；更新前先结束 Fibo 里的终端：Windows 上的后台还不能把终端交给新版本。0.1.4 在真 Windows x64 机器上试过。

**Linux（预览版）：** Ubuntu 24.04，x64 或 arm64：`sudo apt install ./fibo_<版本>_amd64.deb`（或 `fibo_<版本>_arm64.deb`）。不会自己更新：和 Mac 版一样每天向 GitHub 查一次，有新版本时状态栏显示并给出发布页链接；要更新就装新版的包。目前在 CI 和全新容器里装过、跑过，还没在真桌面上试。

### 从源码构建

需要 macOS、Xcode、[Zig](https://ziglang.org/download/) 0.16.x 和 [rustup](https://rustup.rs)（Rust 版本固定在 `rust-toolchain.toml`）。

```sh
git clone https://github.com/majiayu000/fibo.git
cd fibo
./bootstrap.sh            # 拉取固定版本的 GPUI 和 libghostty 源码
DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer ./run.sh
```

第一次构建还会下载 Ghostty 源码，要等一会儿。在 Fibo 的终端里运行 `claude` 或 `codex`，会话就会出现在左栏。

## 能做什么

<img src="docs/site/assets/shot-main.webp" alt="Fibo 三个窗格：Codex 等你回答、Claude Code 在跑、Codex 等你验收；侧栏列出要你处理 3 个、在跑 2 个" width="900" />

### 01 · 一眼看出哪个 Agent 在等你

每个会话只有一个状态，左栏、标签、窗格和看板上的说法一致：**等你回答**（提问或审批）、**在跑**、**等你验收**（一轮跑完）、**做完了**。一轮跑完不等于活干完了，只有你点了标记完成才算做完。鸟瞰把所有会话按列摊开，底栏显示 Codex、Claude、Grok 的额度。

![鸟瞰：会话按待办、在跑、要你处理、停下了、做完了分列](docs/site/assets/shot-board.webp)

### 02 · 关掉窗口，它们照样跑

终端跑在后台进程（`fibo serve`）里，不在窗口里。退出、更新或 App 崩溃，再打开时终端都还在（Windows 预览版更新前要先结束终端）。连后台也没了（比如重启电脑）时，被打断的会话会显示**接着聊**：点一下就用 `claude --resume` 或 `codex resume` 回到同一段对话，启动时带的参数也一起带上。

### 03 · 什么 Agent 都能接

内置 Claude Code、Codex、Grok Build、Cursor Agent、Qoder CLI，以及 Hermes、Factory Droid、Pi、oh-my-pi、DeepSeek Harness、Kimi Code、Gemini CLI。Fibo 读取各工具提供的会话记录和事件；各新增工具的父子关系、格式和状态边界见[接入说明](docs/decisions/2026-11-07-more-agent-inputs.md)。别的 CLI 用一个 JSON 插件接入（自带 OpenCode 示例）。任何程序都能用 OSC 7501 状态协议，一行 `printf` 报告自己的状态：

```sh
printf '\033]7501;state=working:app=deploy:progress=30\033\\'
```

### 04 · Agent 能驱动 Fibo，也能互相派活

在 Fibo 终端里，Agent 可以用 `fibo` 命令读别的终端、给别的 Agent 发话。`fibo run` 派另一个 Agent 去做一件事。设置好自动汇报后，Fibo 会在父会话空闲时尝试送回 `<fibo from=…>` 汇报。若 `--json` 返回的 `report_to` 为 `null`，用 `fibo read <子终端编号>` 查看已派出的任务。

自动回报只发往原父终端里的原会话，两者在宿主热接管后仍在时，待发报告可以继续投递。冷重启后恢复对话会打开新终端，已写入日志的答复可在子会话历史里查看。

```sh
fibo list
fibo run codex "审一下这个分支的改动，只列真正的 bug"
fibo --skill          # 写给 Agent 看的完整说明
```

### 05 · 用插件改它，或者让 Agent 替你改

插件就是 `~/.config/fibo/plugins/` 下的普通文件：右键菜单和 ⌘P 里的命令、左栏排法、窗格上显示的信息、状态变化时的 hook（通知、webhook）、验证规则、完成动画、新的 Agent CLI。直接跟终端里的 Agent 说，比如「加一个右键命令，在旁边跑 npm test」，它会读 `fibo --skill plugins`，写好插件并检查：

```sh
fibo plugins          # 哪些插件生效了，没生效的为什么
```

## 常见问题

**和 tmux、和普通终端 App 有什么不同？**
tmux 能让终端在窗口关掉后继续跑，Fibo 的后台也一样。tmux 和终端 App 给你看的是屏幕上的字，它们不知道里面的 Agent 在做什么。Fibo 读每个 Agent 自己的会话记录和事件，所以能说出哪个会话在等你、哪个在跑、哪个刚结束一轮，把它们放在同一块看板上，重启电脑后接回的是原来那段对话，不是一个空 shell。终端本身由 libghostty（Ghostty 的终端内核）绘制。Fibo 不碰 Agent 的模型和循环。

**Agent 没出现在左栏。**
1. 要在 Fibo 的终端里运行；在别处启动的会话只在看板上以「外部·只读」出现。
2. 套在包装器（沙盒、虚拟机）里运行时，启动前设 `FIBO_AGENT=claude`（或 `codex` 等），让 Fibo 认得它；旧名 `MOORING_AGENT` 也认。
3. `fibo explain <终端>` 看 Fibo 怎么读这块屏；`fibo hooks status` 看 Agent 的 hook 装了没有、是不是最新。

**为什么检查 Docker 镜像时，macOS 反复询问 Fibo 能否访问其他 App 的数据？**
在 Fibo 终端里调用 Docker 时，Docker Desktop 的凭据助手可能访问 Docker 的受保护数据。macOS 会把这次访问归到承载终端的 Fibo 名下。点过「允许」以后，下一个凭据助手进程仍可能触发弹窗。

使用 `docker buildx imagetools inspect` 时，可以给这条命令指定一份独立的 [Docker CLI 配置](https://docs.docker.com/reference/cli/docker/)，使用 [macOS 钥匙串助手](https://docs.docker.com/reference/cli/docker/login/#credential-stores)。以下示例要求 Docker Desktop 安装在 `/Applications`，且 `PATH` 中能找到 `docker-credential-osxkeychain`。

```sh
fibo_docker_config=$(mktemp -d)
cat > "${fibo_docker_config:?}/config.json" <<'JSON'
{
  "credsStore": "osxkeychain",
  "cliPluginsExtraDirs": ["/Applications/Docker.app/Contents/Resources/cli-plugins"]
}
JSON
docker --config "${fibo_docker_config:?}" buildx imagetools inspect docker.io/library/alpine:3.22
```

后续查询可以继续传入同一个 `--config "$fibo_docker_config"`。如果私有镜像仓库需要登录，用 `docker --config "$fibo_docker_config" login <registry>` 将凭据存入钥匙串。

**以前用的是 Mooring 或 Keepline，要做什么？**
不用重来。Fibo 第一次启动时会把 `~/.config/mooring` 搬到 `~/.config/fibo`（原位置留一个链接），继续用旧的运行目录，让老后台把终端交接过来；`mooring` 命令和 `MOORING_*` 变量也照样认，终端里的程序另外还能读到 `FIBO_*`。原地更新的 App 文件夹名不变（还叫 `Mooring.app`）；App 的标识换了，macOS 会再问一次通知权限。Keepline 的 hook 条目还在的话，运行一次 `fibo hooks install`。

**退出、更新或重启会怎样？**
退出或更新 App，终端都继续跑（Windows 预览版更新前要先结束终端）。重启电脑会结束它们，被打断的会话会提示在原目录接着聊。

**有 Windows 或 Linux 版吗？**
Apple silicon 或 Intel 的 Mac，macOS 14 及以上。Windows x64 和 Ubuntu 24.04（x64、arm64）在发布页有预览版安装包：Windows 靠运行新版安装程序更新，Linux 只提示并给发布页链接，Windows 安装程序还没有代码签名。Windows 预览版最近一次在真 Windows 机器上试的是 0.1.4，Linux 预览版目前只在 CI 上试过。

**数据放在哪，会不会传出去？**
终端和会话索引在 `~/.local/share/fibo-workbench`，设置和插件在 `~/.config/fibo`。Fibo 只读 Agent 自己的对话记录，不上传。手机中继要你自己开启，内容端到端加密。

App 只会自动检查更新，每天最多向 GitHub API 查询一次最新版本。可在「设置 › 关于 › 自动检查更新」里关掉。手机中继要你开启后才连。

「设置 › 通用 › 查 PR 和 CI 状态」默认关闭。打开后，查看看板卡片、打开卡片详情或悬停在侧栏会话上时，Fibo 会用会话所在电脑的 `gh` 查询 GitHub，每台电脑的每个目录每分钟最多查一次。未安装 `gh`、未登录或断网时不显示 PR 信息。其余联网由你触发，包括获取远程插件目录、添加的 webhook 和 SSH 电脑，以及安装的插件。

**怎么更新？**
发布版每天向 GitHub 查一次，有新版本时状态栏会显示，点它或在「设置 › 关于 › 检查更新」里更新。Fibo 下载发布的 zip，按发布里的 `SHA256SUMS` 校验，确认是 Fibo 的 Developer ID（团队 `C5UWZ934C2`）签名并通过 Gatekeeper，再把它换到正在运行的 App 的位置并重启；终端都继续运行。任何一项校验不通过都不会安装。用 Homebrew 装的请运行 `brew upgrade --cask fibo`；App 所在的文件夹没有写权限（比如 App 属于 root）时请从发布页下载。从源码运行的版本不自动更新，`git pull` 后重新构建。

**Fibo 会改我的 Agent 配置吗？**
hook 只在你安装时才写进 Agent 的配置文件：`fibo hooks install`、「设置 › 通用」，或在第一次打开的欢迎页里勾着「启动时一起装上」启动 Agent（默认勾着，页面上写明改哪个文件）。`fibo hooks uninstall` 会移除。不装 hook 时，状态从对话记录和画面读。

hook 之外，打包版每次启动还会准备命令行：`/opt/homebrew/bin` 或 `/usr/local/bin` 可写时，在里面放一个 `fibo` 链接（以前装过 Mooring 的还会更新原有的 `mooring` 链接）；有 `~/.codex` 时，往 `~/.codex/skills/fibo` 写一个 skill，告诉 Codex 怎么用 `fibo todo`。`fibo setup` 看放了哪些；`fibo setup remove` 全部拿掉，以后启动也不再放（删 App 之前跑一次，就不会留下指向空处的链接），`fibo setup install` 放回来。从源码构建的不做这两件事。

**怎么用手机连过来？**
桌面端在本机完全独立运行，不需要账号或服务器。想在离开电脑时用手机看状态、审批或发话，现阶段请按[自建中继说明](docs/relay/self-host.md)部署 `fibo-relay`，在「设置 › 手机与远程」填入中继地址，再用仓库 [`mobile/`](mobile/) 下的 Expo 应用扫码配对；两端之间用 Noise 端到端加密，中继读不到内容。手机 App 目前要从源码编译，还没有公开的安装包，也没有默认的托管中继。

## 仓库结构

- `crates/fibo-app` 是 GPUI 窗口，`crates/fibo-host` 是后台和 `fibo` 命令，`crates/fibo-core` 是共用的模型和协议，`crates/fibo-platform` 收着所有跟操作系统有关的代码（macOS、Windows、Linux 各一份），`crates/fibo-plugin-host` 在沙盒里运行左栏插件，`crates/fibo-remote`、`fibo-relay` 是手机连接和中继。
- `plugins/` 是示例插件，`mobile/` 是手机聊天 App（Expo），`eval/` 是终端和协议的检查工具。

问题反馈：[GitHub Issues](https://github.com/majiayu000/fibo/issues)。

<div align="center">

MIT License

</div>
