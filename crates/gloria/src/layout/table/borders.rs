//! The collapsing border model (CSS 2.2, section 17.6.2; CSS Tables 3, section 3.7): one border for each edge between
//! two cells. A half of the border is in each of the two cells, or in the cell and in the border of the table.

use crate::geom::{Color, Edges, Rect};
use crate::paint::BorderStyle;
use crate::style::ComputedStyle;
use std::ops::Range;

/// The border of one edge of the grid.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Edge {
    width: f32,
    style: BorderStyle,
    color: Color,
    /// The edge is inside of a cell that spans rows or columns.
    inner: bool,
}

impl Edge {
    /// True if a border with this style and width wins over the border of the edge. The border that came first wins over
    /// an equal one.
    fn loses(&self, style: BorderStyle, width: f32) -> bool {
        match (self.style, style) {
            _ if self.inner => false,
            (_, BorderStyle::None) | (BorderStyle::Hidden, _) => false,
            (_, BorderStyle::Hidden) | (BorderStyle::None, _) => true,
            (own, other) => width > self.width || (width == self.width && rank(other) > rank(own)),
        }
    }
}

fn rank(style: BorderStyle) -> u8 {
    use BorderStyle::*;
    match style {
        None | Hidden => 0,
        Inset => 1,
        Groove => 2,
        Outset => 3,
        Ridge => 4,
        Dotted => 5,
        Dashed => 6,
        Solid => 7,
        Double => 8,
    }
}

/// A part of a grid line with one border, for the paint. The rectangle is relative to the border box of the table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub rect: Rect,
    pub style: BorderStyle,
    pub color: Color,
    /// The line goes from the top to the bottom.
    pub vertical: bool,
}

/// The edges of the grid of a table with collapsed borders. For each row there are the edges at the start of each
/// column and at the end of the last one, and the edges at the top of each column. The last row has only the edges at
/// the bottom of the table.
#[derive(Debug)]
pub(super) struct Borders {
    edges: Vec<Edge>,
    rows: usize,
    cols: usize,
}

impl Drop for Borders {
    fn drop(&mut self) {
        crate::layout::meter::sub(self.edges.capacity() * std::mem::size_of::<Edge>());
    }
}

impl Borders {
    /// `None`: the edges need more memory than the layout has.
    pub fn new(rows: usize, cols: usize) -> Option<Borders> {
        let count = (2 * cols + 1) * (rows + 1);
        crate::layout::meter::add(count * std::mem::size_of::<Edge>());
        if crate::layout::meter::over() {
            crate::layout::meter::sub(count * std::mem::size_of::<Edge>());
            return None;
        }
        Some(Borders { edges: vec![Edge::default(); count], rows, cols })
    }

    /// The edge at the start of a column in a row.
    fn side(&self, row: usize, col: usize) -> usize {
        row * (2 * self.cols + 1) + 2 * col
    }

    /// The edge at the top of a column in a row.
    fn top(&self, row: usize, col: usize) -> usize {
        self.side(row, col) + 1
    }

    /// Gives the border of a box to the edges around its rows and its columns. The order of the calls is the order of
    /// the priority. `rtl`: the first column is at the right.
    pub fn add(&mut self, rows: Range<usize>, cols: Range<usize>, style: &ComputedStyle, rtl: bool) {
        let (rows, cols) = (rows.start..rows.end.min(self.rows), cols.start..cols.end.min(self.cols));
        if rows.is_empty() || cols.is_empty() {
            return;
        }
        let edge = |style: BorderStyle, width: f32, color: &crate::css::color::CssColor, current: Color| Edge { width: if style.is_visible() { width } else { 0.0 }, style, color: color.resolve(current), inner: false };
        let (left, right) = (
            edge(style.border_left_style, style.border_left_width, &style.border_left_color, style.color),
            edge(style.border_right_style, style.border_right_width, &style.border_right_color, style.color),
        );
        let (start, end) = if rtl { (right, left) } else { (left, right) };
        let top = edge(style.border_top_style, style.border_top_width, &style.border_top_color, style.color);
        let bottom = edge(style.border_bottom_style, style.border_bottom_width, &style.border_bottom_color, style.color);
        if [start, end, top, bottom].iter().all(|e| e.style == BorderStyle::None) {
            return;
        }
        for col in cols.clone() {
            for (row, e) in [(rows.start, top), (rows.end, bottom)] {
                let at = self.top(row, col);
                self.put(at, e);
            }
        }
        for row in rows {
            for (col, e) in [(cols.start, start), (cols.end, end)] {
                let at = self.side(row, col);
                self.put(at, e);
            }
        }
    }

    fn put(&mut self, at: usize, edge: Edge) {
        let own = &mut self.edges[at];
        if own.loses(edge.style, edge.width) {
            *own = edge;
        }
    }

    /// No border shows inside of a cell.
    pub fn join(&mut self, rows: Range<usize>, cols: Range<usize>) {
        let (rows, cols) = (rows.start..rows.end.min(self.rows), cols.start..cols.end.min(self.cols));
        for row in rows.clone() {
            for col in cols.clone() {
                if row > rows.start {
                    let at = self.top(row, col);
                    self.edges[at] = Edge { inner: true, ..Edge::default() };
                }
                if col > cols.start {
                    let at = self.side(row, col);
                    self.edges[at] = Edge { inner: true, ..Edge::default() };
                }
            }
        }
    }

    /// The border of a cell: a half of the widest border at each side. The left side is the start.
    pub fn of_cell(&self, rows: Range<usize>, cols: Range<usize>) -> Edges {
        let (rows, cols) = (rows.start..rows.end.min(self.rows), cols.start..cols.end.min(self.cols));
        if rows.is_empty() || cols.is_empty() {
            return Edges::default();
        }
        let side = |col: usize| rows.clone().map(|r| self.edges[self.side(r, col)].width).fold(0.0, f32::max) / 2.0;
        let line = |row: usize| cols.clone().map(|c| self.edges[self.top(row, c)].width).fold(0.0, f32::max) / 2.0;
        Edges::new(line(rows.start), side(cols.end), line(rows.end), side(cols.start))
    }

    /// The border of the table. Its sides are the ones of the first row.
    pub fn of_table(&self) -> Edges {
        if self.rows == 0 || self.cols == 0 {
            return Edges::default();
        }
        let all = self.of_cell(0..self.rows, 0..self.cols);
        let first = self.of_cell(0..1, 0..self.cols);
        Edges { left: first.left, right: first.right, ..all }
    }

    /// The lines for the paint. `xs` has the places of the grid lines between the columns, and `ys` the ones between the
    /// rows. The wider lines are last: they are above the other lines where two lines meet.
    pub fn lines(&self, xs: &[f32], ys: &[f32]) -> Vec<Line> {
        let mut lines = Vec::new();
        let width = |row: usize, col: usize| -> (f32, f32) {
            // The widest line from the top to the bottom, and the widest line from the left to the right, at a point of the grid.
            let side = |r: usize| if r < self.rows { self.edges[self.side(r, col)].width } else { 0.0 };
            let top = |c: usize| if c < self.cols { self.edges[self.top(row, c)].width } else { 0.0 };
            (side(row).max(if row > 0 { side(row - 1) } else { 0.0 }), top(col).max(if col > 0 { top(col - 1) } else { 0.0 }))
        };
        for row in 0..=self.rows {
            self.runs(self.cols, |col| self.edges[self.top(row, col)], |edge, from, to| {
                let (a, b) = (xs[from], xs[to]);
                let (left, right) = if a <= b { ((a, from), (b, to)) } else { ((b, to), (a, from)) };
                let x = left.0 - width(row, left.1).0 / 2.0;
                let end = right.0 + width(row, right.1).0 / 2.0;
                lines.push(Line { rect: Rect::new(x, ys[row] - edge.width / 2.0, end - x, edge.width), style: edge.style, color: edge.color, vertical: false });
            });
        }
        for col in 0..=self.cols {
            self.runs(self.rows, |row| self.edges[self.side(row, col)], |edge, from, to| {
                let y = ys[from] - width(from, col).1 / 2.0;
                let end = ys[to] + width(to, col).1 / 2.0;
                lines.push(Line { rect: Rect::new(xs[col] - edge.width / 2.0, y, edge.width, end - y), style: edge.style, color: edge.color, vertical: true });
            });
        }
        let size = |l: &Line| if l.vertical { l.rect.width } else { l.rect.height };
        lines.sort_by(|a, b| size(a).total_cmp(&size(b)).then(rank(a.style).cmp(&rank(b.style))));
        lines
    }

    /// Calls `found` for each run of equal edges that show.
    fn runs(&self, count: usize, at: impl Fn(usize) -> Edge, mut found: impl FnMut(Edge, usize, usize)) {
        let mut from = 0;
        while from < count {
            let edge = at(from);
            let mut to = from + 1;
            while to < count && at(to) == edge {
                to += 1;
            }
            if edge.style.is_visible() && edge.width > 0.0 {
                found(edge, from, to);
            }
            from = to;
        }
    }
}
