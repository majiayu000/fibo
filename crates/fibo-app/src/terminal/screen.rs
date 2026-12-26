#[path = "screen_extras.rs"]
mod extras;
#[path = "sprites.rs"]
pub(super) mod sprites;
use extras::paint_decorations;
#[allow(unused_imports)]
pub use extras::{paint_guide, paint_selected_text};
#[path = "screen_ascii.rs"]
mod ascii;
#[path = "screen_images.rs"]
mod images;
#[cfg(feature = "visual-test")]
#[path = "screen_native.rs"]
mod native;
#[path = "screen_paint.rs"]
mod paint;
#[path = "screen_shape_cache.rs"]
mod shape_cache;
#[path = "screen_capture.rs"]
mod vt_capture;
use ascii::AsciiGlyphs;
#[cfg(feature = "visual-test")]
#[allow(unused_imports)]
pub use native::verify_native_geometry;
#[cfg(feature = "visual-test")]
#[allow(unused_imports)]
pub use paint::SHAPED;
use paint::printable_cells;
#[allow(unused_imports)]
pub use paint::{CursorPaint, LayoutCache, paint_cached};
pub(super) use paint::{run_font, shape_cell, text_color};
#[allow(unused_imports)]
pub use vt_capture::Capture;
#[cfg(any(test, feature = "visual-test"))]
#[allow(unused_imports)]
pub use vt_capture::capture;
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub col: u16,
    pub cols: u16,
    pub text: String,
    pub fg: u32,
    pub bg: Option<u32>,
    pub attrs: Attrs,
}

/// SGR attributes other than colors; a run breaks when any of them changes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Attrs {
    pub bold: bool,
    pub italic: bool,
    pub faint: bool,
    pub invisible: bool,
    pub strikethrough: bool,
    pub overline: bool,
    pub underline: Underline,
    /// SGR 58; `None` draws the underline in the text color.
    pub underline_color: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// DECSCUSR shape as resolved by Ghostty (hollow when the terminal is unfocused).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Block,
    BlockHollow,
    Bar,
    Underline,
}

#[derive(Default)]
pub struct Screen {
    pub rows: Vec<Vec<Run>>,
    pub cursor: Option<(u16, u16)>,
    pub cursor_visible: bool,
    /// The terminal's blink mode (DEC 12, DECSCUSR); the pane decides the phase.
    pub cursor_blinking: bool,
    pub cursor_shape: CursorShape,
    /// The scheme's cursor color, or one the program set (OSC 12).
    pub cursor_color: u32,
    pub background: u32,
    pub links: Vec<Link>,
    /// Text that reads like a file path; only one that exists on disk becomes clickable.
    pub paths: Vec<Link>,
    /// Each row's cells (column, width, first char) and whether it soft-wraps into the
    /// next, kept so a path broken over rows is found again when only one row changes.
    pub cells: Vec<Vec<(u16, u16, char)>>,
    pub wrapped: Vec<bool>,
    /// Per viewport row, the selected columns (inclusive) of the terminal's selection.
    pub selection: Vec<Option<(u16, u16)>>,
    /// Kitty graphics in the viewport, lowest z first.
    pub pictures: Vec<images::Picture>,
    /// Textures no picture shows any more, released from the GPU on the next paint.
    pub retired_pictures: Vec<std::sync::Arc<gpui::RenderImage>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub row: u16,
    pub col: u16,
    pub cols: u16,
    pub uri: String,
    /// A path broken over rows is one word in several pieces; each piece carries the
    /// whole word in `uri`, where the first piece starts, and its own text in case the
    /// joined word is not a real file (a path that just ended at the edge).
    pub start: (u16, u16),
    pub alone: Option<String>,
}
impl Screen {
    pub fn link_at(&self, row: u16, col: u16) -> Option<&Link> {
        self.links
            .iter()
            .find(|l| l.row == row && col >= l.col && col < l.col + l.cols)
    }
    pub fn path_at(&self, row: u16, col: u16) -> Option<&Link> {
        self.paths
            .iter()
            .find(|l| l.row == row && col >= l.col && col < l.col + l.cols)
    }
}
/// OSC 8 local file targets use the same opening plan as a visible path.
pub fn file_uri(uri: &str) -> Option<std::path::PathBuf> {
    let url = gpui::http_client::Url::parse(uri).ok()?;
    (url.scheme() == "file" && url.host_str().is_none_or(|host| host == "localhost"))
        .then(|| url.to_file_path().ok())
        .flatten()
}

/// A terminal forwarded from another machine doesn't forward its web servers.
/// Use the browser's URL parsing for credentials, IPv4 shorthand and IPv6.
pub fn remote_service(uri: &str, attached: bool) -> bool {
    use gpui::http_client::{Host, Url};
    if !attached {
        return false;
    }
    let Ok(url) = Url::parse(uri) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    match url.host() {
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.');
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.is_loopback() || v4.is_unspecified())
        }
        None => false,
    }
}

/// Only explicitly clicked OSC 8 links reach the OS. No OSC callback opens URLs.
pub fn allowed_link(uri: &str) -> bool {
    if uri.len() > 8192 || uri.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    uri.strip_prefix("https://")
        .or_else(|| uri.strip_prefix("http://"))
        .is_some_and(|s| !s.is_empty() && !s.starts_with('/'))
        || (uri.strip_prefix("file:///").is_some_and(|s| !s.is_empty()) && file_uri(uri).is_some())
}
/// Plain-text http(s) URLs in one row, found by text as iTerm2 and Ghostty do when the
/// program printed no OSC 8 link. `cells` holds each cell's column, width and first char.
/// A URL ends at whitespace or any non-ASCII char, so `端口：http://a/b。` stops before `。`;
/// trailing punctuation and unbalanced closing brackets belong to the prose around it.
/// Words that read like file paths: `~/x`, `/x`, `./x`, `a/b`, or `name.ext`, each with
/// an optional `:line[:col]`. A word ends at whitespace, quotes, brackets, box lines and
/// CJK punctuation, so `链接到了 ~/.claude/skills。` yields `~/.claude/skills`. Whether it
/// exists is the pane's question, asked only on hover.
///
/// A row's last word runs on into the next row's first word when the row soft-wraps, or
/// when it reaches the right edge (`cols`) as an Agent's own line breaking leaves a long
/// path, so a path broken by a narrow pane is still one word.
/// Fast zero-allocation pre-filter for `looks_like_path`: every path has either a `/`
/// or a `.` after an alphabetic character followed by an ASCII letter (e.g. `foo.rs`,
/// `foo.rs:42`), ruling out plain prose, trailing periods (`done.`), and version numbers
/// (`v0.1.41`) without allocating a `String`.
fn has_path_hint(
    rows: &[Vec<(u16, u16, char)>],
    pieces: &[(usize, (usize, usize))],
    extra: Option<(usize, (usize, usize))>,
) -> bool {
    let mut saw_alpha = false;
    let mut saw_dot_after_alpha = false;
    for &(py, (i, end)) in pieces.iter().chain(extra.iter()) {
        for &(_, _, c) in &rows[py][i..end] {
            if c == '/' {
                return true;
            }
            if saw_dot_after_alpha && c.is_ascii_alphabetic() {
                return true;
            }
            if c == '.' && saw_alpha {
                saw_dot_after_alpha = true;
            } else if c.is_alphabetic() {
                saw_alpha = true;
            }
        }
    }
    false
}

fn find_paths(rows: &[Vec<(u16, u16, char)>], wrapped: &[bool], cols: u16) -> Vec<Link> {
    // Even a path that wraps across rows needs a slash or a dot.
    if !rows
        .iter()
        .flatten()
        .any(|&(_, _, c)| matches!(c, '/' | '.'))
    {
        return Vec::new();
    }
    let words: Vec<Vec<(usize, usize)>> = rows.iter().map(|cells| row_words(cells)).collect();
    let mut paths = Vec::new();
    // The rows whose first word was taken into the word above.
    let mut taken = vec![false; rows.len()];
    let mut pieces = Vec::new();
    let mut buf = String::new();
    for y in 0..rows.len() {
        for (k, &word) in words[y].iter().enumerate() {
            if k == 0 && taken[y] {
                continue;
            }
            pieces.clear();
            pieces.push((y, word));
            let (mut ly, mut lk) = (y, k);
            loop {
                let (_, end) = words[ly][lk];
                let next = ly + 1;
                let soft = wrapped.get(ly).copied().unwrap_or(false);
                let edge = rows[ly][end - 1].0 + rows[ly][end - 1].1;
                if lk + 1 != words[ly].len()
                    || next >= rows.len()
                    || words[next].is_empty()
                    // Only spaces may follow the piece in its row.
                    || !rows[ly][end..].iter().all(|c| c.2 == ' ')
                    || !(soft || edge + 2 >= cols)
                    // A soft wrap continues at column 0.
                    || (soft && words[next][0].0 != 0)
                {
                    break;
                }
                let next_word = (next, words[next][0]);
                // Prose that happens to reach the edge is not glued to the next line.
                if !has_path_hint(rows, &pieces, Some(next_word)) {
                    break;
                }
                buf.clear();
                for &(py, (i, e)) in pieces.iter().chain(std::iter::once(&next_word)) {
                    buf.extend(rows[py][i..e].iter().map(|c| c.2));
                }
                if !looks_like_path(&buf) {
                    break;
                }
                pieces.push(next_word);
                (ly, lk) = (next, 0);
            }
            if !has_path_hint(rows, &pieces, None) {
                continue;
            }
            buf.clear();
            for &(py, (i, e)) in &pieces {
                buf.extend(rows[py][i..e].iter().map(|c| c.2));
            }
            let whole = trim_word_str(&buf);
            if !looks_like_path(whole) {
                continue;
            }
            let whole = whole.to_owned();
            let start = (y as u16, rows[y][word.0].0);
            let joined = pieces.len() > 1;
            for (n, &(py, (i, end))) in pieces.iter().enumerate() {
                if n > 0 {
                    taken[py] = true;
                }
                let mut end = end;
                if n + 1 == pieces.len() {
                    while end > i && matches!(rows[py][end - 1].2, '.' | ':' | '!' | '?') {
                        end -= 1;
                    }
                }
                if end == i {
                    continue;
                }
                let alone = if joined {
                    buf.clear();
                    buf.extend(rows[py][i..end].iter().map(|c| c.2));
                    let own = trim_word_str(&buf);
                    looks_like_path(own).then(|| own.to_owned())
                } else {
                    None
                };
                let last = rows[py][end - 1];
                paths.push(Link {
                    row: py as u16,
                    col: rows[py][i].0,
                    cols: last.0 + last.1 - rows[py][i].0,
                    uri: whole.clone(),
                    start,
                    alone,
                });
            }
        }
    }
    paths
}
/// A word's trailing `.`, `:`, `!` and `?` belong to the sentence around it.
fn trim_word_str(word: &str) -> &str {
    word.trim_end_matches(['.', ':', '!', '?'])
}
/// Where each word of one row starts and ends, as indexes into `cells`.
fn row_words(cells: &[(u16, u16, char)]) -> Vec<(usize, usize)> {
    let mut words = Vec::new();
    let mut i = 0;
    while i < cells.len() {
        if separator(cells[i].2) {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < cells.len() && !separator(cells[end].2) {
            end += 1;
        }
        words.push((i, end));
        i = end;
    }
    words
}
/// What ends a path word: whitespace, quotes, brackets, box lines and CJK punctuation.
/// Most cells are ASCII and are told by a byte, not a search through the CJK marks.
fn separator(c: char) -> bool {
    if c.is_ascii() {
        return c.is_whitespace() || b"\"'`()[]{}<>|,;*".contains(&(c as u8));
    }
    c.is_whitespace()
        || not_ui!("。，、；：！？（）「」『』《》【】“”‘’…").contains(c)
        || ('\u{2500}'..='\u{259f}').contains(&c)
}
fn looks_like_path(word: &str) -> bool {
    let (file, _) = split_line(word);
    if file.contains("://") || !file.chars().any(char::is_alphanumeric) {
        return false;
    }
    if file.contains('/') {
        return true;
    }
    // A bare file name needs a stem and an extension with a letter, so "5.5" and
    // "v0.1.41" stay prose.
    file.rsplit_once('.').is_some_and(|(stem, ext)| {
        stem.chars().any(char::is_alphabetic)
            && (1..=8).contains(&ext.len())
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
            && ext.chars().any(|c| c.is_ascii_alphabetic())
    })
}
/// `a.rs:42:7` is `a.rs` at line 42; anything else is all file.
pub fn split_line(word: &str) -> (&str, Option<u32>) {
    let (file, at) = split_position(word);
    (file, at.map(|(line, _)| line))
}
/// `a.rs:42:7` is `a.rs` at line 42, column 7.
pub fn split_position(word: &str) -> (&str, Option<(u32, Option<u32>)>) {
    let mut parts = word.rsplitn(3, ':');
    let last = parts.next().unwrap_or_default();
    let mid = parts.next();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match (mid, parts.next()) {
        (Some(line), Some(file)) if digits(line) && digits(last) && !file.is_empty() => {
            match line.parse() {
                Ok(n) => (file, Some((n, last.parse().ok()))),
                Err(_) => (word, None),
            }
        }
        (Some(_), _) if digits(last) && word.len() > last.len() + 1 => {
            let file = &word[..word.len() - last.len() - 1];
            match last.parse() {
                Ok(n) => (file, Some((n, None))),
                Err(_) => (word, None),
            }
        }
        _ => (word, None),
    }
}
/// Where a path word points: `~` is home, a relative path starts at `cwd`.
pub fn resolve_path(word: &str, cwd: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let (file, _) = split_line(word);
    if let Some(rest) = file.strip_prefix("~/") {
        return Some(fibo_platform::dirs::home()?.join(rest));
    }
    let path = std::path::Path::new(file);
    if path.is_absolute() {
        Some(path.to_owned())
    } else {
        Some(cwd?.join(path))
    }
}
fn text_links(row: u16, cells: &[(u16, u16, char)]) -> Vec<Link> {
    let starts_with = |i: usize, p: &str| {
        cells.len() - i >= p.len() && p.chars().zip(&cells[i..]).all(|(a, c)| a == c.2)
    };
    let url_char = |c: char| {
        c.is_ascii_graphic() && !matches!(c, '<' | '>' | '"' | '`' | '{' | '}' | '|' | '\\' | '^')
    };
    let mut links = Vec::new();
    let mut i = 0;
    while i < cells.len() {
        let boundary = i == 0 || !cells[i - 1].2.is_ascii_alphanumeric();
        if cells[i].2 != 'h'
            || !(boundary && (starts_with(i, "https://") || starts_with(i, "http://")))
        {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < cells.len() && url_char(cells[end].2) {
            end += 1;
        }
        let mut uri: String = cells[i..end].iter().map(|c| c.2).collect();
        while let Some(last) = uri.chars().last() {
            let open = match last {
                ')' => '(',
                ']' => '[',
                _ => '\0',
            };
            let unbalanced = open != '\0' && uri.matches(last).count() > uri.matches(open).count();
            if !(matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*') || unbalanced) {
                break;
            }
            uri.pop();
            end -= 1;
        }
        if end > i && allowed_link(&uri) {
            let last = cells[end - 1];
            links.push(Link {
                row,
                col: cells[i].0,
                cols: last.0 + last.1 - cells[i].0,
                uri,
                start: (row, cells[i].0),
                alone: None,
            });
        }
        i = end.max(i + 1);
    }
    links
}
pub fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

/// Builds runs cell by cell; a run breaks when the style changes.
pub struct RowBuilder<'a> {
    row: &'a mut Vec<Run>,
    ascii: bool,
}

impl<'a> RowBuilder<'a> {
    pub fn new(row: &'a mut Vec<Run>) -> Self {
        row.clear();
        Self { row, ascii: false }
    }
    pub fn push(
        &mut self,
        col: u16,
        width: u16,
        text: &str,
        fg: u32,
        bg: Option<u32>,
        attrs: Attrs,
    ) {
        if let Some(last) = self.row.last_mut()
            && last.fg == fg
            && last.bg == bg
            && last.attrs == attrs
            && last.col + last.cols == col
            && width == 1
            && text.is_ascii()
            && self.ascii
        {
            last.text.push_str(text);
            last.cols += width;
            return;
        }
        // Wide / non-ASCII cells get their own run so each is placed on the cell grid.
        self.ascii = text.is_ascii();
        self.row.push(Run {
            col,
            cols: width,
            text: text.to_owned(),
            fg,
            bg,
            attrs,
        });
    }
}

// The dark scheme's defaults; a terminal without its own colors falls back to the theme's.
#[cfg(any(test, feature = "visual-test"))]
pub const DEFAULT_FG: u32 = fibo_core::terminal::DEFAULT_FG;

use fibo_core::terminal::{
    Vt,
    libghostty_vt::{
        self,
        render::CursorVisualStyle,
        render::{CellIterator, RenderState, RowIterator},
        screen::CellWide,
        style::{StyleColor, Underline as SgrUnderline},
    },
};

use crate::ui::theme::hsla;
use gpui::{
    App, Bounds, Font, FontStyle, FontWeight, Hsla, Pixels, ShapedLine, SharedString, TextAlign,
    TextRun, UnderlineStyle, Window, fill, point, px, size,
};
/// Terminal text size in points; settings and zoom shortcuts share one saved value.
/// While a pane draws at a size of its own (`DrawnSize`), that size.
pub fn font_size() -> f32 {
    DRAWN_SIZE
        .with(std::cell::Cell::get)
        .unwrap_or_else(crate::ui::terminal_text::size)
}
/// The smallest and largest text size zoom and a read-only pane's fit go to.
pub const SIZE_RANGE: (f32, f32) = (8., 36.);
thread_local! {
    static DRAWN_SIZE: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}
/// Measures and paints at `size` instead of the saved size until dropped.
pub struct DrawnSize(Option<f32>);
impl DrawnSize {
    pub fn set(size: Option<f32>) -> Self {
        Self(DRAWN_SIZE.with(|s| s.replace(size)))
    }
}
impl Drop for DrawnSize {
    fn drop(&mut self) {
        DRAWN_SIZE.with(|s| s.set(self.0));
    }
}
pub fn zoom(step: Option<i8>) -> Result<f32, String> {
    let mut text = crate::ui::terminal_text::current();
    text.size = zoomed(text.size, step);
    let size = text.size;
    crate::ui::terminal_text::update(text)?;
    Ok(size)
}
fn zoomed(size: f32, step: Option<i8>) -> f32 {
    step.map_or(crate::ui::theme::Theme::TERMINAL_FONT_SIZE, |s| {
        (size + f32::from(s)).clamp(SIZE_RANGE.0, SIZE_RANGE.1)
    })
}

/// One measurement shared by terminal paint, resize, preedit and IME geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    /// The face's own advance rounded to backing pixels, as Ghostty font/Metrics.zig
    /// does: a fractional pitch (JetBrains Mono 13pt is 15.6px at 2x) puts most glyph
    /// stems across two pixels, which reads as blur on a lower-density display.
    pub width: Pixels,
    /// The face's unrounded advance, where shaping places each glyph.
    pub advance: Pixels,
    pub height: Pixels,
    /// Offsets from the cell top, matching where `ShapedLine::paint` puts the baseline.
    pub baseline: Pixels,
    pub x_height: Pixels,
    /// Decoration and bar-cursor thickness.
    pub stroke: Pixels,
    pub ic_width: Pixels,
}
/// A character's width if the face really has it. Asked for one it lacks, some systems say so and
/// others answer with the placeholder box: its width is what no character at all measures.
fn own_glyph_width(glyph: Option<Pixels>, no_character: Option<Pixels>) -> Option<Pixels> {
    glyph.filter(|width| *width > px(0.) && Some(*width) != no_character)
}
impl CellMetrics {
    pub(super) fn device_pixels(self, scale: f32) -> (u32, u32) {
        (
            (f32::from(self.width) * scale).round().max(1.) as u32,
            (f32::from(self.height) * scale).round().max(1.) as u32,
        )
    }

    pub fn measure(font: &Font, window: &Window) -> Option<Self> {
        let ts = window.text_system();
        let id = ts.resolve_font(font);
        // Width and height follow Ghostty font/Metrics.zig: the face's advance and its
        // ascent + descent, rounded to backing pixels so every cell starts on a pixel edge.
        // Glyphs are then placed per cell rather than at their shaped advances.
        let advance = ts.advance(id, px(font_size()), 'm').ok()?.width;
        let scale = window.scale_factor();
        let width = px((f32::from(advance) * scale).round().max(1.) / scale);
        // GPUI's TextSystem reports descent as a negative distance; ShapedLine::paint
        // uses it positive, which TextSystem::baseline_offset gets wrong by one descent.
        let ascent = ts.ascent(id, px(font_size()));
        let descent = -ts.descent(id, px(font_size()));
        let height = px((f32::from(ascent + descent)
            * crate::ui::terminal_text::line_height()
            * scale)
            .round()
            / scale);
        let width_of = |ch| ts.advance(id, px(font_size()), ch).ok().map(|s| s.width);
        let ic_width =
            own_glyph_width(width_of('水'), width_of('\u{10ffff}')).unwrap_or_else(|| {
                let mut top = px(0.);
                let mut bottom = px(0.);
                for ch in ' '..='~' {
                    if let Ok(b) = ts.typographic_bounds(id, px(font_size()), ch) {
                        top = top.min(b.top());
                        bottom = bottom.max(b.bottom());
                    }
                }
                (bottom - top).min(advance * 2.)
            });
        (advance > px(0.)).then_some(Self {
            width,
            advance,
            height,
            baseline: (height - ascent - descent) / 2. + ascent,
            x_height: ts.x_height(id, px(font_size())),
            stroke: px((font_size() / 14.).max(1.)),
            ic_width,
        })
    }
    pub fn cursor_bounds(self, bounds: Bounds<Pixels>, cursor: (u16, u16)) -> Bounds<Pixels> {
        Bounds::new(
            point(
                bounds.left() + self.width * cursor.0 as f32,
                bounds.top() + self.height * cursor.1 as f32,
            ),
            size(self.width, self.height),
        )
    }
}

#[derive(Default)]
pub struct CursorAnchor(Option<(u16, u16)>);
impl CursorAnchor {
    pub fn observe(&mut self, cursor: Option<(u16, u16)>) {
        if cursor.is_some() {
            self.0 = cursor;
        }
    }
    pub fn get(&self) -> Option<(u16, u16)> {
        self.0
    }
}

pub struct MarkedText {
    pub line: ShapedLine,
    pub bounds: Bounds<Pixels>,
}
impl MarkedText {
    pub fn new(text: &str, font: Font, anchor: Bounds<Pixels>, window: &Window) -> Self {
        let line = window.text_system().shape_line(
            SharedString::from(text.to_owned()),
            px(font_size()),
            &[TextRun {
                len: text.len(),
                font,
                color: hsla(crate::ui::theme::Theme::terminal_fg()),
                background_color: None,
                underline: Some(UnderlineStyle {
                    color: Some(hsla(crate::ui::theme::Theme::terminal_fg())),
                    thickness: px(crate::ui::theme::Theme::BORDER_WIDTH),
                    wavy: false,
                }),
                strikethrough: None,
            }],
            None,
        );
        let bounds = Bounds::new(
            anchor.origin,
            size(
                anchor.size.width * (line.width() / anchor.size.width).ceil().max(1.),
                anchor.size.height,
            ),
        );
        Self { line, bounds }
    }
    pub fn range_bounds(&self, range: std::ops::Range<usize>) -> Bounds<Pixels> {
        let start = utf16_byte_offset(&self.line.text, range.start);
        let end = utf16_byte_offset(&self.line.text, range.end).max(start);
        let x = self.line.x_for_index(start);
        Bounds::new(
            point(self.bounds.left() + x, self.bounds.top()),
            size(self.line.x_for_index(end) - x, self.bounds.size.height),
        )
    }
    pub fn paint(&self, background: u32, window: &mut Window, cx: &mut App) {
        window.paint_quad(fill(self.bounds, hsla(background)));
        window.with_glyph_dilation(Some(0), |window| {
            let _ = self.line.paint(
                self.bounds.origin,
                self.bounds.size.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        });
    }
}
fn utf16_byte_offset(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units + ch.len_utf16() > offset {
            return byte;
        }
        units += ch.len_utf16();
    }
    text.len()
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;

#[cfg(test)]
mod path_hint_tests {
    use super::*;

    fn cells_of(word: &str) -> Vec<(u16, u16, char)> {
        word.chars()
            .enumerate()
            .map(|(i, c)| (i as u16, 1, c))
            .collect()
    }

    #[test]
    fn path_hint_filters_plain_prose_and_numbers_without_dropping_paths() {
        for pass in [
            "a/b",
            "/tmp/x",
            "./x",
            "pane.rs",
            "pane.rs:42:7",
            "中文.txt",
        ] {
            let rows = vec![cells_of(pass)];
            let pieces = [(0, (0, rows[0].len()))];
            assert!(has_path_hint(&rows, &pieces, None), "must keep {pass}");
        }
        for skip in ["plain", "done.", "hello...", "5.5", "v0.1.41", "1.2.3"] {
            let rows = vec![cells_of(skip)];
            let pieces = [(0, (0, rows[0].len()))];
            assert!(!has_path_hint(&rows, &pieces, None), "should skip {skip}");
        }
    }
}
