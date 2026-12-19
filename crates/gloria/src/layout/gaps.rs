//! The gaps of a grid, a flex container, and a multi-column container, for the rules in them (CSS Gap Decorations 1).
//!
//! A container whose rules show gets one more child: a fragment with the role `gaps`, which has the geometry of the gaps
//! (`BoxContent::Gaps`). `paint::gaps` makes the rules from it. A container without rules does no work here. A container
//! with `reading-flow` gets the fragment too, for the order of its items.

use super::LayoutCx;
use super::fragment::{BoxContent, BoxFrag, Fragment};
use super::meter;
use crate::dom::NodeId;
use crate::geom::{Edges, Rect};
use crate::style::{ComputedStyle, PointerEvents};
use std::rc::Rc;

/// The role of the fragment.
pub(crate) const ROLE: &str = "gaps";

/// The end of a piece that is the edge of the content, and not another gap.
pub(crate) const EDGE: u32 = u32::MAX;

/// The place of a flex line on the cross axis, and the gaps between its items on the main axis: the start and the size.
pub(super) type FlexLine = ((f32, f32), Vec<(f32, f32)>);

/// The largest number of cells of a grid, or of a multi-column container, whose rules show.
pub const MAX_CELLS: usize = 1 << 18;

/// The part of a gap between two gaps of the other axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub start: f32,
    pub end: f32,
    /// The gap of the other axis at each end, or `EDGE`.
    pub before: u32,
    pub after: u32,
    /// An item goes across the gap here.
    pub spanned: bool,
    /// An item is at the first side of the gap, and at the second side.
    pub sides: [bool; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    pub start: f32,
    pub size: f32,
    pub pieces: std::ops::Range<u32>,
}

/// The gaps in the logical space of the container: the position 0 is the start of the content box, also for
/// `direction: rtl`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gaps {
    /// The gaps between the columns, and the gaps between the rows.
    pub axes: [Vec<Gap>; 2],
    pub pieces: Vec<Piece>,
    pub multicol: bool,
    /// The width of the content box if the first column is at the right.
    pub mirror: Option<f32>,
    /// The items of the container in the order in which they show, if `reading-flow` asks for it (`input::focus`).
    pub reading: Vec<NodeId>,
}

impl Gaps {
    pub(super) fn bytes(&self) -> usize {
        (self.axes[0].capacity() + self.axes[1].capacity()) * std::mem::size_of::<Gap>() + self.pieces.capacity() * std::mem::size_of::<Piece>()
            + self.reading.capacity() * std::mem::size_of::<NodeId>() + 5 * meter::BLOCK
    }

    /// Adds a gap with the pieces from `pieces`.
    pub(super) fn push(&mut self, axis: usize, start: f32, size: f32, pieces: impl IntoIterator<Item = Piece>) {
        let from = self.pieces.len() as u32;
        self.pieces.extend(pieces.into_iter().filter(|p| p.end > p.start));
        self.axes[axis].push(Gap { start, size, pieces: from..self.pieces.len() as u32 });
    }

    /// The gaps of a grid. `tracks` has the start and the size of the columns and of the rows, and `items` has the columns
    /// and the rows of each item.
    pub(super) fn grid(tracks: [&[(f32, f32)]; 2], items: &[[(usize, usize); 2]]) -> Gaps {
        let mut out = Gaps::default();
        let (cols, rows) = (tracks[0].len(), tracks[1].len());
        if cols == 0 || rows == 0 || cols.saturating_mul(rows) > MAX_CELLS {
            return out;
        }
        // The number of the items in each cell, and the number of the items that go across the end of a cell on each axis. The
        // tables have the differences first, so an item is four steps for each of them.
        let at = |c: usize, r: usize| r * (cols + 1) + c;
        let mut tables = [(); 3].map(|_| vec![0i32; (cols + 1) * (rows + 1)]);
        for [(c, d), (r, s)] in items {
            let (d, s) = ((*d).min(cols), (*s).min(rows));
            let (c, r) = ((*c).min(d), (*r).min(s));
            for (table, d, s) in [(0, d, s), (1, d.max(1) - 1, s), (2, d, s.max(1) - 1)] {
                if c < d && r < s {
                    tables[table][at(c, r)] += 1;
                    tables[table][at(d, r)] -= 1;
                    tables[table][at(c, s)] -= 1;
                    tables[table][at(d, s)] += 1;
                }
            }
        }
        for table in &mut tables {
            for r in 0..rows {
                for c in 0..cols {
                    let above = if r > 0 { table[at(c, r - 1)] } else { 0 };
                    let left = if c > 0 { table[at(c - 1, r)] } else { 0 };
                    let both = if r > 0 && c > 0 { table[at(c - 1, r - 1)] } else { 0 };
                    table[at(c, r)] += above + left - both;
                }
            }
        }
        // The number of the gap after each track. Tracks without a distance have none.
        let end = |t: &(f32, f32)| t.0 + t.1;
        let numbers = tracks.map(|list| {
            let mut n = 0;
            list.windows(2)
                .map(|w| {
                    let gap = w[1].0 - end(&w[0]) > 0.01;
                    n += u32::from(gap);
                    if gap { n - 1 } else { EDGE }
                })
                .collect::<Vec<u32>>()
        });
        for axis in 0..2 {
            let (along, across) = (tracks[1 - axis], tracks[axis]);
            for (i, w) in across.windows(2).enumerate() {
                if numbers[axis][i] == EDGE {
                    continue;
                }
                let cell = |i: usize, k: usize| if axis == 0 { at(i, k) } else { at(k, i) };
                let pieces = along.iter().enumerate().map(|(k, t)| Piece {
                    start: t.0,
                    end: end(t),
                    before: if k > 0 { numbers[1 - axis][k - 1] } else { EDGE },
                    after: numbers[1 - axis].get(k).copied().unwrap_or(EDGE),
                    spanned: tables[1 + axis][cell(i, k)] > 0,
                    sides: [tables[0][cell(i, k)] > 0, tables[0][cell(i + 1, k)] > 0],
                });
                out.push(axis, end(&w[0]), w[1].0 - end(&w[0]), pieces);
            }
        }
        out
    }

    /// The gaps of a flex container. Each line has its place on the cross axis and its gaps on the main axis, in the order
    /// of the items. `main` is the axis of the gaps between the items of a line, and `size` is the main size.
    pub(super) fn flex(lines: &[FlexLine], main: usize, size: f32) -> Gaps {
        let mut out = Gaps::default();
        let crossing = |k: usize| {
            let (a, b) = (lines.get(k)?.0, lines.get(k + 1)?.0);
            let start = (a.0 + a.1).min(b.0 + b.1);
            let gap = a.0.max(b.0) - start;
            (gap > 0.01).then_some((start, gap))
        };
        // The number of the gap after each line.
        let mut n = 0;
        let numbers: Vec<u32> = (0..lines.len())
            .map(|k| {
                let gap = crossing(k).is_some();
                n += u32::from(gap);
                if gap { n - 1 } else { EDGE }
            })
            .collect();
        let full = |start, end, before, after| Piece { start, end, before, after, spanned: false, sides: [true; 2] };
        let mut first = vec![0u32];
        for (k, ((start, cross), gaps)) in lines.iter().enumerate() {
            let (mut before, mut after) = (if k > 0 { numbers[k - 1] } else { EDGE }, numbers[k]);
            // `wrap-reverse`: the first line is the last one on the axis.
            if lines.len() > 1 && lines[0].0.0 > lines[1].0.0 {
                std::mem::swap(&mut before, &mut after);
            }
            for (at, gap) in gaps {
                out.push(main, *at, *gap, [full(*start, start + cross, before, after)]);
            }
            first.push(out.axes[main].len() as u32);
        }
        for k in 0..lines.len() {
            let Some((start, gap)) = crossing(k) else { continue };
            let mut cuts: Vec<(f32, f32, u32)> = Vec::new();
            for line in [k, k + 1] {
                cuts.extend(lines[line].1.iter().zip(first[line]..).map(|(g, i)| (g.0, g.1, i)));
            }
            cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut pieces = Vec::new();
            let (mut at, mut before) = (0.0f32, EDGE);
            for (start, gap, i) in cuts {
                pieces.push(full(at, start, before, i));
                if start + gap > at {
                    (at, before) = (start + gap, i);
                }
            }
            pieces.push(full(at, size, before, EDGE));
            out.push(1 - main, start, gap, pieces);
        }
        out
    }

    /// The fragment for a container whose content box starts at (`x`, `y`) in its border box.
    pub(super) fn fragment(self, cx: &mut LayoutCx, x: f32, y: f32) -> Option<Fragment> {
        if self.axes.iter().all(Vec::is_empty) && self.reading.is_empty() {
            return None;
        }
        Some(Fragment::new_box(
            Rect::new(x, y, 0.0, 0.0),
            BoxFrag {
                style: plain(cx),
                node: None,
                border: Edges::default(),
                padding: Edges::default(),
                margin: Edges::default(),
                inset: Edges::default(),
                content: BoxContent::Gaps(Rc::new(self)),
                inline: false,
                first_baseline: None,
                last_baseline: None,
                end_baseline: None,
        flow_end: (0.0, 0.0),
        tracks: None,
                overflow: Rect::default(),
                sticky: Default::default(),
                flow: Default::default(),
                order: 0,
                slice: None,
                role: ROLE,
                paint: Default::default(),
            },
        ))
    }
}

/// The style of a fragment that only has a place.
fn plain(cx: &mut LayoutCx) -> Rc<ComputedStyle> {
    cx.plain
        .get_or_insert_with(|| {
            // The page keeps the style with the fragment tree.
            meter::add(meter::STYLE);
            let mut style = ComputedStyle::initial();
            style.pointer_events = PointerEvents::None;
            Rc::new(style)
        })
        .clone()
}
