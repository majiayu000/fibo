<h1 align="center"><img src="assets/fibo-1024.png" alt="" width="40" align="absmiddle" /> Fibo</h1>

<div align="center">

### 8 agents. Only 1 needs you.

Fibo is a native macOS workbench for Claude Code, Codex and [10 more agents](#03--any-agent-cli). Run them in real terminals. Press <kbd>⌘J</kbd> to see who needs you.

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
[![Website](https://img.shields.io/badge/website-fibo.page-111111?style=flat-square)](https://fibo.page)

[![12 agents built in](https://img.shields.io/badge/agents-12%20built%20in-555?style=flat-square)](#03--any-agent-cli)
[![Claude Code](https://img.shields.io/badge/-Claude%20Code-D97757?style=flat-square&logo=claude&logoColor=white)](#03--any-agent-cli)
[![Codex](https://img.shields.io/badge/-Codex-412991?style=flat-square)](#03--any-agent-cli)
[![Gemini CLI](https://img.shields.io/badge/-Gemini%20CLI-8E75B2?style=flat-square&logo=googlegemini&logoColor=white)](#03--any-agent-cli)
[![Cursor Agent](https://img.shields.io/badge/-Cursor%20Agent-000000?style=flat-square&logo=cursor&logoColor=white)](#03--any-agent-cli)
[![Grok Build](https://img.shields.io/badge/-Grok%20Build-000000?style=flat-square&logo=x&logoColor=white)](#03--any-agent-cli)
[![DeepSeek](https://img.shields.io/badge/-DeepSeek-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](#03--any-agent-cli)
[![Kimi Code](https://img.shields.io/badge/-Kimi%20Code-1A1A1A?style=flat-square)](#03--any-agent-cli)
[![Qoder CLI](https://img.shields.io/badge/-Qoder%20CLI-2E7D32?style=flat-square)](#03--any-agent-cli)
[![Hermes, Droid, Pi, oh-my-pi](https://img.shields.io/badge/-%2B%20Hermes%2C%20Droid%2C%20Pi%2C%20oh--my--pi-777?style=flat-square)](#03--any-agent-cli)

[Install](#install) · [Screenshots](#what-it-does) · [Website](https://fibo.page) · [Blog](https://fibo.page/blog/) · [FAQ](#faq) · [中文](README_CN.md)

<img src="docs/readme/eight.svg" alt="One, two, three, five, eight rabbits open terminals on a rooftop. Only the one in headphones raises a paw." width="960" />

</div>

On macOS 14 or later, [download the DMG](https://github.com/majiayu000/fibo/releases/latest) for Apple silicon (`arm64`) or Intel (`x86_64`) and drag Fibo to Applications. Or install with Homebrew.

```sh
brew install --cask majiayu000/tap/fibo
```

1. On Fibo’s welcome screen, click **Choose project folder…** and pick a project with a README. If you need a CLI, click **Install guide**, then **Installed? Look again** after installing it. Start Claude Code (`claude`) or Codex (`codex`) and sign in if prompted.
2. Ask “Summarize the README in one sentence without editing files.” Press <kbd>⌘T</kbd> to open a second terminal and run `ls`. Close the window with the red button and reopen Fibo. Both tabs should still be there.
3. When **Needs you** appears in the sidebar, press <kbd>⌘J</kbd>. If the agent is **Waiting for you**, answer in its terminal. When it’s **Ready for review**, check the summary and click **Mark done**.

## What it does

**Should signing in merge both carts?** Codex is waiting for your call. Press <kbd>⌘J</kbd> to jump to the question on the left. The other seven sessions keep running.

<img src="docs/site/assets/shot-main.webp" alt="Fibo sample workspace with one session under Needs you and seven under Running. Codex asks whether to merge two carts while other agents work on checkout and test coupons." width="900" />

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/readme/jump.svg" alt="One of four terminals lights up. Command J brings the rabbit with a question into focus." width="100%" /><br />
      <b>Who needs me?</b> Press <kbd>⌘J</kbd> to jump to the next waiting session.
    </td>
    <td width="50%" valign="top">
      <img src="docs/readme/background.svg" alt="The window closes. The rabbit keeps typing and the tests pass." width="100%" /><br />
      <b>Close the window.</b> Your terminals stay alive and your tests keep running.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/readme/resume.svg" alt="After a restart the rabbit reopens the conversation about login.ts and adds a reply." width="100%" /><br />
      <b>Rebooted?</b> Pick up the conversation about <code>login.ts</code> where you left off.
    </td>
    <td width="50%" valign="top">
      <img src="docs/readme/delegate.svg" alt="Claude asks Codex for a review. A winged envelope carries the report back." width="100%" /><br />
      <b>Claude asks Codex for a review.</b> Enable automatic reports to get the result back.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/readme/worktrees.svg" alt="Two paths grow from main. The rabbits edit separate files in the cart and pay worktrees." width="100%" /><br />
      <b>Same repo, separate worktrees.</b> Two agents can edit their own copies of the same file.
    </td>
    <td width="50%" valign="top">
      <img src="docs/readme/review.svg" alt="A rabbit spots a change from three retries to nine and confirms a restore to three." width="100%" /><br />
      <b>Nine retries instead of three?</b> Check the diff and confirm before restoring a file.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/readme/machines.svg" alt="A remote rabbit asks a question. The laptop highlights that session and opens the same question." width="100%" /><br />
      <b>Two Macs, one window.</b> Connect over passwordless SSH and open the other Mac’s Fibo sessions here. For remote terminals on development builds, update the Fibo host on the other Mac first, then update this Mac.
    </td>
    <td width="50%" valign="top">
      <img src="docs/readme/checks.svg" alt="Three checks pass on PR #42. A rabbit raises a green flag." width="100%" /><br />
      <b>Did CI pass?</b> Turn on PR checks and sign in to <code>gh</code> to see results on the board.
    </td>
  </tr>
</table>

<div align="center">

<img src="docs/readme/phone.svg" alt="Over coffee, review OpenCode’s request to read login.ts on a paired phone. Confirm once and the agent continues on the computer." width="960" />

**Stay for coffee.** Choose *Allow once* on the notification, check the full path to `login.ts` in the phone app, then confirm.

<sub>Shown with an OpenCode request to read one file. You need a source build, your own relay and push notifications. The Android lock-screen action was fixed after v0.1.10. <a href="#phone-setup">See phone setup and versions</a>.</sub>

</div>

### 01 · See which agent needs you

A few minutes later, the cart question is still **Waiting for you**. The coupon tests have finished and are **Ready for review**. After you check the result, click **Mark done** to move that card to **Done**.

![The board shows three running sessions, two that need you, one stopped and two done. The cart question and coupon tests both need attention.](docs/site/assets/shot-board.webp)

- **Needs you** collects questions, approvals, errors, finished turns awaiting review and interrupted turns. Press <kbd>⌘J</kbd> to go through them. Sessions waiting on background work stay under **Running**.
- **Busy right now?** Snooze one session or choose **Quiet** for a whole project space. <kbd>⌘J</kbd> skips them while they’re set aside.
- The sidebar, tabs and panes share the same [session states](crates/fibo-core/src/status.rs). Check the status bar for Codex, Claude and Grok quotas.
- **PR and CI status** is off by default. Sign in to `gh` on the computer running the session, then enable **Settings › General › Check PR and CI status**.

### 02 · Work in parallel and review each change

In a Git repository, press <kbd>⌘P</kbd> and choose **New terminal in a new worktree**. Pick a starting branch and name the worktree. You can also delegate a task in a fresh worktree from a Fibo terminal.

```sh
fibo run codex "Test how we merge carts at sign-in" --worktree=cart
```

**Changes** shows edits in this turn’s transcript. **Git changes** shows the whole worktree, including edits made by scripts. Mark files as reviewed as you go. On supported macOS and Linux filesystems you can preview and confirm a restore of unstaged text changes. Fibo skips conflicts and files it can’t verify. [Restore limits](docs/decisions/2026-12-12-guarded-file-restore.md) (in Chinese).

### 03 · Any agent CLI

Fibo includes support for 12 CLIs. Install the agents you use separately.

- Claude Code, Codex, Gemini CLI, Cursor Agent, Grok Build, Qoder CLI
- DeepSeek Harness, Kimi Code, Hermes, Factory Droid, Pi, oh-my-pi

Fibo reads each tool’s session records and events. See the [integration notes](docs/decisions/2026-11-07-more-agent-inputs.md) (in Chinese) for supported formats and state signals. Add other CLIs with a JSON plugin like [OpenCode](plugins/opencode/). Any program can report its state over OSC 7501.

```sh
printf '\033]7501;state=working:app=deploy:progress=30\033\\'
```

### 04 · Give another agent a task

An agent in a Fibo terminal can use `fibo` to read other terminals, send messages and delegate work. For example, Claude can ask Codex to review the current branch.

```sh
fibo list
fibo run codex "Review the diff on this branch and list real bugs only"
fibo --skill          # full guide for agents
```

<details>
<summary>Where does the report go?</summary>

With automatic reporting enabled, Fibo waits for the parent session to go idle before trying to deliver a `<fibo from=…>` report. If `--json` returns `null` for `report_to`, use `fibo read <child-id>` to check the existing task.

Reports go only to the original conversation in the original parent terminal. Queued reports can still arrive if both survive a host handover. Resuming after a reboot opens a new terminal. Look in the child session’s history for replies already written to its log.

</details>

### 05 · Customize Fibo with plugins

Plugins in `~/.config/fibo/plugins/` can add commands to the pane menu and <kbd>⌘P</kbd>, change the sidebar layout or completion animation, add details to a pane, send notifications and webhooks, run verification rules or integrate another agent CLI.

Try asking your agent to “Read `fibo --skill plugins` and add a menu item that runs `npm test` beside this pane.” The following command shows which plugins loaded and why others didn’t.

```sh
fibo plugins
```

## Install

**macOS 14 or later** · Download a signed and notarized DMG from the [latest release](https://github.com/majiayu000/fibo/releases/latest). Choose `Fibo-<version>-arm64.dmg` for Apple silicon or `Fibo-<version>-x86_64.dmg` for Intel. Drag Fibo to Applications. Homebrew selects the right build automatically.

**Windows x64 preview** · Download `Fibo-Setup-<version>.exe` from the [release page](https://github.com/majiayu000/fibo/releases/latest). It installs for your user without admin rights. The installer is unsigned, so SmartScreen may show an unknown publisher warning. Installed copies offer **Update Now** in the app. **Save your work first. A Windows update closes running terminals.**

**Ubuntu 24.04 preview** · Download the `.deb` for your architecture. For example, to install v0.1.10, run `sudo apt install ./fibo_0.1.10_amd64.deb` in the download directory. On arm64, use `fibo_0.1.10_arm64.deb` instead. The status bar links to new releases. Download and install the new package to update.

The [v0.1.10](https://github.com/majiayu000/fibo/releases/tag/v0.1.10) Windows and Ubuntu installers were tested on CI runners. The last Windows version tested on a physical PC was 0.1.4. The Ubuntu build has also run in a fresh container and still needs testing on a physical desktop.

### Build from source

You need macOS, Xcode, [Zig](https://ziglang.org/download/) 0.16.x and [rustup](https://rustup.rs). The Rust version is pinned in [rust-toolchain.toml](rust-toolchain.toml).

```sh
git clone https://github.com/majiayu000/fibo.git
cd fibo
./bootstrap.sh
DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer ./run.sh
```

`bootstrap.sh` fetches pinned GPUI and libghostty-rs sources. The first build also downloads Ghostty and can take a while.

### Phone setup

The desktop works locally without a Fibo account or server. The Expo phone app requires a source build and a [self-hosted relay](docs/relay/self-host.en.md). There’s no public mobile installer or default hosted relay yet.

1. Use the same commit on both devices. For desktop v0.1.10, build the [matching phone source](https://github.com/majiayu000/fibo/tree/v0.1.10/mobile). See [Android setup and first connection](docs/phone-app/install.en.md).
2. Under **Settings › Phone & remote** on the desktop, enter the relay URL and registration key, enable the connection and scan the pairing QR code with the phone. Noise encrypts the connection end to end.
3. For alerts, [configure push notifications](mobile/README.md#optional-phone-notifications). The Android lock-screen action needs a build that includes [this fix](https://github.com/majiayu000/fibo/commit/0956503747374bef87279b1c7b67be103a483f16), which landed after v0.1.10. Tapping the notification body simply opens the conversation. Only a verified OpenCode request to read a single file offers the shortcut shown above.

## FAQ

**How does Fibo compare with tmux?**

Both can keep a terminal running after you close its window. Fibo also reads agent transcripts and events, puts questions and finished turns in one queue, and can reopen recorded conversations after a reboot. Its terminals use libghostty, Ghostty’s terminal core. Each agent still controls its own model and tools.

**Why is my agent missing from the sidebar?**

1. Run it in a Fibo terminal. Sessions discovered outside Fibo may appear as read-only entries on the board or in history.
2. If you use a wrapper such as a sandbox or VM, set `FIBO_AGENT=claude` or `FIBO_AGENT=codex` before starting it. The old name `MOORING_AGENT` also works.
3. Run `fibo explain <terminal>` to see how Fibo read the screen and `fibo hooks status` to check the agent’s hooks.

<details>
<summary>What survives closing the window, quitting or restarting?</summary>

The background host (`fibo serve`) keeps terminals running when you quit Fibo or its window crashes. Closing an individual terminal ends its process. On macOS, an in-app update hands running terminals to the new host. A Windows update closes them.

Restarting the computer ends the processes. For supported sessions, open the interrupted conversation again in its original directory. Fibo uses the CLI’s resume command, such as `claude --resume` or `codex resume`. It carries over supported options like the model and permission settings. For example, Codex skips `--remote` and `--no-daemon`.

</details>

<details>
<summary>How do I update?</summary>

By default, release builds check GitHub for updates once a day. Click a new version in the status bar or go to **Settings › About › Check for updates**.

- **Mac DMG** · Choose **Update Now**. Fibo checks the ZIP against `SHA256SUMS`, verifies Fibo’s Developer ID signature (team `C5UWZ934C2`) and runs Gatekeeper before replacing and restarting the app. If verification fails, the update stops. If the app’s folder isn’t writable, download the DMG from the release page.
- **Homebrew** · Run `brew upgrade --cask fibo`.
- **Windows installer** · Save your work before clicking **Update Now**. Fibo checks the installer against `SHA256SUMS` and runs it after exiting. Running terminals close.
- **Ubuntu** · Follow the status bar link to download and install a new `.deb`.
- **Source build** · Run `git pull` and rebuild.

</details>

<details>
<summary>Where does my data go?</summary>

A new install keeps terminal data and the session index in `~/.local/share/fibo-workbench`, and settings and plugins in `~/.config/fibo`. Fibo reads agent transcripts locally. A phone connection uses end-to-end encryption. Optional push delivery sends a device token and generic event metadata to the relay and Expo. [What push notifications contain](mobile/README.md#optional-phone-notifications).

Turn off the daily GitHub API request under **Settings › About › Check for updates automatically**. The relay connects only when you enable it.

**Check PR and CI status** is off by default. When enabled, viewing a board card, opening its details or hovering over a sidebar session uses `gh` on that session’s computer to query GitHub, at most once a minute per folder per computer. If `gh` is missing, signed out or offline, Fibo shows no PR information. Other network activity depends on the remote plugin catalog, webhooks, SSH computers and plugins you use.

</details>

<details>
<summary>Does Fibo change my agent settings?</summary>

You can install hooks with `fibo hooks install`, in **Settings › General**, or when launching an agent from the welcome screen. The welcome screen names the files it will change and selects hook installation by default. Clear the checkbox to skip it. `fibo hooks uninstall` removes the hooks. Without them, Fibo infers state from transcripts and the screen.

On startup, the packaged Mac app links `fibo` into `/opt/homebrew/bin` or `/usr/local/bin` when writable and updates an existing `mooring` link. If `~/.codex` exists, it adds a skill at `~/.codex/skills/fibo` for the `fibo todo` commands. Source builds skip this setup.

Run `fibo setup` to inspect these items. Run `fibo setup remove` before deleting the app to remove them and disable future setup. Use `fibo setup install` to restore them.

</details>

<details>
<summary>Why does macOS keep asking whether Fibo can access other apps' data when I inspect Docker images?</summary>

Docker Desktop's credential helper can access Docker's protected app data when it runs under a Fibo terminal. macOS can name Fibo in the dialog because it hosts the terminal. A new helper process can trigger the prompt again even after you click Allow.

For `docker buildx imagetools inspect`, use a separate [Docker CLI configuration](https://docs.docker.com/reference/cli/docker/) with the [macOS Keychain helper](https://docs.docker.com/reference/cli/docker/login/#credential-stores). This example assumes Docker Desktop is in `/Applications` and `docker-credential-osxkeychain` is on your `PATH`.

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

Pass the same `--config "$fibo_docker_config"` for subsequent inspections. If a private registry needs authentication, use `docker --config "$fibo_docker_config" login <registry>` to store its credentials in Keychain.

</details>

<details>
<summary>I used Mooring or Keepline. What changes?</summary>

Fibo was called Mooring and, before that, Keepline. It used to live in `next/` in [majiayu000/keepline](https://github.com/majiayu000/keepline), which still hosts the earlier Bun CLI, web dashboard and Tauri menu bar.

Nothing to redo. On first start Fibo moves `~/.config/mooring` to `~/.config/fibo` (a link stays at the old place), keeps using the old runtime directory so the old host hands its terminals over, and still answers to `mooring` and `MOORING_*`. Programs in its terminals also get `FIBO_*`. An app updated in place keeps its folder name (`Mooring.app`). macOS asks once more for notifications, since the app's identifier changed. Run `fibo hooks install` once if Keepline's hook entries are still there.

</details>

## Repository

- `crates/fibo-app` draws the GPUI window. `crates/fibo-host` runs the background service and the `fibo` command.
- `crates/fibo-core` defines the shared model and protocol. `crates/fibo-platform` handles operating system differences.
- `crates/fibo-plugin-host` runs sidebar plugins in a sandbox. See `plugins/` for examples.
- `crates/fibo-remote` and `crates/fibo-relay` connect the Expo app in `mobile/` to the desktop.
- `eval/` contains terminal rendering and protocol checks.

Report a problem on [GitHub Issues](https://github.com/majiayu000/fibo/issues).

<div align="center">

<sub>If Fibo keeps you from missing an agent, a ⭐ on this repo helps other people find it.</sub>

MIT License

</div>

---

## The Agent Infra Stack

These open-source projects can each run independently alongside Fibo.

Fibo keeps your sessions alive and shows which one needs you.

| Layer | Project | What it does |
|---|---|---|
| Extend | [claude-skill-registry](https://github.com/majiayu000/claude-skill-registry) | Discover and search community Claude Code skills |
| Extend | [spellbook](https://github.com/majiayu000/spellbook) | Cross-runtime skills for Claude Code, Codex, and multi-agent workflows |
| Trust | [argus](https://github.com/majiayu000/argus) | Static install-time scanner for supply-chain attacks (npm / PyPI / crates.io) |
| Trust | [vibeguard](https://github.com/majiayu000/vibeguard) | Rules, hooks, and guards against hallucinated or unverified agent changes |
| Remember | [remem](https://github.com/majiayu000/remem) | Local-first persistent memory for Claude Code and Codex sessions |
| Orchestrate | [harness](https://github.com/majiayu000/harness) | Rust agent orchestration platform — rules, skills, GC, observability |
| Route | [litellm-rs](https://github.com/majiayu000/litellm-rs) | High-performance Rust AI gateway — 100+ LLM APIs via OpenAI format |
| Keep | [fibo](https://github.com/majiayu000/fibo) **◀ you are here** | Session command center — monitor, recover, never lose agent work |
