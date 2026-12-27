<h1 align="center"><img src="assets/fibo-1024.png" alt="" width="40" align="absmiddle" /> Fibo</h1>

<div align="center">

### 8 个 Agent 同时跑，只有 1 个在等你。

Fibo 是原生 macOS 工作台。用独立终端运行 Claude Code、Codex 等 [12 种 Agent](#03--什么-agent-都能接)，按 <kbd>⌘J</kbd> 跳到需要你处理的会话。

[![Release](https://img.shields.io/github/v/release/majiayu000/fibo?style=flat-square&label=release)](https://github.com/majiayu000/fibo/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/majiayu000/fibo/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/majiayu000/fibo/actions/workflows/ci.yml)
[![Last commit](https://img.shields.io/github/last-commit/majiayu000/fibo?style=flat-square)](https://github.com/majiayu000/fibo/commits/main)
[![Commit activity](https://img.shields.io/github/commit-activity/m/majiayu000/fibo?style=flat-square)](https://github.com/majiayu000/fibo/pulse)
[![License](https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square)](LICENSE)

[![macOS 14+](https://img.shields.io/badge/macOS-14%2B%20·%20Apple%20silicon%20%26%20Intel-black?style=flat-square&logo=apple)](https://github.com/majiayu000/fibo/releases/latest) [![Windows preview](https://img.shields.io/badge/Windows-x64%20preview-black?style=flat-square)](https://github.com/majiayu000/fibo/releases/latest) [![Linux preview](https://img.shields.io/badge/Linux-Ubuntu%2024.04%20preview-black?style=flat-square)](https://github.com/majiayu000/fibo/releases/latest)
[![Homebrew](https://img.shields.io/badge/brew-majiayu000%2Ftap%2Ffibo-orange?style=flat-square&logo=homebrew)](https://github.com/majiayu000/homebrew-tap)
[![Rust](https://img.shields.io/badge/Rust-1.99-B7410E?style=flat-square&logo=rust&logoColor=white)](rust-toolchain.toml)
[![GPUI](https://img.shields.io/badge/UI-GPUI-084CCF?style=flat-square&logo=zedindustries&logoColor=white)](https://gpui.rs/)
[![libghostty](https://img.shields.io/badge/terminal-libghostty-3551F3?style=flat-square&logo=ghostty&logoColor=white)](https://github.com/ghostty-org/ghostty)
[![Website](https://img.shields.io/badge/website-fibo.page-111111?style=flat-square)](https://fibo.page/zh/)

[![12 agents built in](https://img.shields.io/badge/agents-12%20built%20in-555?style=flat-square)](#03--什么-agent-都能接)
[![Claude Code](https://img.shields.io/badge/-Claude%20Code-D97757?style=flat-square&logo=claude&logoColor=white)](#03--什么-agent-都能接)
[![Codex](https://img.shields.io/badge/-Codex-412991?style=flat-square)](#03--什么-agent-都能接)
[![Gemini CLI](https://img.shields.io/badge/-Gemini%20CLI-8E75B2?style=flat-square&logo=googlegemini&logoColor=white)](#03--什么-agent-都能接)
[![Cursor Agent](https://img.shields.io/badge/-Cursor%20Agent-000000?style=flat-square&logo=cursor&logoColor=white)](#03--什么-agent-都能接)
[![Grok Build](https://img.shields.io/badge/-Grok%20Build-000000?style=flat-square&logo=x&logoColor=white)](#03--什么-agent-都能接)
[![DeepSeek](https://img.shields.io/badge/-DeepSeek-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](#03--什么-agent-都能接)
[![Kimi Code](https://img.shields.io/badge/-Kimi%20Code-1A1A1A?style=flat-square)](#03--什么-agent-都能接)
[![Qoder CLI](https://img.shields.io/badge/-Qoder%20CLI-2E7D32?style=flat-square)](#03--什么-agent-都能接)
[![Hermes, Droid, Pi, oh-my-pi](https://img.shields.io/badge/-%2B%20Hermes%2C%20Droid%2C%20Pi%2C%20oh--my--pi-777?style=flat-square)](#03--什么-agent-都能接)

[安装](#安装) · [界面](#能做什么) · [官网](https://fibo.page/zh/) · [博客](https://fibo.page/blog/zh.html) · [问答](#常见问题) · [English](README.md)

<img src="docs/readme/eight.svg" alt="天台上从 1 只兔子变成 2、3、5、8 只。戴耳机的那只举手了，它有个问题要问你。" width="960" />

</div>

在 macOS 14 及以上版本，[下载 DMG](https://github.com/majiayu000/fibo/releases/latest)，Apple 芯片选 `arm64`，Intel 选 `x86_64`。打开后把 Fibo 拖进「应用程序」。也可以用 Homebrew 安装。

```sh
brew install --cask majiayu000/tap/fibo
```

1. 在 Fibo 欢迎页点「选择项目文件夹…」，选一个有 README 的项目。如果还没有 CLI，先看「安装说明」，装好后点「装好了，重新查找」。启动 Claude Code（`claude`）或 Codex（`codex`），按提示登录。
2. 让它「用一句话概括 README，不要修改文件」。按 <kbd>⌘T</kbd> 打开第二个终端，运行 `ls`。点左上角红色按钮关掉窗口，再打开 Fibo，两个标签应该都还在。
3. 左栏出现「要你处理」时，按 <kbd>⌘J</kbd> 跳回去。看到「等你回答」就在终端里回复。看到「等你验收」就核对摘要，再点「标记完成」。

## 能做什么

**用户登录后，要合并两个购物车吗？** Codex 正等你拿主意。按 <kbd>⌘J</kbd> 就能跳到左边的提问，另外 7 个会话继续跑。

<img src="docs/site/assets/shot-main.webp" alt="Fibo 示例工作台。左栏有 1 个会话要你处理、7 个在跑。Codex 正问是否合并购物车，右边的两个终端在调整结账页和测试优惠券。" width="900" />

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/readme/jump.svg" alt="四个终端里有一个亮起问号，按 ⌘J 跳到提问的会话。" width="100%" /><br />
      <b>谁在等我？</b> 按 <kbd>⌘J</kbd> 跳到下一个需要你处理的会话。
    </td>
    <td width="50%" valign="top">
      <img src="docs/readme/background.svg" alt="窗口关上后，兔子继续敲键盘。再次打开时，测试已经通过。" width="100%" /><br />
      <b>关掉窗口。</b> 终端留在后台，测试接着跑。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/readme/resume.svg" alt="电脑重启后，兔子回到有关 login.ts 的对话，继续回复。" width="100%" /><br />
      <b>电脑重启了？</b> 点「接着聊」，回到讨论 <code>login.ts</code> 的那段对话。
    </td>
    <td width="50%" valign="top">
      <img src="docs/readme/delegate.svg" alt="Claude 把审查任务交给 Codex，带翅膀的信封送回审查结果。" width="100%" /><br />
      <b>让 Codex 帮 Claude 审代码。</b> 开启自动汇报后，Fibo 会等原会话空闲再尝试送回结果。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/readme/worktrees.svg" alt="从 main 分出 cart 和 pay 两个工作树，两只兔子各改一份文件。" width="100%" /><br />
      <b>同一个仓库，两份工作目录。</b> 给购物车和支付各开一个 Git 工作树，两个 Agent 就能各改一份。
    </td>
    <td width="50%" valign="top">
      <img src="docs/readme/review.svg" alt="兔子用放大镜发现重试次数从 3 变成 9，核对并确认后恢复成 3。" width="100%" /><br />
      <b>重试 3 次，怎么变成了 9 次？</b> 看过差异，确认后就能还原这个文件。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/readme/machines.svg" alt="远端电脑上的兔子举起问号。本机左栏亮起，点开后显示同一条提问。" width="100%" /><br />
      <b>两台电脑，一个窗口。</b> 通过免密 SSH 连接另一台装有 Fibo 的电脑，点左栏就能打开远端会话。使用开发版远程终端时，先更新远端电脑上的 Fibo 后台，再更新本机。
    </td>
    <td width="50%" valign="top">
      <img src="docs/readme/checks.svg" alt="PR #42 的三项检查依次通过，兔子举起绿旗。" width="100%" /><br />
      <b>PR 的检查过了吗？</b> 开启 PR 查询并登录 <code>gh</code>，就能在看板卡片上看到 CI 结果。
    </td>
  </tr>
</table>

<div align="center">

<img src="docs/readme/phone.svg" alt="喝咖啡时收到 OpenCode 的单文件读取请求。在手机上核对 login.ts 的路径，确认允许一次，电脑上的 Agent 继续工作。" width="960" />

**咖啡还没喝完，Agent 又开工了。** 在通知里选「允许一次」，打开手机应用核对 `login.ts` 的完整路径，再确认。

<sub>图中演示的是 OpenCode 单文件读取审批。手机端需要自行构建、部署中继并配置推送。Android 锁屏按钮的修复在 v0.1.10 之后合入。<a href="#手机连接">查看配对和版本说明</a></sub>

</div>

### 01 · 一眼看出哪个 Agent 在等你

再看这组任务的鸟瞰图。购物车的问题还在**等你回答**，优惠券测试已经跑完，正在**等你验收**。看过结果，点「标记完成」，卡片才会移到**做完了**。

![鸟瞰图。3 个会话在跑，2 个要你处理，1 个停下了，2 个做完了。购物车等回答，优惠券测试等验收。](docs/site/assets/shot-board.webp)

- **要你处理**里有等回答、出错、待验收和中途停下的会话。按 <kbd>⌘J</kbd> 逐个切换。等后台任务返回的会话仍归在「在跑」里。
- **暂时顾不上？** 对单个会话选「稍后再看」，或把整个项目空间设为「先不管」。这段时间 <kbd>⌘J</kbd> 会跳过它们。
- 左栏、标签和窗格共用同一套[会话状态](crates/fibo-core/src/status.rs)。底栏还能查看 Codex、Claude 和 Grok 的额度。
- **PR 和 CI 状态**默认不显示。在会话所在的电脑上登录 `gh`，然后打开「设置 › 通用 › 查 PR 和 CI 状态」。

### 02 · 并行改代码，分别验收

在 Git 仓库里按 <kbd>⌘P</kbd>，选「在新 worktree 里新建终端」。选定起始分支，给工作树起个名字。要让 Codex 在独立目录里写测试，也可以在 Fibo 终端运行下面这条命令。

```sh
fibo run codex "给登录时合并购物车的逻辑补测试" --worktree=cart
```

「看改动」显示本轮对话记录里的编辑。「Git 改动」显示整个工作树的差异，包括脚本改动的文件。可以逐个文件标为「看过」。在支持还原的 macOS 和 Linux 文件系统上，Fibo 会先让你核对要撤销的未暂存文本改动，遇到冲突或无法核对的文件就跳过。[查看还原范围](docs/decisions/2026-12-12-guarded-file-restore.md)

### 03 · 什么 Agent 都能接

Fibo 直接支持以下 12 种 CLI。只需自行安装你要用的那几种。

- Claude Code、Codex、Gemini CLI、Cursor Agent、Grok Build、Qoder CLI
- DeepSeek Harness、Kimi Code、Hermes、Factory Droid、Pi、oh-my-pi

Fibo 读取各工具提供的会话记录和事件。[接入说明](docs/decisions/2026-11-07-more-agent-inputs.md)列出了不同工具的格式和状态判断方式。其他 CLI 可以用 JSON 插件接入，例如 [OpenCode](plugins/opencode/)。普通程序也能用 OSC 7501 协议报告状态。

```sh
printf '\033]7501;state=working:app=deploy:progress=30\033\\'
```

### 04 · Agent 能驱动 Fibo，也能互相派活

在 Fibo 终端里，Agent 可以用 `fibo` 查看其他终端、发送消息或派出任务。例如，让 Claude 把当前分支交给 Codex 审查。

```sh
fibo list
fibo run codex "审一下这个分支的改动，只列真正的 bug"
fibo --skill          # 给 Agent 的完整说明
```

<details>
<summary>派出去的任务，结果发到哪里？</summary>

开启自动汇报后，Fibo 会等父会话空闲，再尝试送回 `<fibo from=…>`。如果 `--json` 返回的 `report_to` 是 `null`，用 `fibo read <子终端编号>` 查看已经派出的任务。

自动汇报只发往原父终端里的原会话。后台交接后两者都还在，待发报告就能继续投递。电脑重启后，恢复对话会打开新终端。已经写入日志的答复可以在子会话历史里查看。

</details>

### 05 · 用插件改它，或者让 Agent 替你改

插件放在 `~/.config/fibo/plugins/`，可以添加右键菜单和 <kbd>⌘P</kbd> 命令，改变左栏排法、窗格信息和完成动画，接入状态通知、webhook、验证规则或其他 Agent CLI。

可以对终端里的 Agent 说「读一下 `fibo --skill plugins`，加一个右键命令，在旁边跑 `npm test`。」用下面的命令查看哪些插件已生效，以及其他插件没有加载的原因。

```sh
fibo plugins
```

## 安装

**macOS 14 及以上** · [发布页](https://github.com/majiayu000/fibo/releases/latest)提供已签名并通过 Apple 公证的安装包。Apple 芯片选 `Fibo-<版本>-arm64.dmg`，Intel 选 `Fibo-<版本>-x86_64.dmg`。打开后把 Fibo 拖进「应用程序」。Homebrew 会自动选择架构。

**Windows x64 预览版** · 从[发布页](https://github.com/majiayu000/fibo/releases/latest)下载 `Fibo-Setup-<版本>.exe`。只为当前用户安装，无需管理员权限。安装程序尚未签名，SmartScreen 可能提示「未知发布者」。安装后可在应用内点「立即更新」。**Windows 更新会关闭正在运行的终端，请先保存工作。**

**Ubuntu 24.04 预览版** · 下载对应架构的 `.deb`。例如，安装 v0.1.10 时，在下载目录运行 `sudo apt install ./fibo_0.1.10_amd64.deb`。arm64 机器改用 `fibo_0.1.10_arm64.deb`。有更新时，状态栏会给出发布页链接，下载新版重新安装即可。

[v0.1.10](https://github.com/majiayu000/fibo/releases/tag/v0.1.10) 的 Windows 和 Ubuntu 安装包都在 CI 上验证过。Windows 最近一次实机验证的是 0.1.4。Ubuntu 还在全新容器中安装和运行过，尚未在真实桌面上验收。

### 从源码构建

需要 macOS、Xcode、[Zig](https://ziglang.org/download/) 0.16.x 和 [rustup](https://rustup.rs)。Rust 版本固定在 [rust-toolchain.toml](rust-toolchain.toml)。

```sh
git clone https://github.com/majiayu000/fibo.git
cd fibo
./bootstrap.sh
DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer ./run.sh
```

`bootstrap.sh` 拉取固定版本的 GPUI 和 libghostty-rs。第一次构建还会下载 Ghostty 源码，需要等一会儿。

### 手机连接

桌面端可以独立使用，无需 Fibo 账号或服务器。手机端目前需要自行构建 Expo 应用和[自建中继](docs/relay/self-host.md)，还没有公开安装包或默认托管中继。

1. 桌面端和手机端使用同一次提交的代码。桌面版 v0.1.10 对应[这个版本的手机源码](https://github.com/majiayu000/fibo/tree/v0.1.10/mobile)。参见 [Android 安装与首次连接](docs/phone-app/install.md)。
2. 在桌面端「设置 › 手机与远程」填写中继地址和注册密钥，启用后用手机扫码配对。两端通过 Noise 端到端加密。
3. 要接收提醒，还需[配置推送](mobile/README.md#optional-phone-notifications)。Android 锁屏通知里的「允许一次」需要包含[这次修复](https://github.com/majiayu000/fibo/commit/0956503747374bef87279b1c7b67be103a483f16)的版本，v0.1.10 尚未包含。点通知正文只会打开对话。只有能核实的 OpenCode 单文件读取请求，才会提供图中的快捷审批。

## 常见问题

**和 tmux 有什么不同？**

两者都能让终端在窗口关掉后继续跑。Fibo 还会读取 Agent 的对话记录和事件，把提问和待验收的结果放进同一个队列，重启后也能接回保存过的对话。终端由 libghostty（Ghostty 的终端内核）绘制。模型和工具仍由各个 Agent 自己控制。

**Agent 没出现在左栏怎么办？**

1. 在 Fibo 的终端里启动 Agent。Fibo 在其他地方发现的会话，可能出现在看板或历史记录中，外部会话只读。
2. 如果用了沙盒、虚拟机等包装器，启动前设 `FIBO_AGENT=claude` 或 `FIBO_AGENT=codex`，让 Fibo 认得它。旧名 `MOORING_AGENT` 也可用。
3. 运行 `fibo explain <终端>` 看 Fibo 怎么读这块屏，用 `fibo hooks status` 检查 Agent 的 hook。

<details>
<summary>关窗口、退出或重启电脑，会话会怎样？</summary>

后台进程（`fibo serve`）负责运行终端。退出 Fibo 或窗口崩溃时，终端会继续跑。单独关闭一个终端会结束里面的进程。macOS 应用内更新会把终端交给新版后台，Windows 更新会关闭终端。

重启电脑会结束进程。对于支持恢复的会话，点「接着聊」可以在原目录重新打开那段对话。Fibo 会调用 `claude --resume`、`codex resume` 等命令，只带回支持的启动参数，例如模型和权限设置。Codex 的 `--remote` 和 `--no-daemon` 就不会带回。

</details>

<details>
<summary>怎么更新？</summary>

发布版默认每天向 GitHub 检查一次更新。可以点状态栏里的新版本，也可以在「设置 › 关于 › 检查更新」里操作。

- **Mac 安装包** · 点「立即更新」。Fibo 用 `SHA256SUMS` 校验 ZIP，检查 Fibo 的 Developer ID 签名（团队 `C5UWZ934C2`）并通过 Gatekeeper 后，再替换应用并重启。任何一项校验失败都会停止更新。如果应用所在目录没有写权限，请从发布页下载 DMG。
- **Homebrew** · 运行 `brew upgrade --cask fibo`。
- **Windows 安装版** · 先保存工作，再点「立即更新」。Fibo 用 `SHA256SUMS` 校验安装包，退出后运行安装程序。正在运行的终端会关闭。
- **Ubuntu** · 从状态栏的链接下载并安装新版 `.deb`。
- **源码构建** · 运行 `git pull` 后重新构建。

</details>

<details>
<summary>数据放在哪，会不会传出去？</summary>

全新安装时，终端数据和会话索引放在 `~/.local/share/fibo-workbench`，设置和插件放在 `~/.config/fibo`。Fibo 在本机读取 Agent 的对话记录。手机连接采用端到端加密。选择开启推送后，中继和 Expo 会收到设备令牌和通用事件信息。[查看推送内容](mobile/README.md#optional-phone-notifications)

每天一次的 GitHub API 更新检查可以在「设置 › 关于 › 自动检查更新」里关闭。手机中继只在你启用后才连接。

「查 PR 和 CI 状态」默认关闭。打开后，查看看板卡片、打开卡片详情或悬停在左栏会话上时，Fibo 会用会话所在电脑的 `gh` 查询 GitHub，每台电脑的每个目录每分钟最多查一次。未安装 `gh`、未登录或断网时不显示 PR 信息。其他联网操作取决于你使用的远程插件目录、webhook、SSH 电脑和插件。

</details>

<details>
<summary>Fibo 会改我的 Agent 配置吗？</summary>

可以用 `fibo hooks install` 或在「设置 › 通用」里安装 hook，也可以在欢迎页启动 Agent 时一起安装。欢迎页会写明改哪些配置文件，默认勾选安装，你可以取消勾选。`fibo hooks uninstall` 会移除 hook。不装时，Fibo 从对话记录和终端画面判断状态。

Mac 打包版启动时会在可写的 `/opt/homebrew/bin` 或 `/usr/local/bin` 中放一个 `fibo` 链接，并更新已有的 `mooring` 链接。如果 `~/.codex` 存在，还会往 `~/.codex/skills/fibo` 写一个 skill，告诉 Codex 怎么用 `fibo todo`。源码构建会跳过这两步。

运行 `fibo setup` 可以查看这些项目。删应用前运行 `fibo setup remove` 可以移除它们，以后启动也不会再放。运行 `fibo setup install` 可以恢复。

</details>

<details>
<summary>为什么检查 Docker 镜像时，macOS 反复询问 Fibo 能否访问其他 App 的数据？</summary>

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

</details>

<details>
<summary>以前用的是 Mooring 或 Keepline，要做什么？</summary>

Fibo 原名 Mooring，更早叫 Keepline，以前放在 [majiayu000/keepline](https://github.com/majiayu000/keepline) 的 `next/` 目录里。那个仓库保留了上一代的 Bun 命令行、网页仪表盘和 Tauri 菜单栏。

不用重来。Fibo 第一次启动时会把 `~/.config/mooring` 搬到 `~/.config/fibo`（原位置留一个链接），继续用旧的运行目录，让老后台把终端交接过来。`mooring` 命令和 `MOORING_*` 变量也照样认，终端里的程序另外还能读到 `FIBO_*`。原地更新的 App 文件夹名不变（还叫 `Mooring.app`）。App 的标识换了，macOS 会再问一次通知权限。Keepline 的 hook 条目还在的话，运行一次 `fibo hooks install`。

</details>

## 仓库结构

- `crates/fibo-app` 绘制 GPUI 窗口。`crates/fibo-host` 运行后台服务，提供 `fibo` 命令。
- `crates/fibo-core` 定义共用模型和协议。`crates/fibo-platform` 处理各操作系统的差异。
- `crates/fibo-plugin-host` 在沙盒里运行左栏插件。示例见 `plugins/`。
- `crates/fibo-remote` 和 `crates/fibo-relay` 负责 `mobile/` 里的 Expo 手机应用与桌面端的连接。
- `eval/` 包含终端渲染和协议检查工具。

遇到问题可以在 [GitHub Issues](https://github.com/majiayu000/fibo/issues) 反馈。

<div align="center">

<sub>如果 Fibo 让你少漏了一个 Agent，给这个仓库点个 ⭐，能让更多人找到它。</sub>

MIT License

</div>
