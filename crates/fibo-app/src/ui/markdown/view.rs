//! Drawing an answer's blocks, in the window's colors and at the size its page gives.
use super::{Block, Look, Text};
use crate::ui::theme::Theme as T;
use crate::ui::widgets::soft;
use gpui::{AnyElement, FontWeight, HighlightStyle, div, prelude::*, px};

const LINE: f32 = 1.7;
const BETWEEN: f32 = T::S12;
const ITEMS: f32 = T::S6;
const MARKER: f32 = 16.;
const NUMBER: f32 = 22.;
const QUOTE_BAR: f32 = 3.;
/// A column narrower than this share of the table is a strip of single letters.
const NARROWEST: f32 = 0.14;

/// `id` names the answer, so that the links of two answers are two elements.
pub fn view(blocks: &[Block], id: &str, size: f32) -> gpui::Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(BETWEEN))
        .text_size(px(size))
        .line_height(gpui::relative(LINE))
        .text_color(T::color(T::body()))
        .children((blocks.iter().enumerate()).map(|(i, b)| block(b, &format!("{id}-{i}"), size)))
}

fn block(block: &Block, id: &str, size: f32) -> AnyElement {
    match block {
        Block::Para(t) => words(t, id),
        Block::Heading(t) => div()
            .pt(px(T::S4))
            .font_weight(FontWeight::MEDIUM)
            .text_color(T::color(T::primary()))
            .child(words(t, id))
            .into_any_element(),
        Block::List { from, items } => div()
            .flex()
            .flex_col()
            .gap(px(ITEMS))
            .children((items.iter().enumerate()).map(|(i, item)| {
                let (mark, width) = match from {
                    Some(from) => (format!("{}.", from + i as u64), NUMBER),
                    None => ("•".into(), MARKER),
                };
                div()
                    .flex()
                    .child(
                        div()
                            .min_w(px(width))
                            .flex_shrink_0()
                            .text_color(T::color(T::muted()))
                            .child(mark),
                    )
                    .child(
                        view(item, &format!("{id}-{i}"), size)
                            .flex_1()
                            .gap(px(ITEMS)),
                    )
            }))
            .into_any_element(),
        Block::Quote(inner) => div()
            .pl(px(T::S14))
            .border_l(px(QUOTE_BAR))
            .border_color(T::color(T::border()))
            .child(view(inner, id, size).text_color(T::color(T::secondary())))
            .into_any_element(),
        Block::Code(code) => div()
            .px(px(T::S12))
            .py(px(T::S8))
            .rounded(px(T::CARD_RADIUS))
            .bg(soft())
            .font_family("Menlo")
            .text_size(px(T::MONO_SIZE))
            .line_height(gpui::relative(1.5))
            .text_color(T::color(T::primary()))
            .child(code.clone())
            .into_any_element(),
        Block::Table { head, rows } => table(head, rows, id),
        Block::Rule => div()
            .h(px(T::BORDER_WIDTH))
            .w_full()
            .bg(T::color(T::border()))
            .into_any_element(),
    }
}

/// Each column as wide as its longest cell asks for, within reason.
fn shares(head: &[Text], rows: &[Vec<Text>]) -> Vec<f32> {
    let wide = |i: usize| {
        (std::iter::once(head).chain(rows.iter().map(Vec::as_slice)))
            .filter_map(|row| row.get(i))
            .map(|cell| fibo_core::reason::width(&cell.text))
            .max()
            .unwrap_or(0)
            .clamp(4, 48) as f32
    };
    let wants: Vec<f32> = (0..head.len()).map(wide).collect();
    let all: f32 = wants.iter().sum();
    let least = NARROWEST.min(1. / head.len().max(1) as f32);
    let shares: Vec<f32> = wants.iter().map(|w| (w / all).max(least)).collect();
    let all: f32 = shares.iter().sum();
    shares.iter().map(|s| s / all).collect()
}
fn table(head: &[Text], rows: &[Vec<Text>], id: &str) -> AnyElement {
    let shares = shares(head, rows);
    let row = |cells: &[Text], at: usize| {
        let cells = (cells.iter().zip(&shares).enumerate()).map(|(i, (cell, share))| {
            div()
                .w(gpui::relative(*share))
                .min_w_0()
                .pr(px(T::S12))
                .when(at > 0 && i == 0, |d| d.text_color(T::color(T::primary())))
                .child(words(cell, &format!("{id}-{at}-{i}")))
        });
        div().flex().children(cells.collect::<Vec<_>>())
    };
    div()
        .flex()
        .flex_col()
        .text_size(px(T::CARD_TITLE))
        .line_height(gpui::relative(1.55))
        .text_color(T::color(T::secondary()))
        .child(
            row(head, 0)
                .pb(px(T::S6))
                .text_size(px(T::BODY_SIZE))
                .text_color(T::color(T::muted())),
        )
        .children(rows.iter().enumerate().map(|(i, cells)| {
            row(cells, i + 1)
                .py(px(T::S8))
                .border_t(px(T::BORDER_WIDTH))
                .border_color(T::color(T::border()))
        }))
        .into_any_element()
}

fn style(look: Look) -> HighlightStyle {
    let line = |color| {
        Some(gpui::UnderlineStyle {
            thickness: px(T::BORDER_WIDTH),
            color: Some(color),
            wavy: false,
        })
    };
    HighlightStyle {
        color: (look.bold || look.link || look.code).then(|| T::color(T::primary())),
        font_weight: look.bold.then_some(FontWeight::MEDIUM),
        font_style: look.italic.then_some(gpui::FontStyle::Italic),
        background_color: look.code.then(soft),
        underline: look.link.then(|| line(T::color(T::muted()))).flatten(),
        strikethrough: look.strike.then(|| gpui::StrikethroughStyle {
            thickness: px(T::BORDER_WIDTH),
            color: None,
        }),
        fade_out: None,
    }
}
/// Only a web address opens with a click: a path an Agent links to is on the machine it ran
/// on, which may be another one.
fn opens(to: &str) -> bool {
    to.starts_with("https://") || to.starts_with("http://")
}
fn words(t: &Text, id: &str) -> AnyElement {
    let styled = gpui::StyledText::new(t.text.clone())
        .with_highlights(t.looks.iter().map(|(r, look)| (r.clone(), style(*look))))
        .with_font_family_overrides(
            (t.looks.iter())
                .filter(|(_, look)| look.code)
                .map(|(r, _)| (r.clone(), "Menlo".into())),
        );
    let links: Vec<_> = t
        .links
        .iter()
        .filter(|(_, to)| opens(to))
        .cloned()
        .collect();
    if links.is_empty() {
        return div().min_w_0().child(styled).into_any_element();
    }
    let (ranges, to): (Vec<_>, Vec<_>) = links.into_iter().unzip();
    let id = gpui::ElementId::Name(format!("md-{id}").into());
    div()
        .min_w_0()
        .child(
            gpui::InteractiveText::new(id, styled)
                .on_click(ranges, move |i, _, cx| cx.open_url(&to[i])),
        )
        .into_any_element()
}
