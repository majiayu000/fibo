//! Shaped runs kept from one paint to the next, found by where they are and, when a row
//! scrolled, by what they show.
//!
//! Kept by row alone, every row missed when output scrolled the screen by one line, and
//! each non-ASCII run (Chinese, box drawing, bullets) went back through CoreText: in a real
//! window with an agent printing, `shape_cell` was 5% of the main thread. A run that only
//! moved is shaped the same, so a miss by position looks for it in an incrementally
//! maintained map of the last paint's runs (O(1) on a single miss instead of rebuilding a
//! full-screen map).
use super::Run;
use rustc_hash::FxHashMap;
use std::borrow::Borrow;
use std::hash::{Hash, Hasher};

trait ShapeKey {
    fn text(&self) -> &str;
    fn cols(&self) -> u16;
    fn fg(&self) -> u32;
    fn bold(&self) -> bool;
    fn italic(&self) -> bool;
    fn faint(&self) -> bool;
}

impl PartialEq for dyn ShapeKey + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.cols() == other.cols()
            && self.fg() == other.fg()
            && self.bold() == other.bold()
            && self.italic() == other.italic()
            && self.faint() == other.faint()
            && self.text() == other.text()
    }
}
impl Eq for dyn ShapeKey + '_ {}
impl Hash for dyn ShapeKey + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.text().hash(state);
        self.cols().hash(state);
        self.fg().hash(state);
        self.bold().hash(state);
        self.italic().hash(state);
        self.faint().hash(state);
    }
}

/// What shaping a run depends on besides the font and metrics the whole cache is kept for:
/// its column doesn't change the glyphs, so a run that moved sideways is found too.
struct Shape {
    text: String,
    cols: u16,
    fg: u32,
    bold: bool,
    italic: bool,
    faint: bool,
}
impl Shape {
    fn of(run: &Run) -> Self {
        Self {
            text: run.text.clone(),
            cols: run.cols,
            fg: run.fg,
            bold: run.attrs.bold,
            italic: run.attrs.italic,
            faint: run.attrs.faint,
        }
    }
}
impl ShapeKey for Shape {
    fn text(&self) -> &str {
        &self.text
    }
    fn cols(&self) -> u16 {
        self.cols
    }
    fn fg(&self) -> u32 {
        self.fg
    }
    fn bold(&self) -> bool {
        self.bold
    }
    fn italic(&self) -> bool {
        self.italic
    }
    fn faint(&self) -> bool {
        self.faint
    }
}
impl PartialEq for Shape {
    fn eq(&self, other: &Self) -> bool {
        (self as &dyn ShapeKey) == (other as &dyn ShapeKey)
    }
}
impl Eq for Shape {}
impl Hash for Shape {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (self as &dyn ShapeKey).hash(state);
    }
}
impl<'a> Borrow<dyn ShapeKey + 'a> for Shape {
    fn borrow(&self) -> &(dyn ShapeKey + 'a) {
        self
    }
}

/// Borrowed lookup key so cache lookups never allocate a `String`.
struct ShapeRef<'a>(&'a Run);
impl ShapeKey for ShapeRef<'_> {
    fn text(&self) -> &str {
        &self.0.text
    }
    fn cols(&self) -> u16 {
        self.0.cols
    }
    fn fg(&self) -> u32 {
        self.0.fg
    }
    fn bold(&self) -> bool {
        self.0.attrs.bold
    }
    fn italic(&self) -> bool {
        self.0.attrs.italic
    }
    fn faint(&self) -> bool {
        self.0.attrs.faint
    }
}

/// Each row's shaped runs in paint order. Holds only what the viewport shows: the last
/// paint's runs, never a history of a long-running terminal.
pub struct Rows<V> {
    rows: Vec<Vec<(Run, V)>>,
    /// Incrementally maintained index of every run present in the last paint (plus runs
    /// added during the current paint). Displaced runs stay available through the rest of
    /// the current paint via `stale` and are evicted at the next `begin()`.
    by_shape: FxHashMap<Shape, (V, u32)>,
    /// Runs displaced or truncated during the previous paint, evicted on the next `begin()`.
    stale: Vec<Shape>,
    /// Fallback content lookups done in the current paint (0 when rows hit by position).
    moved_lookups: usize,
}
impl<V> Default for Rows<V> {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            by_shape: FxHashMap::default(),
            stale: Vec::new(),
            moved_lookups: 0,
        }
    }
}
impl<V: Clone> Rows<V> {
    pub fn clear(&mut self) {
        self.rows.clear();
        self.by_shape.clear();
        self.stale.clear();
        self.moved_lookups = 0;
    }
    /// Align retained shapes with their likely new viewport row. A run still
    /// has to match in `get` before any shape is reused.
    pub fn scroll(&mut self, from: usize, to: usize) {
        let moved = from.abs_diff(to);
        if moved != 0 && moved < self.rows.len() {
            if to > from {
                self.rows.rotate_left(moved);
            } else {
                self.rows.rotate_right(moved);
            }
        }
    }
    fn evict_stale(&mut self) {
        for shape in self.stale.drain(..) {
            if let Some((_, count)) = self.by_shape.get_mut(&shape) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    self.by_shape.remove(&shape);
                }
            }
        }
    }
    /// Before a paint of `rows` rows.
    pub fn begin(&mut self, rows: usize) {
        self.evict_stale();
        self.moved_lookups = 0;
        if self.rows.len() > rows {
            for dropped in self.rows.drain(rows..) {
                for (old, _) in dropped {
                    self.stale.push(Shape::of(&old));
                }
            }
        } else {
            self.rows.resize_with(rows, Vec::new);
        }
    }
    /// The shaped form of the `index`th shaped run of row `y`: the one kept there when it
    /// is the same run, else the same run from anywhere in the last paint, else `shape`.
    pub fn get(&mut self, y: usize, index: usize, run: &Run, shape: impl FnOnce() -> V) -> &V {
        let row = &self.rows[y];
        if row.get(index).is_none_or(|(old, _)| old != run) {
            self.moved_lookups += 1;
            let key = ShapeRef(run);
            let value =
                if let Some((existing, count)) = self.by_shape.get_mut(&key as &dyn ShapeKey) {
                    *count += 1;
                    existing.clone()
                } else {
                    let value = shape();
                    self.by_shape.insert(Shape::of(run), (value.clone(), 1));
                    value
                };
            let row = &mut self.rows[y];
            let entry = (run.clone(), value);
            if index < row.len() {
                let (old, _) = std::mem::replace(&mut row[index], entry);
                self.stale.push(Shape::of(&old));
            } else {
                row.push(entry);
            }
        }
        &self.rows[y][index].1
    }
    /// After row `y` is painted: runs past the `used` it painted are gone.
    pub fn end_row(&mut self, y: usize, used: usize) {
        if self.rows[y].len() > used {
            for (old, _) in self.rows[y].drain(used..) {
                self.stale.push(Shape::of(&old));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::screen::Attrs;

    fn run(col: u16, text: &str) -> Run {
        Run {
            col,
            cols: text.chars().count() as u16 * 2,
            text: text.into(),
            fg: 0xffffff,
            bg: None,
            attrs: Attrs::default(),
        }
    }

    /// Paints `screen` and returns how many runs had to be shaped.
    fn paint(cache: &mut Rows<String>, screen: &[Vec<Run>]) -> usize {
        let mut shaped = 0;
        cache.begin(screen.len());
        for (y, row) in screen.iter().enumerate() {
            for (i, r) in row.iter().enumerate() {
                let got = cache.get(y, i, r, || {
                    shaped += 1;
                    r.text.clone()
                });
                assert_eq!(got, &r.text);
            }
            cache.end_row(y, row.len());
        }
        shaped
    }

    #[test]
    fn scrolled_rows_are_not_shaped_again() {
        let lines: Vec<Vec<Run>> = (0..30)
            .map(|i| vec![run(0, &format!("第{i}行")), run(20, "──")])
            .collect();
        let mut cache = Rows::default();
        assert_eq!(
            paint(&mut cache, &lines[0..24]),
            25,
            "24 unique line labels plus one shared rule"
        );
        assert_eq!(paint(&mut cache, &lines[0..24]), 0, "nothing changed");
        // Output scrolls the screen up a line, then three more at once.
        assert_eq!(paint(&mut cache, &lines[1..25]), 1, "only the new line");
        assert_eq!(paint(&mut cache, &lines[4..28]), 3);
        // Scrolling down without `scroll()` still reuses displaced rows in the same paint.
        assert_eq!(paint(&mut cache, &lines[3..27]), 1);
        // A run that moved sideways keeps its glyphs.
        let mut shifted = lines[3..27].to_vec();
        shifted[0][0].col = 6;
        assert_eq!(paint(&mut cache, &shifted), 0);
    }

    #[test]
    fn aligning_viewport_reuses_shifted_rows_in_place() {
        let rows: Vec<_> = ["第一行", "第二行", "第三行"]
            .map(|text| vec![run(0, text)])
            .into();
        let mut cache = Rows::default();
        assert_eq!(paint(&mut cache, &rows), 3);

        cache.scroll(10, 11);
        cache.begin(3);
        for (y, row) in rows[1..].iter().enumerate() {
            let got = cache.get(y, 0, &row[0], || {
                panic!("a shifted run should still be cached")
            });
            assert_eq!(got, &row[0].text);
        }
        assert_eq!(cache.moved_lookups, 0);

        cache.scroll(11, 10);
        cache.begin(3);
        assert_eq!(cache.get(0, 0, &rows[0][0], || unreachable!()), "第一行");
        assert_eq!(cache.moved_lookups, 0);
    }

    #[test]
    fn a_run_that_looks_different_is_shaped_again() {
        let mut cache = Rows::default();
        paint(&mut cache, &[vec![run(0, "中文")]]);
        let mut bold = run(0, "中文");
        bold.attrs.bold = true;
        assert_eq!(paint(&mut cache, &[vec![bold]]), 1);
        let mut red = run(0, "中文");
        red.fg = 0xff0000;
        assert_eq!(paint(&mut cache, &[vec![red]]), 1);
    }

    #[test]
    fn it_keeps_only_what_the_last_paint_showed() {
        let mut cache = Rows::default();
        paint(&mut cache, &[vec![run(0, "甲")], vec![run(0, "乙")]]);
        paint(&mut cache, &[vec![run(0, "丙")]]);
        assert_eq!(cache.rows.iter().flatten().count(), 1);
        assert_eq!(
            paint(&mut cache, &[vec![run(0, "甲")]]),
            1,
            "gone two paints later"
        );
        assert_eq!(
            cache.by_shape.len(),
            2,
            "only current paint + previous stale"
        );
        paint(&mut cache, &[vec![run(0, "甲")]]);
        assert_eq!(cache.by_shape.len(), 1, "evicted after next paint begins");
    }

    #[test]
    fn a_single_run_miss_only_does_one_content_lookup() {
        let mut rows: Vec<Vec<Run>> = (0..40).map(|i| vec![run(0, &format!("第{i}行"))]).collect();
        let mut cache = Rows::default();
        assert_eq!(paint(&mut cache, &rows), 40);
        rows[0][0] = run(0, "新字");
        assert_eq!(paint(&mut cache, &rows), 1);
        assert_eq!(cache.moved_lookups, 1);
    }
}
