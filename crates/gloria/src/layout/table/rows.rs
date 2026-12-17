//! The heights of the rows of a table (CSS Tables 3, sections 3.9 and 3.10). The specification leaves most of the
//! distribution open: the rules here are the ones of Chrome.

use std::cmp::Reverse;

/// One row.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct RowSize {
    pub height: f32,
    /// The largest percentage of the row and of its cells, as a fraction.
    pub percent: Option<f32>,
    /// The row or one of its cells has a height that is a length.
    pub fixed: bool,
    /// A cell that spans rows starts here.
    pub starts_span: bool,
    /// `visibility: collapse`.
    pub collapsed: bool,
}

/// A run of rows: a row group, or the rows next to each other that are children of the table.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Section {
    pub start: usize,
    pub end: usize,
    /// The height of the rows with the spacing between them.
    pub height: f32,
    pub percent: Option<f32>,
    pub fixed: bool,
    /// Not a header and not a footer.
    pub body: bool,
}

/// A cell that spans rows.
#[derive(Clone, Copy, Debug)]
pub(super) struct Tall {
    pub row: usize,
    pub span: usize,
    pub height: f32,
}

/// Makes the rows of the tall cells high enough. `gap` is the spacing between two rows.
pub(super) fn fit_tall(rows: &mut [RowSize], mut tall: Vec<Tall>, gap: f32) {
    if tall.is_empty() {
        return;
    }
    // A cell inside the rows of another cell comes first, and of two other cells the one that starts first.
    tall.sort_by(|a, b| (a.row + a.span, Reverse(a.row)).cmp(&(b.row + b.span, Reverse(b.row))).then(b.height.total_cmp(&a.height)));
    // The rows only grow: a cell that fits into the first heights needs no work.
    let mut before = Vec::with_capacity(rows.len() + 1);
    let mut sum = 0.0f64;
    before.push(sum);
    for r in rows.iter() {
        sum += f64::from(r.height);
        before.push(sum);
    }
    for t in tall {
        let have = before[t.row + t.span] - before[t.row];
        if have + f64::from(gap) * (t.span - 1) as f64 >= f64::from(t.height) {
            continue;
        }
        grow_rows(&mut rows[t.row..t.row + t.span], t.height, true, gap, None);
    }
}

/// Makes the rows higher, so that they have the height `wanted` with the spacing between them. `spanned`: the rows are the
/// rows of a cell. `base` is the height that the percentages of the rows read.
pub(super) fn grow_rows(rows: &mut [RowSize], wanted: f32, spanned: bool, gap: f32, base: Option<f32>) {
    if rows.is_empty() {
        return;
    }
    let count = rows.len();
    let mut total: f32 = rows.iter().map(|r| r.height).sum();
    let mut extra = wanted - gap * (count - 1) as f32 - total;
    if extra <= 0.0 {
        return;
    }
    let missing = |r: &RowSize| r.percent.filter(|p| *p > 0.0).zip(base).map_or(0.0, |(p, base)| (p * base - r.height).max(0.0));
    let lacks: Vec<f32> = rows.iter().map(missing).collect();
    let empty: Vec<bool> = rows.iter().zip(&lacks).map(|(r, lack)| r.height == 0.0 && *lack == 0.0).collect();
    // The rows that keep their height while there are other rows with content.
    let fixed = |r: &RowSize| if r.percent.is_some() && base.is_some() { true } else { r.fixed };
    // The rows with a percentage grow up to their percentage.
    let all: f32 = lacks.iter().sum();
    if all > 0.0 {
        let part = (extra / all).min(1.0);
        for (r, lack) in rows.iter_mut().zip(&lacks) {
            r.height += lack * part;
            total += lack * part;
        }
        extra -= all.min(extra);
        if extra <= 0.0 {
            return;
        }
    }
    // The rows in which another tall cell starts share the rest.
    let starts = |i: usize, r: &RowSize| spanned && i > 0 && r.starts_span;
    let n = rows.iter().enumerate().filter(|(i, r)| starts(*i, r)).count();
    if n > 0 {
        rows.iter_mut().enumerate().filter(|(i, r)| starts(*i, r)).for_each(|(_, r)| r.height += extra / n as f32);
        return;
    }
    // Then the rows with content and without a height, in proportion to their heights.
    let free: f32 = rows.iter().zip(&empty).filter(|(r, e)| !**e && !fixed(r)).map(|(r, _)| r.height).sum();
    if free > 0.0 {
        rows.iter_mut().zip(&empty).filter(|(r, e)| !**e && !fixed(r)).for_each(|(r, _)| r.height += extra * r.height / free);
        return;
    }
    let empties = empty.iter().filter(|e| **e).count();
    if empties > 0 {
        if spanned {
            if empties == count {
                rows[count - 1].height += extra;
                return;
            }
        } else {
            // Each row with content has a height here: the empty rows grow, and the ones without a height first.
            let open = rows.iter().zip(&empty).filter(|(r, e)| **e && !fixed(r)).count();
            let grows = |r: &RowSize, e: bool| e && (open == 0 || !fixed(r));
            let n = if open > 0 { open } else { empties };
            rows.iter_mut().zip(&empty).filter(|(r, e)| grows(r, **e)).for_each(|(r, _)| r.height += extra / n as f32);
            return;
        }
    }
    if total > 0.0 {
        rows.iter_mut().for_each(|r| r.height += extra * r.height / total);
    }
}

/// Makes the row groups higher, so that they have the height `wanted` without the spacing around them.
pub(super) fn grow_sections(sections: &mut [Section], rows: &mut [RowSize], wanted: f32, gap: f32) {
    let total: f32 = sections.iter().map(|s| s.height).sum();
    let mut extra = wanted - total;
    if extra <= 0.0 {
        return;
    }
    let before: Vec<f32> = sections.iter().map(|s| s.height).collect();
    // The row groups with a percentage grow up to their percentage.
    let lacks: Vec<f32> = sections.iter().map(|s| s.percent.map_or(0.0, |p| (p * wanted - s.height).max(0.0))).collect();
    let all: f32 = lacks.iter().sum();
    if all > 0.0 {
        let part = (extra / all).min(1.0);
        sections.iter_mut().zip(&lacks).for_each(|(s, lack)| s.height += lack * part);
        extra -= all.min(extra);
    }
    if extra > 0.0 {
        // The bodies grow. The header and the footer grow only if there is no body.
        let bodies = sections.iter().any(|s| s.body);
        // The ones without a height are first, and the ones with a percentage are last.
        let turn = |s: &Section| match (s.percent, s.fixed) {
            _ if bodies && !s.body => 3,
            (Some(_), _) => 2,
            (None, fixed) => u8::from(fixed),
        };
        let first = sections.iter().map(turn).min().unwrap_or(3);
        let sum: f32 = sections.iter().filter(|s| turn(s) == first).map(|s| s.height).sum();
        let n = sections.iter().filter(|s| turn(s) == first).count();
        for s in sections.iter_mut().filter(|s| turn(s) == first) {
            s.height += if sum > 0.0 { extra * s.height / sum } else { extra / n as f32 };
        }
    }
    for (s, before) in sections.iter().zip(before) {
        if s.height > before {
            grow_rows(&mut rows[s.start..s.end], s.height, false, gap, Some(s.height));
        }
    }
}

/// The baseline that the cells of a row share.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Baseline {
    /// The largest distance from the top of a cell to its baseline, and from the baseline to the bottom of a cell.
    line: Option<(f32, f32)>,
    /// The smallest distance from the bottom of the content box of a cell to its border edge.
    bottom: Option<f32>,
}

impl Baseline {
    /// `baseline` is the one of a cell that is aligned with it. `under` is the border and the padding at the bottom.
    pub fn add(&mut self, baseline: Option<f32>, height: f32, spans: bool, under: f32) {
        if let Some(v) = baseline {
            let down = if spans { 0.0 } else { height - v };
            self.line = Some(self.line.map_or((v, down), |(a, d)| (a.max(v), d.max(down))));
        }
        self.bottom = Some(self.bottom.map_or(under, |v| v.min(under)));
    }

    /// The height that the cells on the baseline need.
    pub fn height(&self) -> f32 {
        self.line.map_or(0.0, |(up, down)| up + down)
    }

    /// The distance from the top of a row with the height `height` to the baseline of its cells.
    pub fn line(&self) -> Option<f32> {
        self.line.map(|l| l.0)
    }

    /// The baseline of the row. A row without a line has the bottom of the content of its cells.
    pub fn of_row(&self, height: f32) -> f32 {
        self.line().unwrap_or_else(|| self.bottom.map_or(0.0, |b| (height - b).max(0.0)))
    }
}
