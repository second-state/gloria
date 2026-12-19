//! Table layout (CSS 2.2, section 17; CSS Tables 3): the grid, the widths of the columns, the heights of the rows, and
//! the fragments. `docs/browser-design.md`, section 6, "Table layout", has the rules.

mod borders;
mod columns;
mod rows;

use super::float::FloatCtx;
use super::fragment::{BoxContent, BoxFrag, Fragment};
use super::tree::{BoxKind, LayoutBox};
use super::{multicol, AbsPending, BoxHeight, Cb, Dims, LayoutCx};
use crate::geom::{Edges, Point, Rect, Size as GSize};
use crate::style::*;
use borders::Borders;
pub use borders::Line;
use columns::{Column, Columns, Need, Places, Wide};
use rows::{Baseline, RowSize, Section, Tall};
use std::ops::Range;

/// What the paint reads of a table with captions or with collapsed borders (`BoxContent::Table`).
#[derive(Clone, Debug, PartialEq)]
pub struct TableBox {
    /// The border box of the grid, relative to the box of the table. The captions are outside of it.
    pub grid: Rect,
    /// The collapsed borders.
    pub lines: Option<Vec<Line>>,
}

impl TableBox {
    pub fn bytes(&self) -> usize {
        std::mem::size_of::<TableBox>() + self.lines.as_ref().map_or(0, |l| l.capacity() * std::mem::size_of::<Line>() + super::meter::BLOCK)
    }
}

/// The widths of a table that do not depend on its containing block.
#[derive(Clone, Copy, Debug)]
pub(super) struct Sizes {
    /// The border of the table: a half of the collapsed borders, or the borders of the style.
    border: Edges,
    /// The smallest and the largest width of the content box of the grid.
    min: f32,
    max: f32,
    /// The largest width without the percentages of the columns.
    plain: f32,
    /// The smallest width of the margin boxes of the captions.
    caption: f32,
    /// The space of a table without columns in the size of the box around it. The table itself does not have it.
    empty: f32,
}

impl Sizes {
    /// The smallest and the largest width of the border box. `extra` is the border and the padding.
    fn outer(&self, extra: f32) -> (f32, f32) {
        ((self.min + extra).max(self.caption), (self.max + extra).max(self.caption))
    }
}

struct Cell<'a> {
    b: &'a LayoutBox,
    row: usize,
    col: usize,
    colspan: usize,
    rowspan: usize,
    /// The collapsed borders of the cell.
    border: Option<Edges>,
}

impl Cell<'_> {
    fn cols(&self, count: usize) -> Range<usize> {
        self.col..(self.col + self.colspan).min(count)
    }

    /// The border and the padding of the cell.
    fn dims(&self, cx: &LayoutCx, cb_width: f32) -> Dims {
        let mut dims = cx.dims(&self.b.style, cb_width);
        if let Some(border) = self.border {
            dims.border = border;
        }
        dims
    }
}

struct Row<'a> {
    b: &'a LayoutBox,
    /// The cells of the row in `Grid::cells`.
    cells: Range<usize>,
}

/// The rows of a row group, or the rows next to each other that are children of the table.
struct Group<'a> {
    b: Option<&'a LayoutBox>,
    rows: Range<usize>,
    body: bool,
}

/// A `col` element or a `colgroup` element with its columns.
struct Col<'a> {
    b: &'a LayoutBox,
    cols: Range<usize>,
    group: bool,
}

struct Grid<'a> {
    cells: Vec<Cell<'a>>,
    rows: Vec<Row<'a>>,
    groups: Vec<Group<'a>>,
    captions: Vec<&'a LayoutBox>,
    cols: Vec<Col<'a>>,
    /// The columns that the cells have.
    ncols: usize,
    /// The columns that the `col` elements describe.
    described: usize,
}

/// Finds the rows, the cells, and the columns (HTML, "forming a table").
fn build_grid(table: &LayoutBox) -> Grid<'_> {
    let mut grid = Grid { cells: Vec::new(), rows: Vec::new(), groups: Vec::new(), captions: Vec::new(), cols: Vec::new(), ncols: 0, described: 0 };
    let (mut header, mut footer) = (None, None);
    let mut bodies: Vec<&LayoutBox> = Vec::new();
    for c in &table.children {
        match c.kind {
            BoxKind::Caption => grid.captions.push(c),
            BoxKind::Column => {
                let cols = grid.described..grid.described + c.span.0 as usize;
                grid.described = cols.end;
                grid.cols.push(Col { b: c, cols, group: false });
            }
            BoxKind::ColumnGroup => {
                let at = grid.cols.len();
                let start = grid.described;
                grid.cols.push(Col { b: c, cols: start..start, group: true });
                let mut has = false;
                for k in c.children.iter().filter(|k| k.kind == BoxKind::Column) {
                    has = true;
                    let cols = grid.described..grid.described + k.span.0 as usize;
                    grid.described = cols.end;
                    grid.cols.push(Col { b: k, cols, group: false });
                }
                if !has {
                    grid.described += c.span.0 as usize;
                }
                grid.cols[at].cols.end = grid.described;
            }
            // The first header group is at the top, and the first footer group is at the bottom. The others are bodies.
            BoxKind::RowGroup if c.style.display == Display::TableHeaderGroup && header.is_none() => header = Some(c),
            BoxKind::RowGroup if c.style.display == Display::TableFooterGroup && footer.is_none() => footer = Some(c),
            BoxKind::RowGroup | BoxKind::Row => bodies.push(c),
            _ => {}
        }
    }

    // The rows that stay busy in each column. A cell that grows downward (`rowspan` 0) keeps its columns busy to the end
    // of the row group.
    let mut busy: Vec<usize> = Vec::new();
    fn add_row<'a>(grid: &mut Grid<'a>, row: &'a LayoutBox, busy: &mut Vec<usize>) {
        let first = grid.cells.len();
        let mut col = 0;
        for c in row.children.iter().filter(|c| c.kind == BoxKind::Cell) {
            while col < busy.len() && busy[col] > 0 {
                col += 1;
            }
            let colspan = c.span.0.max(1) as usize;
            let rowspan = if c.span.1 == 0 { usize::MAX } else { c.span.1 as usize };
            if busy.len() < col + colspan {
                busy.resize(col + colspan, 0);
            }
            for slot in &mut busy[col..col + colspan] {
                // A cell in a row above can have the column too: the two cells overlap.
                *slot = rowspan.max(*slot);
            }
            grid.cells.push(Cell { b: c, row: grid.rows.len(), col, colspan, rowspan, border: None });
            col += colspan;
        }
        grid.ncols = grid.ncols.max(busy.len());
        for slot in busy.iter_mut() {
            *slot = slot.saturating_sub(1);
        }
        grid.rows.push(Row { b: row, cells: first..grid.cells.len() });
    }
    // HTML, "ending a row group": a cell does not span rows of the next row group.
    fn end_group<'a>(grid: &mut Grid<'a>, b: Option<&'a LayoutBox>, start: usize, body: bool, busy: &mut [usize]) {
        let end = grid.rows.len();
        if b.is_none() && start == end {
            return;
        }
        let first = grid.rows.get(start).map_or(grid.cells.len(), |r| r.cells.start);
        for cell in &mut grid.cells[first..] {
            cell.rowspan = cell.rowspan.min(end - cell.row);
        }
        busy.fill(0);
        grid.groups.push(Group { b, rows: start..end, body });
    }
    let mut start = 0;
    for (c, body) in header.map(|c| (c, false)).into_iter().chain(bodies.into_iter().map(|c| (c, true))).chain(footer.map(|c| (c, false))) {
        if c.kind == BoxKind::Row {
            add_row(&mut grid, c, &mut busy);
            continue;
        }
        end_group(&mut grid, None, start, true, &mut busy);
        start = grid.rows.len();
        for r in c.children.iter().filter(|r| r.kind == BoxKind::Row) {
            add_row(&mut grid, r, &mut busy);
        }
        end_group(&mut grid, Some(c), start, body, &mut busy);
        start = grid.rows.len();
    }
    end_group(&mut grid, None, start, true, &mut busy);
    grid
}

/// A table with the constraints of its columns.
struct Table<'a> {
    grid: Grid<'a>,
    columns: Columns,
    borders: Option<Borders>,
    /// The border of the table (`Sizes::border`).
    border: Edges,
    /// The spacing between two columns and between two rows.
    gap: (f32, f32),
}

fn larger(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    a.zip(b).map(|(a, b)| a.max(b)).or(a).or(b)
}

/// The length of a size, if it is a length, or its percentage as a fraction. A formula with a percentage is `auto`.
fn given(size: &Size) -> (Option<f32>, Option<f32>) {
    match size {
        Size::Lp(lp) if !lp.has_percent() => (Some(lp.px.max(0.0)), None),
        Size::Lp(lp) if lp.as_formula().is_none() && lp.px == 0.0 => (None, Some(lp.percent)),
        _ => (None, None),
    }
}

/// The size of the border box for a size of the style. `extra` is the border and the padding.
fn outer_size(style: &ComputedStyle, v: f32, extra: f32) -> f32 {
    if style.box_sizing == BoxSizing::ContentBox { v + extra } else { v.max(extra) }
}

/// True if the widths of the columns do not read the content of the cells.
fn is_fixed(style: &ComputedStyle) -> bool {
    style.table_layout == TableLayout::Fixed && !matches!(style.width, Size::Auto | Size::MaxContent)
}

/// What a cell asks of its columns.
fn cell_need<'a>(cx: &mut LayoutCx<'a>, cell: &Cell<'a>, fixed_layout: bool) -> Need {
    let style = &cell.b.style;
    let extra = cell.dims(cx, 0.0).bp_h();
    let outer = |v: f32| outer_size(style, v, extra);
    let (width, percent) = given(&style.width);
    let least = given(&style.min_width).0.map(outer);
    let most = given(&style.max_width).0.map(|v| outer(v).max(least.unwrap_or(0.0)));
    let (mut min, content) = if fixed_layout {
        (0.0, 0.0)
    } else {
        let (min, max) = cx.intrinsic(cell.b);
        (min + extra, max + extra)
    };
    if let Some(w) = width.filter(|_| cx.in_quirks() && style.quirk.has_nowrap()) {
        min = min.max(outer(w));
    }
    let mut max = width.map_or(content, outer);
    if let Some(most) = most {
        (min, max) = (min.min(most), max.min(most));
    }
    if let Some(least) = least.filter(|_| !fixed_layout) {
        (min, max) = (min.max(least), max.max(least));
    }
    if fixed_layout && width.is_some() {
        min = max;
    }
    if fixed_layout && percent.is_some() {
        // The percentage gives the width of the content box, and the limits of the width have no effect.
        let extra = if style.box_sizing == BoxSizing::ContentBox && cell.colspan == 1 { extra } else { 0.0 };
        return Need { percent, extra, ..Need::default() };
    }
    Need { min, max: max.max(min), percent, extra: 0.0, fixed: width.is_some() }
}

impl<'a> Table<'a> {
    /// `None`: the table needs more memory than the layout has.
    fn new(cx: &mut LayoutCx<'a>, table: &'a LayoutBox) -> Option<Table<'a>> {
        let style = &table.style;
        let mut grid = build_grid(table);
        let rtl = style.direction == Direction::Rtl;
        let collapse = style.border_collapse == BorderCollapse::Collapse;
        let count = grid.ncols.max(grid.described);
        // The columns stay to the end of this pass of the table.
        let bytes = count * (std::mem::size_of::<Column>() + 32);
        super::meter::add(bytes);
        super::meter::sub(bytes);
        if super::meter::over() {
            return None;
        }
        let fixed_layout = is_fixed(style);
        let mut columns = Columns { list: Vec::with_capacity(count), fixed_layout };
        let mut group_width = None;
        for c in &grid.cols {
            let s = &c.b.style;
            let (width, percent) = given(&s.width);
            if c.group {
                group_width = width.filter(|_| !fixed_layout);
                if grid.cols.iter().any(|k| !k.group && k.cols.start >= c.cols.start && k.cols.end <= c.cols.end) {
                    continue;
                }
            } else if c.cols.is_empty() {
                continue;
            }
            let width = width.or(group_width.filter(|_| !c.group));
            // In a fixed table, the width of a column is a minimum too.
            let min = given(&s.min_width).0.unwrap_or(0.0).max(width.filter(|_| fixed_layout).unwrap_or(0.0));
            let mut column = Column::of(min, width, percent, width.is_some(), s.visibility == Visibility::Collapse);
            column.redundant &= !fixed_layout;
            columns.list.resize(c.cols.end, column);
        }
        if !fixed_layout {
            // No cell starts in the last columns: the table does not have them, if no `col` element gives them a width.
            grid.ncols = grid.cells.iter().map(|c| c.col + 1).max().unwrap_or(0);
            columns.trim(grid.ncols);
        }
        let count = grid.ncols.max(columns.list.len());
        let borders = if collapse { Some(collapsed(&mut grid, count, style, rtl)?) } else { None };
        let border = borders.as_ref().map_or_else(|| style.border_widths(), |b| swap(b.of_table(), rtl));
        let gap = if collapse { (0.0, 0.0) } else { (style.border_spacing[0], style.border_spacing[1]) };

        let mut cells: Vec<Option<Need>> = vec![None; grid.ncols];
        let mut wide = Vec::new();
        for cell in &grid.cells {
            // Only the first row gives the widths of a fixed table.
            if fixed_layout && cell.row > 0 {
                break;
            }
            let need = cell_need(cx, cell, fixed_layout);
            if cell.colspan > 1 {
                wide.push(Wide { col: cell.col, span: cell.colspan, need });
                continue;
            }
            let all = &mut cells[cell.col];
            *all = Some(match all {
                None => need,
                Some(n) => Need {
                    min: n.min.max(need.min),
                    // A cell without a width gives only its minimum to a column with a width.
                    max: match (n.fixed, need.fixed) {
                        (true, false) => n.max.max(need.min),
                        (false, true) => need.max.max(n.min),
                        _ => n.max.max(need.max),
                    },
                    percent: larger(n.percent, need.percent),
                    extra: 0.0,
                    fixed: n.fixed || need.fixed,
                },
            });
        }
        columns.add_cells(&cells, wide, gap.0);
        Some(Table { grid, columns, borders, border, gap })
    }

    /// The spacing around and between the columns.
    fn gaps(&self) -> f32 {
        let count = self.columns.list.iter().filter(|c| !c.redundant).count();
        if count > 0 { self.gap.0 * (count + 1) as f32 } else { 0.0 }
    }
}

fn swap(e: Edges, rtl: bool) -> Edges {
    if rtl { Edges { left: e.right, right: e.left, ..e } } else { e }
}

/// Finds the collapsed borders, and gives each cell its border.
fn collapsed(grid: &mut Grid, cols: usize, style: &ComputedStyle, rtl: bool) -> Option<Borders> {
    let rows = grid.rows.len();
    let mut borders = Borders::new(rows, cols)?;
    for c in &grid.cells {
        let (r, k) = (c.row..c.row + c.rowspan, c.col..c.col + c.colspan);
        if c.rowspan > 1 || c.colspan > 1 {
            borders.join(r.clone(), k.clone());
        }
        borders.add(r, k, &c.b.style, rtl);
    }
    for (i, r) in grid.rows.iter().enumerate() {
        borders.add(i..i + 1, 0..cols, &r.b.style, rtl);
    }
    for g in &grid.groups {
        if let Some(b) = g.b {
            borders.add(g.rows.clone(), 0..cols, &b.style, rtl);
        }
    }
    for group in [false, true] {
        for c in grid.cols.iter().filter(|c| c.group == group) {
            if group {
                borders.add(0..rows, c.cols.clone(), &c.b.style, rtl);
                continue;
            }
            for col in c.cols.clone() {
                borders.add(0..rows, col..col + 1, &c.b.style, rtl);
            }
        }
    }
    borders.add(0..rows, 0..cols, style, rtl);
    for c in &mut grid.cells {
        let border = borders.of_cell(c.row..c.row + c.rowspan, c.col..c.col + c.colspan);
        c.border = Some(swap(border, rtl).add(&c.b.style.bars));
    }
    Some(borders)
}

/// The widths of a table. The layout pass keeps them.
fn sizes<'a>(cx: &mut LayoutCx<'a>, table: &'a LayoutBox) -> Sizes {
    let key = table as *const LayoutBox;
    if let Some(s) = cx.tables.get(&key) {
        return *s;
    }
    let s = match Table::new(cx, table) {
        Some(t) => {
            let (min, max) = t.columns.sums(true);
            let gaps = t.gaps();
            Sizes { border: t.border, min: min + gaps, max: max + gaps, plain: t.columns.sums(false).1 + gaps, caption: t.grid.captions.iter().map(|c| cx.outer_intrinsic(c).0).fold(0.0, f32::max), empty: if gaps > 0.0 { 0.0 } else { 2.0 * t.gap.0 } }
        }
        None => Sizes { border: Edges::default(), min: 0.0, max: 0.0, plain: 0.0, caption: 0.0, empty: 0.0 },
    };
    cx.tables.insert(key, s);
    s
}

/// The widths for the size of the box around the table. In a cell, a flex container, or a grid, the percentages of the
/// columns do not make the table larger.
fn outward<'a>(cx: &mut LayoutCx<'a>, table: &'a LayoutBox) -> Sizes {
    let s = sizes(cx, table);
    let by_percent = matches!(&table.style.width, Size::Lp(lp) if lp.has_percent());
    let fixed = is_fixed(&table.style) && by_percent;
    if !fixed && s.plain != s.max {
        cx.read_context();
    }
    let max = match () {
        _ if fixed => columns::LARGEST,
        _ if cx.in_item => s.plain,
        _ => s.max,
    };
    Sizes { min: s.min + s.empty, max: max + s.empty, plain: s.plain + s.empty, ..s }
}

/// The padding of a table: the collapsing border model has none.
fn used_padding(style: &ComputedStyle, dims: &Dims) -> Edges {
    if style.border_collapse == BorderCollapse::Collapse { Edges::default() } else { dims.padding }
}

/// The min-content and max-content widths of the content box of a table. The content box is the border box of the
/// table without the border and the padding of its style.
pub fn intrinsic<'a>(cx: &mut LayoutCx<'a>, table: &'a LayoutBox) -> (f32, f32) {
    let dims = cx.dims(&table.style, 0.0);
    let s = outward(cx, table);
    let (min, max) = s.outer(s.border.horizontal() + used_padding(&table.style, &dims).horizontal());
    (min - dims.bp_h(), max - dims.bp_h())
}

/// The width of the border box for a size of the style, if the size is not `auto`. `cb_width` is `None` if the caller
/// looks for an intrinsic size. `fit` is the width that the border box can have.
fn width_of(style: &ComputedStyle, size: &Size, s: &Sizes, dims: &Dims, cb_width: Option<f32>, fit: f32) -> Option<f32> {
    let extra = s.border.horizontal() + used_padding(style, dims).horizontal();
    let (min, max) = s.outer(extra);
    match size {
        Size::Lp(lp) if !lp.has_percent() || cb_width.is_some() => Some(outer_size(style, lp.resolve(cb_width.unwrap_or(0.0)).max(0.0), extra)),
        Size::Stretch => cb_width.map(|w| LayoutCx::stretch_width(style, w, dims) + dims.bp_h()),
        Size::MinContent => Some(min),
        // The percentages of the columns do not count here.
        Size::MaxContent => Some((s.plain + extra).max(s.caption).max(min)),
        Size::FitContent => Some(min.max(fit).min(max)),
        Size::FitContentFn(lp) if !lp.has_percent() || cb_width.is_some() => Some(min.max(outer_size(style, lp.resolve(cb_width.unwrap_or(0.0)), extra)).min(max)),
        _ => None,
    }
}

/// The used content-box width of a table (CSS Tables 3, section 3.8.2). It is the width of the border box without the
/// border and the padding of the style. `available` is the width that the margin box can have.
pub(super) fn used_width<'a>(cx: &mut LayoutCx<'a>, table: &'a LayoutBox, cb_width: Option<f32>, cb_height: Option<f32>, available: f32, dims: &Dims) -> f32 {
    let style = &table.style;
    let s = if cb_width.is_none() { outward(cx, table) } else { sizes(cx, table) };
    let (min, max) = s.outer(s.border.horizontal() + used_padding(style, dims).horizontal());
    let fit = available - dims.margin.horizontal();
    let of = |size: &Size| width_of(style, size, &s, dims, cb_width, fit);
    let mut w = match of(&style.width) {
        Some(w) => w,
        None => cx.ratio_width(style, cb_height, dims).map_or(min.max(fit).min(max), |w| w + dims.bp_h()),
    };
    if let Some(most) = of(&style.max_width) {
        w = w.min(most);
    }
    if let Some(least) = of(&style.min_width) {
        w = w.max(least);
    }
    w.max(min) - dims.bp_h()
}

/// The min-content and max-content contributions of a table: the widths of its margin box.
pub(super) fn contributions<'a>(cx: &mut LayoutCx<'a>, table: &'a LayoutBox, dims: &Dims) -> (f32, f32) {
    let extra = dims.bp_h() + dims.margin.horizontal();
    let (min, max) = (used_width(cx, table, None, None, 0.0, dims), used_width(cx, table, None, None, f32::INFINITY, dims));
    (min + extra, max + extra)
}

/// Makes the fragment of a part of a table. `b` is the box of the part.
fn part(b: &LayoutBox, rect: Rect, role: &'static str) -> Fragment {
    Fragment::new_box(
        rect,
        BoxFrag {
            style: b.style.clone(),
            node: b.node,
            border: Edges::default(),
            padding: Edges::default(),
            margin: Edges::default(),
            inset: Edges::default(),
            content: BoxContent::None,
            inline: false,
            first_baseline: None,
            last_baseline: None,
            end_baseline: None,
            flow_end: (0.0, 0.0),
            tracks: None,
            overflow: Rect::default(),
            sticky: Default::default(),
            flow: Default::default(),
            order: b.order,
            slice: None,
            role,
            paint: Default::default(),
        },
    )
}

/// A cell after its layout.
struct Done<'a> {
    frag: Fragment,
    abs: Vec<AbsPending<'a>>,
    /// The border and the padding.
    dims: Dims,
    inner_w: f32,
    given: BoxHeight,
}

impl<'a> Done<'a> {
    fn new(cx: &mut LayoutCx<'a>, cell: &Cell<'a>, cb: Cb, dims: Dims, inner_w: f32, given: BoxHeight) -> Done<'a> {
        let mark = cx.abs.len();
        let frag = cx.layout_box(cell.b, inner_w, cb, given);
        let mut done = Done { frag, abs: cx.abs.drain(mark..).collect(), dims, inner_w, given };
        if cell.border.is_none() {
            return done;
        }
        // The layout of the content used the borders of the style. A half of the collapsed borders is in the cell.
        if let Some(bf) = done.frag.as_box_mut() {
            let (dx, dy) = (dims.border.left - bf.border.left, dims.border.top - bf.border.top);
            bf.border = dims.border;
            bf.content = BoxContent::Bare;
            bf.first_baseline = bf.first_baseline.map(|v| v + dy);
            bf.last_baseline = bf.last_baseline.map(|v| v + dy);
            bf.end_baseline = bf.end_baseline.map(|v| v + dy);
            done.move_content(dx, dy, false);
        }
        done
    }

    /// The second layout, for a cell whose content reads the height. `h` is the height of the border box. `sized`: the
    /// percentages in the content read it, if it is not the height that the content gave.
    fn finish(&mut self, cx: &mut LayoutCx<'a>, cell: &Cell<'a>, cb: Cb, h: f32, sized: bool) {
        let sized = given(&cell.b.style.height).0.is_some() || (sized && (h - self.natural()).abs() > 0.01);
        let h = (h - self.dims.bp_v()).max(0.0);
        // The height is the containing block of the positioned boxes in a positioned cell.
        let holds = || self.frag.children.iter().any(|c| c.as_box().is_some_and(|b| b.style.is_out_of_flow())) && cx.abs_container(cell.b).is_some();
        let height = if multicol::applies(cell.b) {
            return;
        } else if holds() {
            if sized { BoxHeight::Fixed(h) } else { BoxHeight::Loose(h) }
        } else if sized && cx.reads_height(cell.b) {
            BoxHeight::Fixed(h)
        } else {
            return;
        };
        if height != self.given {
            *self = Done::new(cx, cell, cb, self.dims, self.inner_w, height);
        }
    }

    /// Moves the content. `align`: the positioned boxes with a vertical offset stay in their place.
    fn move_content(&mut self, dx: f32, dy: f32, align: bool) {
        for c in &mut self.frag.children {
            let placed = |b: &BoxFrag| b.style.is_out_of_flow() && !(b.style.top.is_auto() && b.style.bottom.is_auto());
            if !align || !c.as_box().is_some_and(placed) {
                (c.rect.x, c.rect.y) = (c.rect.x + dx, c.rect.y + dy);
            }
        }
        for e in &mut self.abs {
            (e.pos.x, e.pos.y) = (e.pos.x + dx, e.pos.y + dy);
        }
    }

    /// The height of the border box that the content needs.
    fn natural(&self) -> f32 {
        self.frag.as_box().map_or(0.0, |b| b.flow_end.1) + self.dims.bp_v()
    }

    /// The baseline of the cell. A cell with content and without a line has the bottom of its content.
    fn baseline(&self) -> Option<f32> {
        let bottom = || (!self.frag.children.is_empty()).then(|| self.natural() - self.dims.border.bottom - self.dims.padding.bottom);
        self.frag.as_box().and_then(|b| b.first_baseline).or_else(bottom)
    }
}

fn on_baseline(style: &ComputedStyle) -> bool {
    !matches!(style.vertical_align, VerticalAlign::Top | VerticalAlign::Middle | VerticalAlign::Bottom)
}

/// The places of the rows and of the row groups.
struct Lines {
    /// The top of each row, relative to its row group, and its height. The height of a collapsed row is less than zero here.
    rows: Vec<(f32, f32)>,
    /// The top of each row group, relative to the content box of the grid, and its height.
    groups: Vec<(f32, f32)>,
    height: f32,
}

impl Lines {
    fn new(rows: &[RowSize], groups: &[Section], gap: f32, empty: bool) -> Lines {
        let mut lines = Lines { rows: Vec::with_capacity(rows.len()), groups: Vec::with_capacity(groups.len()), height: 0.0 };
        let gap = if empty { 0.0 } else { gap };
        let mut y = 0.0;
        for g in groups {
            let list = &rows[g.start..g.end];
            if !list.is_empty() {
                y += gap;
            }
            // A row group without rows has the height of its style.
            let (mut at, mut end) = (0.0, if list.is_empty() { g.height } else { 0.0 });
            for r in list {
                if r.collapsed {
                    lines.rows.push((end, -1.0));
                    continue;
                }
                lines.rows.push((at, r.height));
                end = at + r.height;
                at = end + gap;
            }
            lines.groups.push((y, end));
            y += end;
        }
        lines.height = if groups.is_empty() { 0.0 } else { y + gap };
        lines
    }

    /// The height of a cell from the row `from` to the row before `to`. A cell that starts in a collapsed row has none.
    fn span(&self, from: usize, to: usize) -> f32 {
        if self.rows[from].1 < 0.0 {
            return 0.0;
        }
        self.rows[from..to].iter().rev().find(|r| r.1 >= 0.0).map_or(0.0, |r| (r.0 + r.1 - self.rows[from].0).max(0.0))
    }
}

/// Lays out a table. `content_w` is the content-box width that the caller found (`used_width`). The table can be wider.
pub fn layout<'a>(cx: &mut LayoutCx<'a>, table: &'a LayoutBox, content_w: f32, cb: Cb, height: BoxHeight) -> Fragment {
    let style = &table.style;
    let dims = cx.dims(style, cb.width);
    let s = sizes(cx, table);
    let Some(t) = Table::new(cx, table) else { return cx.make_box(table, GSize::new(content_w, 0.0), &dims, "table") };
    let rtl = style.direction == Direction::Rtl;
    let used = Dims { border: t.border, padding: used_padding(style, &dims), margin: dims.margin };
    let outer_w = (content_w + dims.bp_h()).max(s.outer(used.bp_h()).0);

    // The columns.
    let gaps = t.gaps();
    let inner_w = outer_w - used.bp_h();
    let widths = t.columns.widths((inner_w - gaps).max(0.0));
    let start = if gaps > 0.0 { t.gap.0 } else { 0.0 };
    let places = Places::new(&t.columns.list, &widths, start, t.gap.0, false);
    let ncols = places.at.len();
    let cell_cb = Cb { width: inner_w, height: None };
    // The columns with `visibility: collapse` make the table narrower after the layout of the cells.
    let narrow = t.columns.list.iter().any(|c| c.collapsed).then(|| Places::new(&t.columns.list, &widths, start, t.gap.0, true));
    let outer_w = narrow.as_ref().map_or(outer_w, |n| (outer_w - (places.total - n.total)).max(s.caption));
    let inner_w = outer_w - used.bp_h();

    // The captions at the top.
    let mut children = Vec::new();
    let mut top = 0.0;
    let caption = |cx: &mut LayoutCx<'a>, c: &'a LayoutBox, y: f32, children: &mut Vec<Fragment>| -> f32 {
        let cdims = cx.dims(&c.style, outer_w);
        let cy = y + cdims.margin.top;
        let placed = cx.layout_block_level(c, Cb { width: outer_w, height: None }, &mut FloatCtx::new(), Point::default(), cy, Some(style));
        let end = cy + placed.fragment.rect.height + cdims.margin.bottom;
        children.push(placed.fragment);
        end
    };
    let (below, above): (Vec<&LayoutBox>, Vec<&LayoutBox>) = t.grid.captions.iter().partition(|c| c.style.caption_side == CaptionSide::Bottom);
    for c in above {
        top = caption(cx, c, top, &mut children);
    }
    // The captions at the bottom have no place yet.
    let (above, mark) = (children.len(), cx.abs.len());
    let mut under = 0.0;
    for c in below {
        under = caption(cx, c, under, &mut children);
    }
    let low = (above, mark, cx.abs.len());

    // The height of the grid that the style or the caller gives.
    let extra = if style.box_sizing == BoxSizing::BorderBox { dims.bp_v() } else { used.bp_v() };
    let given_h = match height {
        BoxHeight::Style => cx.definite_height(style, cb.height, &dims).map(|h| cx.clamp_height(style, h, cb.height, &dims) + extra).or_else(|| cx.ratio_height(style, content_w, cb.height, &dims).map(|h| h + dims.bp_v())),
        BoxHeight::Content => cx.ratio_height(style, content_w, None, &dims).map(|h| h + dims.bp_v()),
        _ => height.value().map(|h| h + dims.bp_v() - top - under),
    };
    // The percentages in a cell read its height if the table has a height, also if that height is not definite. A height from
    // a flex container or from a grid has no such effect.
    let sized = !style.height.is_auto();

    // The first layout of the cells gives the heights of the rows.
    let quirks = cx.in_quirks();
    let mut done: Vec<Done<'a>> = Vec::with_capacity(t.grid.cells.len());
    let mut rows: Vec<RowSize> = Vec::with_capacity(t.grid.rows.len());
    let mut tall = Vec::new();
    for (ri, row) in t.grid.rows.iter().enumerate() {
        let mut size = RowSize::default();
        let mut line = Baseline::default();
        for cell in &t.grid.cells[row.cells.clone()] {
            let cs = &cell.b.style;
            let cdims = cell.dims(cx, cell_cb.width);
            let (_, outer) = places.span(cell.cols(ncols));
            let (length, percent) = given(&cs.height);
            // In quirks mode, the height of a cell has its padding and its border.
            let own = length.map(|h| if quirks { h.max(cdims.bp_v()) } else { outer_size(cs, h, cdims.bp_v()) });
            // The content gives the height, and the limits of the height have no effect on a cell.
            let first = if multicol::applies(cell.b) { BoxHeight::Content } else { BoxHeight::Measure(own.map_or(0.0, |h| (h - cdims.bp_v()).max(0.0)), sized || own.is_some()) };
            let d = Done::new(cx, cell, cell_cb, cdims, (outer - cdims.bp_h()).max(0.0), first);
            let need = d.natural().max(own.unwrap_or(0.0));
            let spans = cell.rowspan > 1;
            line.add(d.baseline().filter(|_| on_baseline(cs)), d.natural(), spans, cdims.border.bottom + cdims.padding.bottom);
            if spans {
                size.starts_span = true;
                tall.push(Tall { row: ri, span: cell.rowspan, height: need });
            } else {
                size.height = size.height.max(need);
                size.percent = larger(size.percent, percent);
                size.fixed |= own.is_some();
            }
            done.push(d);
        }
        let (length, percent) = given(&row.b.style.height);
        size.height = size.height.max(length.unwrap_or(0.0)).max(line.height());
        size.percent = larger(size.percent, percent);
        size.fixed |= length.is_some();
        size.collapsed = row.b.style.visibility == Visibility::Collapse;
        rows.push(size);
    }
    let gap = t.gap.1;
    let sum = |rows: &[RowSize]| rows.iter().map(|r| r.height).sum::<f32>() + gap * rows.len().saturating_sub(1) as f32;
    let mut sections: Vec<Section> = Vec::with_capacity(t.grid.groups.len());
    for g in &t.grid.groups {
        // The percentages of the rows of a row group have a sum of at most 100 %.
        let mut total = 0.0;
        for p in rows[g.rows.clone()].iter_mut().filter_map(|r| r.percent.as_mut()) {
            *p = p.min(1.0 - total);
            total += *p;
        }
        let of_group = |cell: &&Tall| g.rows.contains(&cell.row);
        let tall: Vec<Tall> = tall.iter().filter(of_group).map(|c| Tall { row: c.row - g.rows.start, ..*c }).collect();
        // The size of a row group in relation to the others does not have the rows that a tall cell makes higher.
        let before = sum(&rows[g.rows.clone()]);
        rows::fit_tall(&mut rows[g.rows.clone()], tall, gap);
        let (length, percent) = g.b.map_or((None, None), |b| given(&b.style.height));
        if let Some(h) = length {
            rows::grow_rows(&mut rows[g.rows.clone()], h, false, gap, Some(h));
        }
        let height = before.max(length.unwrap_or(0.0));
        sections.push(Section { start: g.rows.start, end: g.rows.end, height, percent, fixed: length.is_some(), body: g.body });
    }
    // A table with a height gives the rest of it to its rows.
    let natural = Lines::new(&rows, &sections, gap, ncols == 0).height + used.bp_v();
    let wanted = match (height, given_h) {
        (BoxHeight::Style, None) => {
            let content = (natural - extra).max(0.0);
            let h = cx.clamp_height(style, content, cb.height, &dims);
            if h > content { h + extra } else { natural }
        }
        (_, h) => h.unwrap_or(natural),
    };
    let grows = wanted > natural + rows.iter().filter(|r| r.collapsed).map(|r| r.height + gap).sum::<f32>();
    if height.value().is_some() || given_h.is_some() || wanted > natural {
        let spaces = gap * (sections.len() + 1) as f32;
        rows::grow_sections(&mut sections, &mut rows, wanted - used.bp_v() - spaces, gap);
    }
    let lines = Lines::new(&rows, &sections, gap, ncols == 0);
    let hides = rows.iter().any(|r| r.collapsed);
    // The rows that do not show take their height from a table with a height, but each row group keeps its spacing.
    let grid_h = if grows && hides {
        let rows = if ncols == 0 { gap * rows.iter().filter(|r| !r.collapsed).count().saturating_sub(1) as f32 } else { 0.0 };
        used.bp_v() + rows + lines.groups.iter().map(|g| g.1).sum::<f32>() + gap * (lines.groups.len() + 1) as f32
    } else {
        (lines.height + used.bp_v()).max(if hides { 0.0 } else { wanted })
    };

    let places = narrow.as_ref().unwrap_or(&places);
    // The place of a box in the content box of the grid.
    let x_of = |x: f32, w: f32| if rtl { inner_w - x - w } else { x };

    // The fragments. The positions in a row are relative to the row, and the ones of a row to its row group.
    let (ox, oy) = (used.content_x(), top + used.content_y());
    let group_w = (inner_w - 2.0 * start).max(0.0);
    // The columns are as high as the row groups. A row group without a height does not count.
    let shown = || lines.groups.iter().filter(|g| g.1 > 0.0);
    let bounds = (shown().next().map_or(0.0, |g| g.0), shown().next_back().map_or(0.0, |g| g.0 + g.1));
    let last_col = t.columns.list.iter().rposition(|c| !c.redundant).map_or(0, |i| i + 1);
    let mut group: (Range<usize>, Rect) = (0..0, Rect::default());
    for c in &t.grid.cols {
        // A column that the table does not have is at the start of its group, or at the start of the table.
        let mut rect = if !c.group && c.cols.start < group.0.end { Rect { width: 0.0, height: 0.0, ..group.1 } } else { Rect::default() };
        if c.cols.start < last_col && !c.cols.is_empty() {
            let (first, last) = (places.at[c.cols.start], places.at[c.cols.end.min(last_col) - 1]);
            let w = last.0 + last.1 - first.0;
            rect.x = ox + x_of(first.0, w);
            if w > 0.01 {
                let h = bounds.1 - bounds.0;
                rect = Rect::new(rect.x, if h > 0.0 { oy + bounds.0 } else { 0.0 }, w, h);
            }
        }
        if c.group {
            group = (c.cols.clone(), rect);
        }
        children.push(part(c.b, rect, if c.group { "column-group" } else { "column" }));
    }
    let cb_grid = Cb { width: inner_w, height: None };
    let (mut first_baseline, mut end_baseline) = (None, None);
    let mut done = done.into_iter();
    for (gi, g) in t.grid.groups.iter().enumerate() {
        let (gy, gh) = lines.groups[gi];
        let group_mark = cx.abs.len();
        let group_rect = Rect::new(ox + start, oy + gy, group_w, gh);
        let mut group = g.b.map(|b| part(b, group_rect, "row-group"));
        for ri in g.rows.clone() {
            let row = &t.grid.rows[ri];
            let (ry, rh) = (lines.rows[ri].0, lines.rows[ri].1.max(0.0));
            let row_mark = cx.abs.len();
            let mut rf = part(row.b, Rect::new(0.0, ry, group_w, rh), "row");
            let cells = &t.grid.cells[row.cells.clone()];
            let mut list: Vec<Done> = done.by_ref().take(cells.len()).collect();
            let mut line = Baseline::default();
            for (cell, d) in cells.iter().zip(&mut list) {
                if narrow.is_some() {
                    let w = (places.span(cell.cols(ncols)).1 - d.dims.bp_h()).max(0.0);
                    if w != d.inner_w {
                        *d = Done::new(cx, cell, cell_cb, d.dims, w, d.given);
                    }
                }
                if !rows[ri].collapsed || given(&cell.b.style.height).0.is_some() {
                    d.finish(cx, cell, cell_cb, lines.span(ri, ri + cell.rowspan), sized);
                }
                line.add(d.baseline().filter(|_| on_baseline(&cell.b.style)), d.natural(), cell.rowspan > 1, d.dims.border.bottom + d.dims.padding.bottom);
            }
            for (cell, mut d) in cells.iter().zip(list) {
                let cs = &cell.b.style;
                let h = lines.span(ri, ri + cell.rowspan);
                let shift = match cs.vertical_align {
                    VerticalAlign::Top => 0.0,
                    VerticalAlign::Middle => (h - d.natural()) / 2.0,
                    VerticalAlign::Bottom => h - d.natural(),
                    _ => d.baseline().zip(line.line()).map_or(0.0, |(own, line)| line - own),
                }
                .max(0.0);
                d.move_content(0.0, shift, true);
                let (x, w) = places.span(cell.cols(ncols));
                let mut f = d.frag;
                (f.rect.width, f.rect.height) = (w, h);
                if let Some(bf) = f.as_box_mut() {
                    bf.first_baseline = bf.first_baseline.map(|v| v + shift);
                    bf.last_baseline = bf.last_baseline.map(|v| v + shift);
                    bf.end_baseline = bf.end_baseline.map(|v| v + shift);
                }
                let (dx, dy) = cx.relative(&mut f, cs, cb_grid, rtl);
                (f.rect.x, f.rect.y) = (x_of(x, w) - start + dx, dy);
                for mut e in d.abs {
                    (e.pos.x, e.pos.y) = (e.pos.x + f.rect.x, e.pos.y + f.rect.y);
                    cx.abs.push(e);
                }
                rf.children.push(f);
            }
            let baseline = oy + gy + ry + line.of_row(rh);
            first_baseline = first_baseline.or(Some(baseline));
            end_baseline = Some(baseline);
            finish_part(cx, row.b, &mut rf, row_mark, cb_grid, rtl);
            match &mut group {
                Some(group) => group.children.push(rf),
                None => {
                    (rf.rect.x, rf.rect.y) = (rf.rect.x + group_rect.x, rf.rect.y + group_rect.y);
                    cx.shift_abs(row_mark, group_rect.x, group_rect.y);
                    children.push(rf);
                }
            }
        }
        if let (Some(mut group), Some(b)) = (group, g.b) {
            finish_part(cx, b, &mut group, group_mark, cb_grid, rtl);
            children.push(group);
        }
    }
    for f in &mut children[low.0..t.grid.captions.len()] {
        f.rect.y += top + grid_h;
    }
    for e in &mut cx.abs[low.1..low.2] {
        e.pos.y += top + grid_h;
    }

    let mut frag = cx.make_box(table, GSize::new(0.0, 0.0), &dims, "table");
    (frag.rect.width, frag.rect.height) = (outer_w, top + grid_h + under);
    frag.children = children;
    let grid = Rect::new(0.0, top, outer_w, grid_h);
    let table_box = (!t.grid.captions.is_empty() || t.borders.is_some()).then(|| TableBox { grid, lines: t.borders.as_ref().map(|b| table_lines(b, places, &lines, &t.grid, &x_of, (ox, oy))) });
    if let Some(bf) = frag.as_box_mut() {
        // The captions are in the padding box too (`TableBox::grid`): it is the containing block of the positioned boxes.
        bf.border = used.border;
        bf.padding = used.padding;
        bf.first_baseline = first_baseline;
        bf.last_baseline = first_baseline;
        bf.end_baseline = end_baseline;
    }
    if let Some(b) = table_box {
        frag.set_table(b);
    }
    frag
}

/// Places a row or a row group in its parent: the positioned boxes that it contains, and its offset. `mark` is the start
/// of the positioned boxes in it.
fn finish_part<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, frag: &mut Fragment, mark: usize, cb: Cb, rtl: bool) {
    if let Some(fixed) = cx.abs_container(b) {
        let rect = Rect::new(0.0, 0.0, frag.rect.width, frag.rect.height);
        cx.resolve_abs(mark, frag, rect, fixed);
    }
    let (dx, dy) = cx.relative(frag, &b.style, cb, rtl);
    (frag.rect.x, frag.rect.y) = (frag.rect.x + dx, frag.rect.y + dy);
    cx.shift_abs(mark, frag.rect.x, frag.rect.y);
}

/// The collapsed borders for the paint. `at` is the place of the content box of the grid, and `x_of` gives the place of a
/// box in it.
fn table_lines(borders: &Borders, places: &Places, lines: &Lines, grid: &Grid, x_of: &dyn Fn(f32, f32) -> f32, at: (f32, f32)) -> Vec<Line> {
    let mut xs: Vec<f32> = places.at.iter().map(|p| at.0 + x_of(p.0, 0.0)).collect();
    xs.push(at.0 + x_of(places.total, 0.0));
    let mut ys = Vec::with_capacity(grid.rows.len() + 1);
    for (g, (y, _)) in grid.groups.iter().zip(&lines.groups) {
        ys.extend(lines.rows[g.rows.clone()].iter().map(|r| at.1 + y + r.0));
    }
    ys.push(at.1 + lines.height);
    borders.lines(&xs, &ys)
}
