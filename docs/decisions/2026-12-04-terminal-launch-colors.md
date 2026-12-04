---
status: accepted
date: 2026-12-04
decision-makers: Fibo
---

# 宿主启动终端时使用桌面选定的配色

手机新开 Codex 时，宿主曾固定用内置深色启动。桌面随后用自己的浅色绘制终端，Codex 已按深色算好输入框和历史提问的底色，出现黑底黑字。命令行开分屏也用了同一套深色默认值。

桌面在解析外观后，将全局配色和各空间的专用配色原子写进本机运行目录。手机开终端或恢复会话、`fibo split` 和 `fibo run` 在启动进程前，按目标空间把这份配色交给 PTY。窗口关闭后仍可用最后一份配色。主题编辑器的预览留在窗口内，查看另一台机器的窗口也不写那台机器的配色。没有桌面配置的宿主沿用内置深色。

启动时的终端查询和 `COLORFGBG` 使用同一个值。直接重写终端里的深色色块无法区分 Codex 输入框和程序有意输出的颜色。已有 Codex 进程需要退出并恢复会话，才能重新读取终端配色。

验收命令

```sh
cargo test -p fibo-host --test remote_v2 remote_open_initializes_the_pty_with_the_destination_spaces_colors -- --nocapture
```
