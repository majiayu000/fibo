---
status: accepted
date: 2026-12-02
decision-makers: majiayu000
---
# 深色文字也守对比度下限：secondary、muted 用浅色的份额，停着的圈 #64646C

## Context

#612：窗口的颜色由终端的 bg、fg 混出来（`crates/fibo-app/src/ui/palette.rs`）。浅色的份额按下限定过（正文 4.5:1，焦点和输入框边 3:1，`light_scheme_meets_contrast_floors` 守着）；深色「保留调过的值」，没有测试：muted 420（窗格 3.13:1，弹层 2.85，⌘P 选中行 2.42），secondary 580（窗格 4.96，⌘P 选中行 3.83），侧栏停着的圈 #45454D（侧栏底 2.06，选中行 1.88）。

深色下 muted 文字实际画在窗格、弹层（⌘P、概览和待办卡片）、raised、chip、按钮悬停和 ⌘P 选中行（`palette_row`，其中最亮）上。要在这些底上都到 4.5:1，muted 份额至少 639，比 secondary 的 580 还高。

## Decision

- 深色和浅色的文字份额相同：secondary 720，muted 640。muted 在 `palette_row` 上 4.50，secondary 仍比 muted 高一档。
- 停着的圈（`sidebar_idle`，未知状态和断线电脑的点也用它）换成同色相的 #64646C：侧栏底 3.33，选中和悬停的行 3.05（WCAG 1.4.11 的 3:1）。
- 其余深色值（表面、边框、侧栏的其它灰）仍是调过的值。
- 不做：只提 muted、不动 secondary，那样 muted 比 secondary 亮，层级倒过来。

## Consequences

- 所有深色主题的次要、弱化文字和停着的圈变亮；取 muted 的状态点（很久没动、做完了）和「看过」的状态字也亮一点。主题文件显式写了 `ui.muted`、`ui.secondary`、`ui.sidebar_idle` 的保持原值；内置主题的副本只带 bg、fg，跟着变。浅色不变。
- 5 个提亮的深色主题（蓝灰、石墨、暖灰、松绿、紫灰）变好但没全达标：muted 在弹层 4.41–4.61、选中行 3.69–3.81，secondary 在选中行 4.39–4.53，圈在选中行 2.81–2.91。侧栏弱文字 `sidebar_third` 在选中行 4.44；「鸟瞰」开着时 secondary 落在 `selection` 高亮上 3.76。都是后续。

## Implementation Plan

- 份额和圈在 `palette.rs`；`docs/theme-picker/index.html` 照抄了文字份额（编辑器默认值、主题缩略图的 `--muted`），设计稿 `docs/sidebar-redesign/flat.html`、`scale.html` 的 `.st.i` 记着圈的颜色，改的时候一起改。
- 要避免：只调深色 muted 而不看 secondary；让 muted 文字画到比 `palette_row` 更亮的深色底上。

## Verification

- `cargo test -p fibo-app --bin fibo-app dark_scheme_meets_contrast_floors`
- `python3 scripts/visual-check.py guard <sha> dark_scheme_meets_contrast_floors --undo crates/fibo-app/src/ui/palette.rs 'muted: mix(bg, fg, 640),' 'muted: mix(bg, fg, by(light, 640, 420)),'`，secondary（720→580）、圈（`0x64646c`→`0x45454d`）同样，都要报 guard holds。

## Alternatives

- muted→580（issue 举的例子）：和 secondary 同色，深色少一档文字，⌘P 选中行 3.83。
- muted→560：弹层 4.27 不达标，和 secondary 几乎分不出。

## More Information

- 来源：#612。用户对建议「深色弱化文字到 4.5:1、状态圈到 3:1，对比度测试加上深色」说「按这几条来」，对「#612 用方案 B 吗？」答「可以」。提交 `fix(theme): 深色弱化文字和停着的圈达到 WCAG AA`。
- 重开条件：深色要加一种比 `palette_row` 更亮、上面画 muted 文字的底；或要给 5 个提亮主题补齐下限（份额要按主题定，约 650–730）。
