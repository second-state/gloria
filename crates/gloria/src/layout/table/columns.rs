//! The widths of the columns of a table (CSS Tables 3, sections 3.8 and 4): the constraints of the cells and of the `col`
//! elements, and the distribution of a width to the columns. The results are the ones of Chrome, also where the
//! specification says something else.

use std::ops::Range;

/// What a cell asks of its columns. The sizes are sizes of the border box.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Need {
    pub min: f32,
    pub max: f32,
    pub percent: Option<f32>,
    /// The border and the padding that come with the percentage, for `table-layout: fixed`.
    pub extra: f32,
    /// The cell has a width that is a length.
    pub fixed: bool,
}

/// A cell that spans columns.
#[derive(Clone, Copy, Debug)]
pub(super) struct Wide {
    pub col: usize,
    pub span: usize,
    pub need: Need,
}

/// One column.
#[derive(Clone, Copy, Debug)]
pub(super) struct Column {
    /// `None`: no cell and no `col` element gave a size.
    min: Option<f32>,
    max: Option<f32>,
    percent: Option<f32>,
    /// See `Need::extra`.
    extra: f32,
    fixed: bool,
    /// `visibility: collapse`: the column has no width after the layout of the rows.
    pub collapsed: bool,
    /// No cell starts here, and no `col` element gives a width: the column has no width, and no spacing follows it.
    pub redundant: bool,
}

impl Column {
    /// A column that no `col` element describes.
    pub fn plain(redundant: bool) -> Column {
        Column { min: None, max: None, percent: None, extra: 0.0, fixed: false, collapsed: false, redundant }
    }

    /// The column of a `col` element with the minimum width `min` and the width `width`.
    pub fn of(min: f32, width: Option<f32>, percent: Option<f32>, fixed: bool, collapsed: bool) -> Column {
        let percent = percent.filter(|p| *p != 0.0);
        Column { min: Some(min), max: width.map(|w| w.max(min)), percent, extra: 0.0, fixed, collapsed, redundant: width.unwrap_or(0.0) == 0.0 && percent.is_none() }
    }

    /// The column gets the needs of a cell. `first`: the first size wins (`table-layout: fixed`).
    fn add(&mut self, need: &Need, first: bool) {
        if first && (self.fixed || (self.percent.is_some() && need.percent.is_none())) {
            return;
        }
        self.redundant = false;
        self.min = Some(self.min.map_or(need.min, |v| v.max(need.min)));
        self.max = Some(match self.max {
            // A cell without a width does not make a column with a width larger than its minimum.
            Some(max) if self.fixed && !need.fixed => max.max(need.min),
            Some(max) => max.max(need.max),
            None => need.max.max(self.least()),
        });
        if let Some(p) = need.percent.filter(|p| self.percent.is_none_or(|v| v < *p)) {
            (self.percent, self.extra) = (Some(p), need.extra);
        }
        self.fixed |= need.fixed;
    }

    fn least(&self) -> f32 {
        self.min.unwrap_or(0.0)
    }

    fn most(&self) -> f32 {
        self.max.unwrap_or(0.0).max(self.least())
    }

    /// The width of a column with a percentage in a table whose columns have the width `total`.
    fn share(&self, percent: f32, total: f32) -> f32 {
        (percent * total).max(self.least()) + self.extra
    }
}

/// The columns of a table.
#[derive(Debug, Default)]
pub(super) struct Columns {
    pub list: Vec<Column>,
    /// `table-layout: fixed`.
    pub fixed_layout: bool,
}

impl Columns {
    /// Gives the needs of the cells to the columns. `cells` has the cells with one column for each column, and `wide`
    /// has the other cells. `gap` is the spacing between two columns.
    pub fn add_cells(&mut self, cells: &[Option<Need>], mut wide: Vec<Wide>, gap: f32) {
        let fixed = self.fixed_layout;
        if self.list.len() < cells.len() {
            self.list.resize(cells.len(), Column::plain(!fixed));
        }
        for w in &wide {
            // The first column of the cell is there, or the first one without `visibility: collapse`.
            let mut range = w.col..(w.col + w.span).min(self.list.len());
            let col = range.find(|i| !self.list[*i].collapsed).unwrap_or(w.col);
            self.list[col].redundant = false;
        }
        for (column, need) in self.list.iter_mut().zip(cells) {
            if let Some(need) = need {
                column.add(need, fixed);
            }
        }
        wide.sort_by_key(|w| (w.span, w.col));
        for w in &wide {
            let range = w.col..(w.col + w.span).min(self.list.len());
            if fixed {
                spread_fixed(&mut self.list[range], &w.need, gap);
            } else {
                spread(&mut self.list[range], &w.need, gap);
            }
        }
        // The percentages have a sum of at most 100 %.
        let mut total = 0.0;
        for c in &mut self.list {
            if let Some(p) = &mut c.percent {
                if !fixed {
                    *p = p.min(1.0 - total).max(0.0);
                }
                total += *p;
            }
        }
        if fixed && total > 1.0 {
            self.list.iter_mut().filter_map(|c| c.percent.as_mut()).for_each(|p| *p /= total);
        }
    }

    /// Takes away the last columns if no `col` element gives them a width. `least` is the number of columns that stay.
    pub fn trim(&mut self, least: usize) {
        let last = self.list.iter().rposition(|c| !c.redundant).map_or(0, |i| i + 1);
        self.list.truncate(last.max(least));
    }

    /// The minimum and the maximum width of the columns together. `percentages`: the percentages of the columns make
    /// the maximum larger, so that each column has room for its content.
    pub fn sums(&self, percentages: bool) -> (f32, f32) {
        let (mut min, mut max, mut rest, mut percent, mut by_percent) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for c in &self.list {
            min += c.least();
            percent += c.percent.unwrap_or(0.0);
            // A column without a cell and without a width has no maximum.
            let Some(own) = c.max else { continue };
            max += own;
            match c.percent {
                Some(p) if p > 0.0 => by_percent = by_percent.max(own / p),
                Some(_) if own > 0.0 => by_percent = LARGEST,
                Some(_) => {}
                None => rest += own,
            }
        }
        if percent > 0.0 && percentages {
            let by_rest = match rest {
                r if r <= 0.0 => 0.0,
                _ if percent >= 0.9999 => LARGEST,
                r => r / (1.0 - percent),
            };
            max = max.max(by_percent.min(LARGEST)).max(by_rest.min(LARGEST));
        }
        (min, max.max(min))
    }

    /// The widths of the columns of a table whose columns have the width `total`.
    pub fn widths(&self, total: f32) -> Vec<f32> {
        if self.fixed_layout { fixed_widths(&self.list, total) } else { distribute(&self.list, total, true) }
    }
}

/// The largest width that the percentages of columns can give to a table, as in Chrome.
pub(super) const LARGEST: f32 = 1_000_000.0;

/// Gives the needs of a cell to the columns that it spans (`table-layout: auto`).
fn spread(columns: &mut [Column], need: &Need, gap: f32) {
    let count = columns.iter().filter(|c| !c.redundant).count();
    let gaps = gap * count.saturating_sub(1) as f32;
    if let Some(percent) = need.percent {
        let own = columns.iter().filter(|c| !c.redundant);
        let (mut have, mut with, mut rest) = (0.0, 0, 0.0);
        for c in own {
            match c.percent {
                Some(p) => {
                    have += p;
                    with += 1;
                }
                None => rest += c.most(),
            }
        }
        let more = percent - have;
        if more > 0.0 && count > with {
            for c in columns.iter_mut().filter(|c| !c.redundant && c.percent.is_none()) {
                c.percent = Some(if rest > 0.0 { more * c.most() / rest } else { more / (count - with) as f32 });
            }
        }
    }
    for c in columns.iter_mut() {
        (c.min, c.max) = (Some(c.least()), Some(c.most()));
    }
    let widths = distribute(columns, (need.min - gaps).max(0.0), true);
    for (c, w) in columns.iter_mut().zip(widths) {
        c.min = Some(c.least().max(w));
        c.max = Some(c.most());
    }
    let widths = distribute(columns, (need.max - gaps).max(0.0), need.fixed);
    for (c, w) in columns.iter_mut().zip(widths) {
        c.max = Some(c.most().max(w));
    }
}

/// The same for `table-layout: fixed`: the columns without a size get equal parts.
fn spread_fixed(columns: &mut [Column], need: &Need, gap: f32) {
    let count = columns.len() as f32;
    let gaps = gap * (count - 1.0);
    let (min, max) = (((need.min - gaps).max(0.0)) / count, ((need.max - gaps).max(0.0)) / count);
    for c in columns {
        c.redundant = false;
        if c.min.is_none() || (!c.fixed && c.percent.is_none()) {
            c.min = Some(if need.fixed { min } else { c.least() });
            c.max = Some(max);
            c.percent = need.percent.map(|p| p / count);
            c.fixed = need.fixed;
        }
    }
}

/// The width distribution algorithm (CSS Tables 3, section 4). `grows`: columns with a width get more than their width if
/// there is no column without a width.
fn distribute(columns: &[Column], total: f32, grows: bool) -> Vec<f32> {
    let used = |c: &&Column| !c.redundant;
    let (mut percents, mut autos, mut fixeds) = (0usize, 0usize, 0usize);
    // The sums of the four guesses: the minimum, then with the percentages, then with the widths, then with the content.
    let mut guess = [0.0f32; 4];
    let (mut auto_max, mut fixed_max, mut percent_sum) = (0.0f32, 0.0f32, 0.0f32);
    for c in columns.iter().filter(used) {
        let (min, max) = (c.least(), c.most());
        let steps = match c.percent {
            Some(p) => {
                percents += 1;
                percent_sum += p;
                let w = c.share(p, total);
                [min, w, w, w]
            }
            None if c.fixed => {
                fixeds += 1;
                fixed_max += max;
                [min, min, max, max]
            }
            None => {
                autos += 1;
                auto_max += max;
                [min, min, min, max]
            }
        };
        for (sum, v) in guess.iter_mut().zip(steps) {
            *sum += v;
        }
    }
    let total = total.max(guess[0]);
    // The part of `extra` for a column: in proportion to `own` of `all`, or an equal part if `all` is zero.
    let part = |extra: f32, own: f32, all: f32, count: usize| if all > 0.0 { extra * own / all } else { extra / count.max(1) as f32 };
    // The numbers of 32 bits have an error, and a column that is a little too small breaks its line.
    let near = 0.004 + total * 1e-6;
    let width = |c: &Column| {
        let (min, max) = (c.least(), c.most());
        match c.percent {
            Some(p) => {
                let w = c.share(p, total);
                if guess[1] >= total {
                    min + part(total - guess[0], w - min, guess[1] - guess[0], percents)
                } else if total > guess[3] && autos == 0 && (fixeds == 0 || !grows) {
                    w + part(total - guess[3], p, percent_sum, percents)
                } else {
                    w
                }
            }
            None if c.fixed => {
                if guess[1] >= total {
                    min
                } else if guess[2] > total + near {
                    min + part(total - guess[1], max - min, guess[2] - guess[1], fixeds)
                } else if total > guess[3] && autos == 0 && grows {
                    max + part(total - guess[3], max, fixed_max, fixeds)
                } else {
                    max
                }
            }
            None => {
                if guess[2] >= total {
                    min
                } else if guess[3] > total + near {
                    min + part(total - guess[2], max - min, guess[3] - guess[2], autos)
                } else {
                    max + part((total - guess[3]).max(0.0), max, auto_max, autos)
                }
            }
        }
    };
    columns.iter().map(|c| if c.redundant { 0.0 } else { width(c) }).collect()
}

/// The widths of the columns for `table-layout: fixed`.
fn fixed_widths(columns: &[Column], total: f32) -> Vec<f32> {
    // A column with the width 0 is a column without a width in each browser.
    let is_fixed = |c: &Column| c.percent.is_none() && c.fixed && c.most() > 0.0;
    let percents: f32 = columns.iter().filter_map(|c| Some(c.share(c.percent?, total))).sum();
    let fixeds: f32 = columns.iter().filter(|c| is_fixed(c)).map(Column::most).sum();
    let autos = columns.iter().filter(|c| c.percent.is_none() && !is_fixed(c)).count();
    let room = (total - percents).max(0.0);
    // The columns with a width become larger only if there is no column without a width.
    let scale = if fixeds > 0.0 && ((fixeds < room && autos == 0) || fixeds > total) { room / fixeds } else { 1.0 };
    let room = (total - fixeds * scale).max(0.0);
    let percent_scale = if percents > 0.0 && ((percents < room && autos == 0) || percents > room) { room / percents } else { 1.0 };
    let rest = (room - percents * percent_scale).max(0.0);
    columns
        .iter()
        .map(|c| match c.percent {
            Some(p) => c.share(p, total) * percent_scale,
            None if is_fixed(c) => c.most() * scale,
            None => rest / autos as f32,
        })
        .collect()
}

/// The places of the columns: the left side of each column in a table from left to right, and the width of all.
pub(super) struct Places {
    /// The place and the width of each column.
    pub at: Vec<(f32, f32)>,
    pub total: f32,
}

impl Places {
    /// `start` is the place of the first column, and `gap` is the spacing between two columns. `collapse`: the columns with
    /// `visibility: collapse` have no width.
    pub fn new(columns: &[Column], widths: &[f32], start: f32, gap: f32, collapse: bool) -> Places {
        let mut x = start;
        let mut end = start;
        let at = columns.iter().zip(widths).map(|(c, w)| {
            if c.redundant || (collapse && c.collapsed) {
                return (end, 0.0);
            }
            let place = (x, *w);
            end = x + w;
            x = end + gap;
            place
        });
        let at = at.collect();
        Places { at, total: end - start }
    }

    /// The place and the width of a cell.
    pub fn span(&self, range: Range<usize>) -> (f32, f32) {
        let x = self.at[range.start].0;
        let end = self.at[range].iter().map(|c| c.0 + c.1).fold(x, f32::max);
        (x, end - x)
    }
}
