//! Where a flow's boxes and wires go: columns left to right, a new row when they run out of
//! room, never a sideways scroll. Numbers only; `flow.rs` draws them.
use fibo_core::task_flow::{Flow, FlowBox, StepState};
use std::collections::HashMap;

pub(super) const NODE: f32 = 48.;
/// The room a wire takes past a column it does not stop in.
pub(super) const PASS: f32 = 8.;
pub(super) const GAP: f32 = 8.;
/// Between two columns, where the wires turn.
pub(super) const GUTTER: f32 = 34.;
pub(super) const ROW_GAP: f32 = 24.;
/// Uprights that would lie on each other stand this far apart.
const LANE: f32 = 6.;
/// How far a wire to the next row goes out past the boxes.
const AROUND: f32 = 10.;
/// Narrower than this a box says nothing.
pub(super) const COLUMN_MIN: f32 = 150.;
const COLUMNS_MOST: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Cell {
    Box(FlowBox),
    /// The finished steps a long flow begins with, as one box.
    Folded(Vec<usize>),
    Pass,
}
struct Place {
    cell: Cell,
    /// What leaves it goes on.
    done: bool,
    /// Everything before it is done.
    ready: bool,
}
/// A straight piece of a wire, from the grid's top left. Dashed until it has been walked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Line {
    pub(super) from: (f32, f32),
    pub(super) to: (f32, f32),
    pub(super) walked: bool,
}
pub(super) struct Grid {
    places: Vec<Place>,
    /// Places by column, top to bottom.
    columns: Vec<Vec<usize>>,
    /// Between places in columns next to each other.
    links: Vec<(usize, usize)>,
    /// Columns in one row.
    pub(super) per: usize,
    /// Finished steps at the start could be put into one box.
    pub(super) folds: bool,
}

/// How many columns fit side by side in `width`.
pub(super) fn room(width: f32) -> usize {
    (((width + GUTTER) / (COLUMN_MIN + GUTTER)) as usize).clamp(1, COLUMNS_MOST)
}

impl Grid {
    /// `met` answers whether a step of another todo is done.
    pub(super) fn new(
        flow: &Flow,
        met: impl Fn(&fibo_core::model::StepRef) -> bool,
        room: usize,
        unfolded: bool,
    ) -> Self {
        let count = flow.columns.len();
        // Three stand in the same places in every todo, so the page reads as one table.
        let per = if count <= 3 { room.min(3) } else { room };
        let done = |b: &FlowBox| match b {
            FlowBox::Step(i) => flow.steps[*i].state == StepState::Done,
            FlowBox::Elsewhere(on) => met(on),
        };
        let finished = (flow.columns.iter())
            .take_while(|c| c.iter().all(|b| matches!(b, FlowBox::Step(_)) && done(b)))
            .count();
        let fold = match count > per {
            true => (count - per + 1).min(finished),
            false => 0,
        };
        let folds = fold > 1;
        let fold = if folds && !unfolded { fold } else { 0 };

        let mut places: Vec<Place> = vec![];
        let mut columns: Vec<Vec<usize>> = vec![];
        let mut at: Vec<(&FlowBox, usize)> = vec![];
        if fold > 0 {
            let steps = (flow.columns[..fold].iter().flatten())
                .filter_map(|b| match b {
                    FlowBox::Step(i) => Some(*i),
                    FlowBox::Elsewhere(_) => None,
                })
                .collect();
            places.push(Place {
                cell: Cell::Folded(steps),
                done: true,
                ready: true,
            });
            columns.push(vec![0]);
            at.extend(flow.columns[..fold].iter().flatten().map(|b| (b, 0)));
        }
        for column in &flow.columns[fold..] {
            let mut here = vec![];
            for b in column {
                at.push((b, places.len()));
                here.push(places.len());
                places.push(Place {
                    cell: Cell::Box(b.clone()),
                    done: done(b),
                    ready: match b {
                        FlowBox::Step(i) => flow.steps[*i].state != StepState::Behind,
                        FlowBox::Elsewhere(_) => true,
                    },
                });
            }
            columns.push(here);
        }
        let mut grid = Self {
            places,
            columns,
            links: vec![],
            per,
            folds,
        };
        let place = |b: &FlowBox| at.iter().find(|(seen, _)| *seen == b).map(|(_, i)| *i);
        let mut passes = HashMap::new();
        for (from, to) in &flow.wires {
            if let (Some(from), Some(to)) = (place(from), place(&FlowBox::Step(*to))) {
                grid.link(from, to, &mut passes);
            }
        }
        grid
    }

    fn column_of(&self, place: usize) -> usize {
        (self.columns.iter().position(|c| c.contains(&place))).unwrap_or(0)
    }
    fn link(&mut self, from: usize, to: usize, passes: &mut HashMap<(usize, usize), usize>) {
        let (start, end) = (self.column_of(from), self.column_of(to));
        let done = self.places[from].done;
        // Past the columns between on the side the wire ends up on.
        let last = &self.columns[end];
        let row = last.iter().position(|p| *p == to).unwrap_or(0);
        let below = (row + 1) * 2 > last.len();
        let mut at = from;
        for column in start + 1..end {
            let pass = *passes.entry((from, column)).or_insert_with(|| {
                self.places.push(Place {
                    cell: Cell::Pass,
                    done,
                    ready: done,
                });
                let pass = self.places.len() - 1;
                let place = if below { self.columns[column].len() } else { 0 };
                self.columns[column].insert(place, pass);
                pass
            });
            if !self.links.contains(&(at, pass)) {
                self.links.push((at, pass));
            }
            at = pass;
        }
        // Both in the folded box, or said already.
        if start < end && !self.links.contains(&(at, to)) {
            self.links.push((at, to));
        }
    }

    /// The columns of each row, each with what stands in it.
    pub(super) fn rows(&self) -> impl Iterator<Item = Vec<Vec<&Cell>>> {
        self.columns.chunks(self.per).map(|row| {
            (row.iter())
                .map(|column| column.iter().map(|p| &self.places[*p].cell).collect())
                .collect()
        })
    }
    fn tall(&self, column: usize) -> f32 {
        let cells = &self.columns[column];
        let each = cells.iter().map(|p| match self.places[*p].cell {
            Cell::Pass => PASS,
            _ => NODE,
        });
        each.sum::<f32>() + GAP * cells.len().saturating_sub(1) as f32
    }
    pub(super) fn row_height(&self, row: usize) -> f32 {
        let from = row * self.per;
        (from..self.columns.len().min(from + self.per))
            .map(|c| self.tall(c))
            .fold(0., f32::max)
    }
    fn row_top(&self, row: usize) -> f32 {
        (0..row).map(|r| self.row_height(r) + ROW_GAP).sum()
    }
    /// The middle of each place, by place.
    fn middles(&self) -> Vec<f32> {
        let mut middles = vec![0.; self.places.len()];
        for (c, column) in self.columns.iter().enumerate() {
            let row = c / self.per;
            let mut y = self.row_top(row) + (self.row_height(row) - self.tall(c)) / 2.;
            for p in column {
                let tall = match self.places[*p].cell {
                    Cell::Pass => PASS,
                    _ => NODE,
                };
                middles[*p] = y + tall / 2.;
                y += tall + GAP;
            }
        }
        middles
    }

    /// Every wire's pieces when the grid is `width` wide.
    pub(super) fn lines(&self, width: f32) -> Vec<Line> {
        let per = self.per as f32;
        let wide = (width - GUTTER * (per - 1.)) / per;
        let left = |c: usize| (c % self.per) as f32 * (wide + GUTTER);
        let y = self.middles();
        let mut lines = vec![];
        let mut line = |from: (f32, f32), to: (f32, f32), walked: bool| {
            if from != to {
                lines.push(Line { from, to, walked });
            }
        };
        for (c, column) in self.columns.iter().enumerate() {
            for p in column {
                if self.places[*p].cell == Cell::Pass {
                    let (from, to) = ((left(c), y[*p]), (left(c) + wide, y[*p]));
                    line(from, to, self.places[*p].done);
                }
            }
            if c + 1 == self.columns.len() {
                break;
            }
            // What goes on to the same places shares one upright; anything else has its
            // own, so no two wires read as joined when they are not.
            let mut lanes: Vec<(Vec<usize>, Vec<usize>)> = vec![];
            for p in column {
                let mut to: Vec<usize> = (self.links.iter())
                    .filter(|(from, _)| from == p)
                    .map(|(_, to)| *to)
                    .collect();
                to.sort_unstable();
                if to.is_empty() {
                    continue;
                }
                match lanes.iter_mut().find(|(seen, _)| *seen == to) {
                    Some((_, from)) => from.push(*p),
                    None => lanes.push((to, vec![*p])),
                }
            }
            let right = left(c) + wide;
            if (c + 1) % self.per == 0 {
                // Down and round to the next row, as one wire.
                let from: Vec<usize> = lanes.iter().flat_map(|(_, from)| from.clone()).collect();
                let Some(top) = from.iter().map(|p| y[*p]).reduce(f32::min) else {
                    continue;
                };
                let walked = from.iter().all(|p| self.places[*p].done);
                for p in &from {
                    let out = (right + AROUND, y[*p]);
                    line((right, y[*p]), out, self.places[*p].done);
                }
                let between = self.row_top(c / self.per + 1) - ROW_GAP / 2.;
                line((right + AROUND, top), (right + AROUND, between), walked);
                line((right + AROUND, between), (-AROUND, between), walked);
                let to: Vec<usize> = lanes.iter().flat_map(|(to, _)| to.clone()).collect();
                let low = to.iter().map(|p| y[*p]).fold(between, f32::max);
                line((-AROUND, between), (-AROUND, low), walked);
                for p in &to {
                    line((-AROUND, y[*p]), (0., y[*p]), self.places[*p].ready);
                }
                continue;
            }
            let span = |(to, from): &(Vec<usize>, Vec<usize>)| {
                let all = || from.iter().chain(to).map(|p| y[*p]);
                (
                    all().fold(f32::MAX, f32::min),
                    all().fold(f32::MIN, f32::max),
                )
            };
            let bends = lanes.iter().filter(|lane| {
                let (top, bottom) = span(lane);
                top < bottom
            });
            let middle = (bends.count().max(1) - 1) as f32 / 2.;
            let mut nth = 0.;
            for lane in &lanes {
                let (top, bottom) = span(lane);
                let bent = top < bottom;
                let turn = right + GUTTER / 2. + if bent { (nth - middle) * LANE } else { 0. };
                nth += f32::from(u8::from(bent));
                let (to, from) = lane;
                let walked = from.iter().all(|p| self.places[*p].done);
                for p in from {
                    line((right, y[*p]), (turn, y[*p]), self.places[*p].done);
                }
                line((turn, top), (turn, bottom), walked);
                for p in to {
                    line(
                        (turn, y[*p]),
                        (right + GUTTER, y[*p]),
                        walked && self.places[*p].ready,
                    );
                }
            }
        }
        lines
    }
}

#[cfg(test)]
#[path = "grid_tests.rs"]
mod tests;
