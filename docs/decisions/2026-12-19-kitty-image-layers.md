---
status: accepted
date: 2026-12-19
decision-makers: Fibo
---

# 终端按 Kitty 图层顺序绘制图片和文字

引入 Kitty 图片的提交 `d37457ff` 假定图片下面都是空格，最后统一绘制图片。Codex 年度回顾把[海洋背景放在 `z=-1`](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/tui/src/recap/display.rs#L219-L221)，再用终端文字显示统计。旧窗口能读到这些字，画完背景后却只看得见图片范围外的按键提示。

窗口按 [Kitty 协议](https://sw.kovidgoyal.net/kitty/graphics-protocol/#controlling-displayed-image-layout) 的 `z` 值从小到大排列图片，同层按图片 ID 升序绘制。终端底色之上的绘制顺序如下。

1. `z < -1_073_741_824` 的图片。
2. 单元格指定的底色。
3. `-1_073_741_824 ≤ z < 0` 的图片。
4. 文字和装饰。
5. `z ≥ 0` 的图片，包括省略 `z` 的普通插图。

`crates/fibo-app/src/terminal/screen_images.rs` 为每次图片放置保留图层，纹理仍可复用。同目录的 `screen_paint.rs` 只在第 3 层有图时把单元格底色和文字分开画。窗口和终端对照程序共用这个顺序。把所有图片移到底层会让旧的文字穿过前景图。

验证边界值、同层图片顺序和图文共用单元格

```sh
cargo test -p fibo-app kitty_placements_straddle_cell_backgrounds_and_text
```
