//! A tab's only placement authority. Ratios use basis points for exact persistence.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Axis {
    Right,
    Down,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    Leaf(String),
    Split {
        axis: Axis,
        ratio: u16,
        first: Box<Layout>,
        second: Box<Layout>,
    },
}
impl Layout {
    /// One existing pane on each side identifies the divider without tying it to
    /// child ratios or forbidding another pane from being split on either side.
    pub fn divider_anchors(&self) -> Option<[String; 2]> {
        let Self::Split { first, second, .. } = self else {
            return None;
        };
        fn first_pane(layout: &Layout) -> &str {
            match layout {
                Layout::Leaf(id) => id,
                Layout::Split { first, .. } => first_pane(first),
            }
        }
        Some([first_pane(first).to_owned(), first_pane(second).to_owned()])
    }

    pub fn is_divider(&self, axis: Axis, anchors: &[String; 2]) -> bool {
        matches!(self, Self::Split { axis: current, first, second, .. }
            if *current == axis && first.contains(&anchors[0]) && second.contains(&anchors[1]))
    }

    pub fn ids(&self) -> Vec<String> {
        match self {
            Self::Leaf(id) => vec![id.clone()],
            Self::Split { first, second, .. } => {
                let mut ids = first.ids();
                ids.extend(second.ids());
                ids
            }
        }
    }
    pub fn contains(&self, id: &str) -> bool {
        match self {
            Self::Leaf(v) => v == id,
            Self::Split { first, second, .. } => first.contains(id) || second.contains(id),
        }
    }
    /// Automatic splits send additional panes to a side tab once four are visible.
    pub fn automatic_split_capacity(panes: usize) -> Result<(), String> {
        if panes >= 4 {
            return Err(t!("这个标签已经有 {panes} 块", panes).into());
        }
        Ok(())
    }

    /// Agents can need a wider and taller input area than a plain shell.
    pub fn agent_pane_fits(cols: u16, rows: u16) -> Result<(), String> {
        let (min_cols, min_rows) = (40, 20);
        if cols < min_cols || rows < min_rows {
            return Err(t!(
                "切开后新的一块只有 {cols}×{rows}，Agent 至少要 {min_cols}×{min_rows}",
                cols,
                rows,
                min_cols,
                min_rows,
            )
            .into());
        }
        Ok(())
    }

    /// Whether a pane `cols` × `rows` cells can give `share` of itself to a new pane with
    /// both halves still usable, and the new pane's size if so; the refusal says what
    /// would be left.
    pub fn split_room(cols: u16, rows: u16, axis: Axis, share: u16) -> Result<(u16, u16), String> {
        const MIN_COLS: u32 = 20;
        const MIN_ROWS: u32 = 5;
        let (total, min) = match axis {
            Axis::Right => (u32::from(cols), MIN_COLS),
            Axis::Down => (u32::from(rows), MIN_ROWS),
        };
        let new = total * u32::from(share) / 10000;
        let old = total.saturating_sub(new);
        if new < min || old < min {
            let left = new.min(old);
            return Err(match axis {
                Axis::Right => t!(
                    "这块终端只有 {total} 列，切开后一边只剩 {left} 列（至少要 {min} 列）；换个方向、调 --size，或在更大的终端旁边开",
                    total,
                    left,
                    min,
                ),
                Axis::Down => t!(
                    "这块终端只有 {total} 行，切开后一边只剩 {left} 行（至少要 {min} 行）；换个方向、调 --size，或在更大的终端旁边开",
                    total,
                    left,
                    min,
                ),
            });
        }
        let new = new as u16;
        Ok(match axis {
            Axis::Right => (new, rows),
            Axis::Down => (cols, new),
        })
    }
    pub fn split(&mut self, target: &str, new: String, axis: Axis) -> bool {
        self.split_beside(target, new, axis, false, 5000)
    }
    /// Puts `new` next to `target`: after it (right or below) or `before` it, taking
    /// `share` basis points of the space the two divide, as Rex's `new_split` anchors.
    pub fn split_beside(
        &mut self,
        target: &str,
        new: String,
        axis: Axis,
        before: bool,
        share: u16,
    ) -> bool {
        match self {
            Self::Leaf(id) if id == target => {
                let old = Box::new(self.clone());
                let new = Box::new(Self::Leaf(new));
                let (first, second, ratio) = if before {
                    (new, old, share)
                } else {
                    (old, new, 10000u16.saturating_sub(share))
                };
                *self = Self::Split {
                    axis,
                    ratio,
                    first,
                    second,
                };
                true
            }
            Self::Split { first, second, .. } => {
                if first.contains(target) {
                    first.split_beside(target, new, axis, before, share)
                } else {
                    second.split_beside(target, new, axis, before, share)
                }
            }
            _ => false,
        }
    }
    /// `moving` dropped on `target`: half of `target`'s space on that side, leaving its
    /// old place in this tree if it had one; or, with no side, the two trade places
    /// (then both must be here). None when nothing would change or `target` is missing.
    pub fn dropped(&self, moving: &str, target: &str, side: Option<(Axis, bool)>) -> Option<Self> {
        if moving == target || !self.contains(target) {
            return None;
        }
        let Some((axis, before)) = side else {
            if !self.contains(moving) {
                return None;
            }
            let mut tree = self.clone();
            // A name no terminal has holds `moving`'s place while `target` takes it.
            let hold = "\u{0}";
            tree.replace(moving, hold);
            tree.replace(target, moving);
            tree.replace(hold, target);
            return Some(tree);
        };
        let mut tree = self.clone().without(moving)?;
        tree.split_beside(target, moving.to_owned(), axis, before, 5000)
            .then_some(tree)
            .filter(|t| t != self)
    }
    pub fn replace(&mut self, target: &str, new: &str) -> bool {
        match self {
            Self::Leaf(id) if id == target => {
                *id = new.into();
                true
            }
            Self::Split { first, second, .. } => {
                first.replace(target, new) || second.replace(target, new)
            }
            _ => false,
        }
    }
    pub fn without(self, target: &str) -> Option<Self> {
        match self {
            Self::Leaf(id) => (id != target).then_some(Self::Leaf(id)),
            Self::Split {
                axis,
                ratio,
                first,
                second,
            } => match (first.without(target), second.without(target)) {
                (Some(a), Some(b)) => Some(Self::Split {
                    axis,
                    ratio,
                    first: Box::new(a),
                    second: Box::new(b),
                }),
                (a, b) => a.or(b),
            },
        }
    }
    pub fn at_mut(&mut self, path: &[bool]) -> Option<&mut Self> {
        if path.is_empty() {
            return Some(self);
        }
        match self {
            Self::Split { first, second, .. } => {
                if path[0] { second } else { first }.at_mut(&path[1..])
            }
            _ => None,
        }
    }
    pub fn valid_ratios(&self) -> bool {
        match self {
            Self::Leaf(_) => true,
            Self::Split {
                ratio,
                first,
                second,
                ..
            } => (1..10000).contains(ratio) && first.valid_ratios() && second.valid_ratios(),
        }
    }
    /// The pane next to `from` towards `to`, as Ghostty's goto_split picks it: of the
    /// panes across that edge which share some of its length, the nearest, then the one
    /// sharing the most, then the earlier in layout order. None at the tab's edge.
    pub fn neighbour(&self, from: &str, to: Direction) -> Option<String> {
        let mut rects = Vec::new();
        self.rects([0., 0., 1., 1.], &mut rects);
        let (_, f) = rects.iter().find(|(id, _)| id == from)?;
        const EPS: f64 = 1e-9;
        // (distance across the edge, length shared along it) for a pane past that edge.
        let measure = |c: &[f64; 4]| -> Option<(f64, f64)> {
            let (gap, lo, hi, clo, chi) = match to {
                Direction::Left => (f[0] - c[2], f[1], f[3], c[1], c[3]),
                Direction::Right => (c[0] - f[2], f[1], f[3], c[1], c[3]),
                Direction::Up => (f[1] - c[3], f[0], f[2], c[0], c[2]),
                Direction::Down => (c[1] - f[3], f[0], f[2], c[0], c[2]),
            };
            let shared = hi.min(chi) - lo.max(clo);
            (gap > -EPS && shared > EPS).then_some((gap, shared))
        };
        let mut best: Option<(&str, f64, f64)> = None;
        for (id, c) in &rects {
            let Some((gap, shared)) = measure(c) else {
                continue;
            };
            let better = best.is_none_or(|(_, g, s)| {
                gap < g - EPS || ((gap - g).abs() <= EPS && shared > s + EPS)
            });
            if better {
                best = Some((id, gap, shared));
            }
        }
        best.map(|(id, ..)| id.to_owned())
    }
    /// The whole tab's size in cells from its panes' sizes: side by side the widths add
    /// up, stacked the heights do. None when a pane's size is unknown.
    pub fn measure(&self, size: &impl Fn(&str) -> Option<(u16, u16)>) -> Option<(u16, u16)> {
        match self {
            Self::Leaf(id) => size(id),
            Self::Split {
                axis,
                first,
                second,
                ..
            } => {
                let (a, b) = (first.measure(size)?, second.measure(size)?);
                Some(match axis {
                    Axis::Right => (a.0.saturating_add(b.0), a.1.max(b.1)),
                    Axis::Down => (a.0.max(b.0), a.1.saturating_add(b.1)),
                })
            }
        }
    }
    /// Each pane's size in cells when the tab is `cols` × `rows`, cut at each divider's
    /// ratio the way `split_room` sizes the new half, so a split starts at its final size.
    pub fn cells(&self, cols: u16, rows: u16) -> Vec<(String, u16, u16)> {
        let mut out = Vec::new();
        self.cells_into(cols, rows, &mut out);
        out
    }
    fn cells_into(&self, cols: u16, rows: u16, out: &mut Vec<(String, u16, u16)>) {
        match self {
            Self::Leaf(id) => out.push((id.clone(), cols, rows)),
            Self::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let total = match axis {
                    Axis::Right => cols,
                    Axis::Down => rows,
                };
                let later =
                    (u32::from(total) * u32::from(10000u16.saturating_sub(*ratio)) / 10000) as u16;
                let earlier = total - later;
                match axis {
                    Axis::Right => {
                        first.cells_into(earlier, rows, out);
                        second.cells_into(later, rows, out);
                    }
                    Axis::Down => {
                        first.cells_into(cols, earlier, out);
                        second.cells_into(cols, later, out);
                    }
                }
            }
        }
    }
    /// Each pane's share of the tab as left, top, right, bottom in 0..1.
    fn rects(&self, r: [f64; 4], out: &mut Vec<(String, [f64; 4])>) {
        match self {
            Self::Leaf(id) => out.push((id.clone(), r)),
            Self::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let k = f64::from(*ratio) / 10000.;
                let (a, b) = match axis {
                    Axis::Right => {
                        let x = r[0] + (r[2] - r[0]) * k;
                        ([r[0], r[1], x, r[3]], [x, r[1], r[2], r[3]])
                    }
                    Axis::Down => {
                        let y = r[1] + (r[3] - r[1]) * k;
                        ([r[0], r[1], r[2], y], [r[0], y, r[2], r[3]])
                    }
                };
                first.rects(a, out);
                second.rects(b, out);
            }
        }
    }
}
/// Which way ⌘⌥ and an arrow moves input between the panes of a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_split_needs_room_for_both_halves() {
        assert_eq!(Layout::split_room(100, 30, Axis::Right, 5000), Ok((50, 30)));
        assert_eq!(Layout::split_room(100, 30, Axis::Down, 3000), Ok((100, 9)));
        assert!(Layout::split_room(39, 30, Axis::Right, 5000).is_err());
        assert!(
            Layout::split_room(100, 30, Axis::Right, 1500).is_err(),
            "15 cols"
        );
        assert!(Layout::split_room(100, 9, Axis::Down, 5000).is_err());
        assert!(
            Layout::split_room(30, 10, Axis::Down, 5000).is_ok(),
            "narrow but tall enough"
        );
    }
    #[test]
    fn a_closed_pane_gives_its_cells_back_to_the_rest() {
        // The v0.1.6 side tab: a 100×30 pane split right twice, then down.
        let mut tree = Layout::Leaf("a".into());
        assert!(tree.split("a", "b".into(), Axis::Right));
        assert!(tree.split("b", "c".into(), Axis::Right));
        assert!(tree.split("c", "d".into(), Axis::Down));
        let cells = tree.cells(100, 30);
        let size = |id: &str| {
            (cells.iter())
                .find(|(c, ..)| c == id)
                .map(|(_, cols, rows)| (*cols, *rows))
        };
        assert_eq!(size("a"), Some((50, 30)));
        assert_eq!(size("b"), Some((25, 30)));
        assert_eq!(size("c"), Some((25, 15)));
        assert_eq!(size("d"), Some((25, 15)));
        assert_eq!(tree.measure(&size), Some((100, 30)));
        // Closing a and c: b and d share the whole tab again.
        let rest = tree.without("a").unwrap().without("c").unwrap();
        assert_eq!(
            rest.cells(100, 30),
            [("b".to_owned(), 50, 30), ("d".to_owned(), 50, 30)]
        );
        // Odd totals: the new half gets what `split_room` promised it.
        let mut odd = Layout::Leaf("x".into());
        assert!(odd.split("x", "y".into(), Axis::Down));
        let (_, new_rows) = Layout::split_room(25, 15, Axis::Down, 5000).unwrap();
        assert_eq!(odd.cells(25, 15)[1], ("y".to_owned(), 25, new_rows));
    }
    #[test]
    fn neighbour_follows_geometry_not_layout_order() {
        // a | (b over c), the right column split 30/70.
        let mut tree = Layout::Leaf("a".into());
        assert!(tree.split("a", "b".into(), Axis::Right));
        assert!(tree.split("b", "c".into(), Axis::Down));
        if let Some(Layout::Split { ratio, .. }) = tree.at_mut(&[true]) {
            *ratio = 3000;
        }
        let n = |from: &str, to| tree.neighbour(from, to);
        assert_eq!(n("c", Direction::Up).as_deref(), Some("b"));
        assert_eq!(n("b", Direction::Down).as_deref(), Some("c"));
        assert_eq!(n("b", Direction::Left).as_deref(), Some("a"));
        assert_eq!(n("c", Direction::Left).as_deref(), Some("a"));
        // From a, c shares more of a's right edge than b does.
        assert_eq!(n("a", Direction::Right).as_deref(), Some("c"));
        assert_eq!(n("a", Direction::Left), None);
        assert_eq!(n("a", Direction::Up), None);
        assert_eq!(n("b", Direction::Up), None);
        assert_eq!(n("missing", Direction::Up), None);
        assert_eq!(
            Layout::Leaf("a".into()).neighbour("a", Direction::Right),
            None
        );
    }
    #[test]
    fn nested_split_close_preserves_sibling_ratio_and_replace_keeps_geometry() {
        let mut tree = Layout::Leaf("a".into());
        assert!(tree.split("a", "b".into(), Axis::Right));
        assert!(tree.split("b", "c".into(), Axis::Down));
        if let Some(Layout::Split { ratio, .. }) = tree.at_mut(&[true]) {
            *ratio = 6700;
        }
        let before = tree.clone();
        assert!(tree.replace("c", "d"));
        assert_eq!(tree.ids(), ["a", "b", "d"]);
        let reduced = tree.without("a").unwrap();
        assert!(matches!(
            reduced,
            Layout::Split {
                axis: Axis::Down,
                ratio: 6700,
                ..
            }
        ));
        assert_eq!(before.ids(), ["a", "b", "c"]);
    }
    #[test]
    fn a_dropped_pane_leaves_its_place_and_takes_half_of_the_target() {
        // a | b, then c under b.
        let mut tree = Layout::Leaf("a".into());
        assert!(tree.split("a", "b".into(), Axis::Right));
        assert!(tree.split("b", "c".into(), Axis::Down));
        // c onto a's left edge: c | a | b, the old b-over-c split gone.
        let left = tree.dropped("c", "a", Some((Axis::Right, true))).unwrap();
        assert_eq!(left.ids(), ["c", "a", "b"]);
        assert!(!format!("{left:?}").contains("Down"));
        // A pane from another tab arrives without disturbing the rest.
        let below = tree.dropped("x", "a", Some((Axis::Down, false))).unwrap();
        assert_eq!(below.ids(), ["a", "x", "b", "c"]);
        // The center trades places and keeps every ratio.
        let swapped = tree.dropped("a", "c", None).unwrap();
        assert_eq!(swapped.ids(), ["c", "b", "a"]);
        assert!(
            tree.dropped("x", "a", None).is_none(),
            "swap needs both here"
        );
        // Onto itself, onto a missing pane, or back where it already is: no change.
        assert!(tree.dropped("a", "a", Some((Axis::Right, false))).is_none());
        assert!(
            tree.dropped("a", "zz", Some((Axis::Right, false)))
                .is_none()
        );
        let pair = tree.clone().without("c").unwrap();
        assert!(pair.dropped("b", "a", Some((Axis::Right, false))).is_none());
        // The only pane of a tab dropped on its own tab has nowhere to go.
        assert!(Layout::Leaf("a".into()).dropped("a", "a", None).is_none());
    }
    #[test]
    fn eight_and_more_panes_have_no_fixed_cap() {
        let mut tree = Layout::Leaf("0".into());
        for n in 1..32 {
            assert!(tree.split(&(n - 1).to_string(), n.to_string(), Axis::Right));
        }
        assert_eq!(tree.ids().len(), 32);
        assert!(tree.valid_ratios());
        for n in 0..31 {
            tree = tree.without(&n.to_string()).unwrap();
        }
        assert_eq!(tree, Layout::Leaf("31".into()));
        assert_eq!(tree.without("31"), None);
    }
}
