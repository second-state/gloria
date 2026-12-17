//! Table layout (CSS 2.2 section 17): the grid, the column widths (automatic and fixed), and the row heights.

use super::fragment::{BoxContent, BoxFrag, Fragment};
use super::tree::{BoxKind, LayoutBox};
use super::{AbsPending, BoxHeight, Cb, LayoutCx};
use crate::geom::{Edges, Rect, Size as GSize};
use crate::style::*;
use std::rc::Rc;

struct Cell<'a> {
    b: &'a LayoutBox,
    col: usize,
    colspan: usize,
    rowspan: usize,
}

struct Row<'a> {
    b: &'a LayoutBox,
    /// The index of the row group in `Grid::groups`, or `None` for a row that is a child of the table.
    group: Option<usize>,
    cells: Vec<Cell<'a>>,
}

struct Grid<'a> {
    rows: Vec<Row<'a>>,
    groups: Vec<&'a LayoutBox>,
    captions: Vec<&'a LayoutBox>,
    /// The `width` of each column from the `col` elements.
    col_styles: Vec<&'a Size>,
    ncols: usize,
}

fn build_grid(table: &LayoutBox) -> Grid<'_> {
    let mut grid = Grid { rows: Vec::new(), groups: Vec::new(), captions: Vec::new(), col_styles: Vec::new(), ncols: 0 };
    // The header groups come first and the footer groups come last.
    let mut ordered: Vec<&LayoutBox> = Vec::new();
    let mut footers: Vec<&LayoutBox> = Vec::new();
    let mut headers = 0;
    for c in &table.children {
        match c.kind {
            BoxKind::Caption => grid.captions.push(c),
            BoxKind::Column => {
                for _ in 0..c.span.0 {
                    grid.col_styles.push(&c.style.width);
                }
            }
            BoxKind::ColumnGroup => {
                if c.children.iter().any(|k| k.kind == BoxKind::Column) {
                    for k in c.children.iter().filter(|k| k.kind == BoxKind::Column) {
                        for _ in 0..k.span.0 {
                            grid.col_styles.push(&k.style.width);
                        }
                    }
                } else {
                    for _ in 0..c.span.0 {
                        grid.col_styles.push(&c.style.width);
                    }
                }
            }
            BoxKind::RowGroup if c.style.display == Display::TableHeaderGroup => {
                ordered.insert(headers, c);
                headers += 1;
            }
            BoxKind::RowGroup if c.style.display == Display::TableFooterGroup => footers.push(c),
            BoxKind::RowGroup | BoxKind::Row => ordered.push(c),
            _ => {}
        }
    }
    ordered.extend(footers);

    // The cells that span rows keep their columns busy in the rows below: the rows left for each column. A cell
    // that grows downward (`rowspan` 0) keeps its columns busy to the end of the row group.
    let mut busy: Vec<usize> = Vec::new();
    fn row_cells<'a>(row: &'a LayoutBox, busy: &mut Vec<usize>, ncols: &mut usize) -> Vec<Cell<'a>> {
        let mut cells = Vec::new();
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
                *slot = rowspan;
            }
            cells.push(Cell { b: c, col, colspan, rowspan });
            col += colspan;
        }
        *ncols = (*ncols).max(busy.len());
        for slot in busy.iter_mut() {
            *slot = slot.saturating_sub(1);
        }
        cells
    }
    // HTML, "ending a row group": a cell does not span rows of the next row group. The rows that are children
    // of the table make one row group with the rows next to them.
    fn end_group(rows: &mut [Row], start: usize, busy: &mut [usize]) {
        let n = rows.len();
        for (i, row) in rows.iter_mut().enumerate().skip(start) {
            for cell in &mut row.cells {
                cell.rowspan = cell.rowspan.min(n - i);
            }
        }
        busy.iter_mut().for_each(|s| *s = 0);
    }

    let mut start = 0;
    for c in ordered {
        match c.kind {
            BoxKind::Row => {
                let cells = row_cells(c, &mut busy, &mut grid.ncols);
                grid.rows.push(Row { b: c, group: None, cells });
            }
            _ => {
                end_group(&mut grid.rows, start, &mut busy);
                start = grid.rows.len();
                let g = grid.groups.len();
                grid.groups.push(c);
                for r in c.children.iter().filter(|r| r.kind == BoxKind::Row) {
                    let cells = row_cells(r, &mut busy, &mut grid.ncols);
                    grid.rows.push(Row { b: r, group: Some(g), cells });
                }
                end_group(&mut grid.rows, start, &mut busy);
                start = grid.rows.len();
            }
        }
    }
    end_group(&mut grid.rows, start, &mut busy);
    grid.ncols = grid.ncols.max(grid.col_styles.len());
    grid
}

/// The spacing between cells and at the edges of the table: (between columns, at the left and right edge,
/// between rows, at the top and bottom edge).
fn spacing(table: &LayoutBox, grid: &Grid) -> (f32, f32, f32, f32) {
    let style = &table.style;
    if style.border_collapse == BorderCollapse::Separate {
        let [h, v] = style.border_spacing;
        return (h, h, v, v);
    }
    // The collapsed model is an approximation: two borders that touch are drawn on top of each other.
    let first = grid.rows.iter().flat_map(|r| r.cells.first()).next();
    let (bh, bv) = match first {
        Some(c) => {
            let b = c.b.style.border_widths();
            (b.left.max(b.right), b.top.max(b.bottom))
        }
        None => (0.0, 0.0),
    };
    let tb = style.border_widths();
    (-bh, -bh.min(tb.left), -bv, -bv.min(tb.top))
}

struct Columns {
    min: Vec<f32>,
    max: Vec<f32>,
    /// The percentage width of a column, as a fraction.
    percent: Vec<Option<f32>>,
    /// True if a cell or a `col` gives the column a width in pixels.
    fixed: Vec<bool>,
}

fn measure_columns<'a>(cx: &mut LayoutCx<'a>, grid: &Grid<'a>, h_spacing: f32) -> Columns {
    let n = grid.ncols;
    let mut cols = Columns { min: vec![0.0; n], max: vec![0.0; n], percent: vec![None; n], fixed: vec![false; n] };
    for (i, w) in grid.col_styles.iter().enumerate() {
        if let Size::Lp(lp) = w {
            if lp.has_percent() {
                // A column with a formula of the width is an `auto` column.
                cols.percent[i] = lp.as_formula().is_none().then_some(lp.percent);
            } else {
                cols.min[i] = lp.px;
                cols.max[i] = lp.px;
                cols.fixed[i] = true;
            }
        }
    }
    for row in &grid.rows {
        for cell in row.cells.iter().filter(|c| c.colspan == 1) {
            let (min, max) = cx.outer_intrinsic(cell.b);
            cols.min[cell.col] = cols.min[cell.col].max(min);
            cols.max[cell.col] = cols.max[cell.col].max(max);
            if let Size::Lp(lp) = &cell.b.style.width {
                if lp.has_percent() {
                    if lp.as_formula().is_none() {
                        cols.percent[cell.col] = Some(cols.percent[cell.col].unwrap_or(0.0).max(lp.percent));
                    }
                } else {
                    cols.fixed[cell.col] = true;
                }
            }
        }
    }
    // A cell that spans columns makes them wider if it needs more than they have.
    for row in &grid.rows {
        for cell in row.cells.iter().filter(|c| c.colspan > 1) {
            let (min, max) = cx.outer_intrinsic(cell.b);
            let range = cell.col..(cell.col + cell.colspan).min(n);
            let gaps = h_spacing * (range.len().saturating_sub(1)) as f32;
            for (values, need) in [(&mut cols.min, min), (&mut cols.max, max)] {
                let have: f32 = values[range.clone()].iter().sum::<f32>() + gaps;
                if need > have {
                    let extra = need - have;
                    let total: f32 = values[range.clone()].iter().sum();
                    let count = range.len() as f32;
                    for v in &mut values[range.clone()] {
                        *v += if total > 0.0 { extra * *v / total } else { extra / count };
                    }
                }
            }
        }
    }
    for i in 0..n {
        cols.max[i] = cols.max[i].max(cols.min[i]);
    }
    cols
}

/// The min-content and max-content widths of the content box of a table.
pub fn intrinsic<'a>(cx: &mut LayoutCx<'a>, table: &'a LayoutBox) -> (f32, f32) {
    let grid = build_grid(table);
    let (sh, se, _, _) = spacing(table, &grid);
    let cols = measure_columns(cx, &grid, sh);
    let gaps = if grid.ncols > 0 { sh * (grid.ncols - 1) as f32 + 2.0 * se } else { 0.0 };
    let mut min = cols.min.iter().sum::<f32>() + gaps;
    let mut max = cols.max.iter().sum::<f32>() + gaps;
    for c in &grid.captions {
        let (cmin, _) = cx.outer_intrinsic(c);
        min = min.max(cmin);
        max = max.max(cmin);
    }
    (min.max(0.0), max.max(0.0))
}

/// Gives the width `available` to the columns.
fn distribute(cols: &Columns, available: f32) -> Vec<f32> {
    let n = cols.min.len();
    let mut widths = cols.min.clone();
    if n == 0 {
        return widths;
    }
    // The columns with a percentage get their part first.
    let mut rest = available;
    let mut flexible: Vec<usize> = Vec::new();
    #[allow(clippy::needless_range_loop)] // The index reads three lists.
    for i in 0..n {
        match cols.percent[i] {
            Some(p) => {
                widths[i] = (p * available).max(cols.min[i]);
                rest -= widths[i];
            }
            None => flexible.push(i),
        }
    }
    if flexible.is_empty() {
        // Only percentage columns: they share what is left in proportion.
        if rest > 0.0 {
            let total: f32 = widths.iter().sum();
            for w in &mut widths {
                *w += if total > 0.0 { rest * *w / total } else { rest / n as f32 };
            }
        }
        return widths;
    }
    let sum_min: f32 = flexible.iter().map(|i| cols.min[*i]).sum();
    let sum_max: f32 = flexible.iter().map(|i| cols.max[*i]).sum();
    if rest <= sum_min {
        return widths;
    }
    if rest < sum_max {
        let f = (rest - sum_min) / (sum_max - sum_min);
        for i in flexible {
            widths[i] = cols.min[i] + (cols.max[i] - cols.min[i]) * f;
        }
        return widths;
    }
    // More room than the content needs: the columns without a fixed width share the extra room.
    let extra = rest - sum_max;
    let growable: Vec<usize> = if flexible.iter().any(|i| !cols.fixed[*i]) {
        flexible.iter().copied().filter(|i| !cols.fixed[*i]).collect()
    } else {
        flexible.clone()
    };
    let grow_total: f32 = growable.iter().map(|i| cols.max[*i]).sum();
    for i in &flexible {
        widths[*i] = cols.max[*i];
    }
    for i in &growable {
        widths[*i] += if grow_total > 0.0 { extra * cols.max[*i] / grow_total } else { extra / growable.len() as f32 };
    }
    widths
}

/// The column widths of `table-layout: fixed`: from the `col` elements and the cells of the first row.
fn fixed_widths(grid: &Grid, available: f32, h_spacing: f32) -> Vec<f32> {
    let n = grid.ncols;
    let mut widths: Vec<Option<f32>> = vec![None; n];
    for (i, w) in grid.col_styles.iter().enumerate() {
        if let Size::Lp(lp) = w {
            widths[i] = Some(lp.resolve(available).max(0.0));
        }
    }
    if let Some(row) = grid.rows.first() {
        for cell in &row.cells {
            if let Size::Lp(lp) = &cell.b.style.width {
                let dims_extra = if cell.b.style.box_sizing == BoxSizing::ContentBox {
                    cell.b.style.border_widths().horizontal() + cell.b.style.padding(available).horizontal()
                } else {
                    0.0
                };
                let total = lp.resolve(available) + dims_extra - h_spacing * (cell.colspan - 1) as f32;
                let each = (total / cell.colspan as f32).max(0.0);
                for slot in widths.iter_mut().skip(cell.col).take(cell.colspan) {
                    if slot.is_none() {
                        *slot = Some(each);
                    }
                }
            }
        }
    }
    let used: f32 = widths.iter().flatten().sum();
    let unset = widths.iter().filter(|w| w.is_none()).count();
    let each = if unset > 0 { ((available - used) / unset as f32).max(0.0) } else { 0.0 };
    let mut out: Vec<f32> = widths.iter().map(|w| w.unwrap_or(each)).collect();
    if unset == 0 && used < available && used > 0.0 {
        for w in &mut out {
            *w *= available / used;
        }
    }
    out
}

/// Makes the fragment of a part of a table. `b` is the box of the part.
fn part(b: &LayoutBox, style: &Rc<ComputedStyle>, node: Option<crate::dom::NodeId>, rect: Rect, role: &'static str) -> Fragment {
    Fragment::new_box(
        rect,
        BoxFrag {
            style: style.clone(),
            node,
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
        },
    )
}

/// Lays out a table. `content_w` is the content-box width that the caller found. The table can be wider.
pub fn layout<'a>(cx: &mut LayoutCx<'a>, table: &'a LayoutBox, content_w: f32, cb: Cb) -> Fragment {
    let style = &table.style;
    let dims = cx.dims(style, cb.width);
    let grid = build_grid(table);
    let n = grid.ncols;
    let (sh, se, sv, sve) = spacing(table, &grid);
    let gaps = if n > 0 { sh * (n - 1) as f32 + 2.0 * se } else { 0.0 };

    // The column widths.
    let fixed = style.table_layout == TableLayout::Fixed && !style.width.is_auto();
    let widths = if fixed {
        fixed_widths(&grid, (content_w - gaps).max(0.0), sh)
    } else {
        let cols = measure_columns(cx, &grid, sh);
        distribute(&cols, (content_w - gaps).max(0.0))
    };
    let grid_w = (widths.iter().sum::<f32>() + gaps).max(if n == 0 { content_w } else { 0.0 });
    let content_w = content_w.max(grid_w);
    let mut col_x = Vec::with_capacity(n);
    let mut x = se;
    for w in &widths {
        col_x.push(x);
        x += w + sh;
    }

    // The cells: each one is laid out at the width of its columns.
    struct Done<'a> {
        row: usize,
        cell: usize,
        frag: Fragment,
        abs: Vec<AbsPending<'a>>,
        /// The content-box width, and the height that the cell needs.
        size: GSize,
        /// The height that the layout of the cell got.
        height: BoxHeight,
    }
    let cell_cb = Cb { width: content_w, height: None };
    let mut done: Vec<Done<'a>> = Vec::new();
    let mut row_h = vec![0.0f32; grid.rows.len()];
    for (ri, row) in grid.rows.iter().enumerate() {
        if let Some(h) = row.b.style.height.resolve(None) {
            row_h[ri] = row_h[ri].max(h);
        }
        for (ci, cell) in row.cells.iter().enumerate() {
            let span_end = (cell.col + cell.colspan).min(n);
            let outer: f32 = widths[cell.col..span_end].iter().sum::<f32>() + sh * (span_end - cell.col - 1) as f32;
            let cdims = cx.dims(&cell.b.style, content_w);
            let mark = cx.abs.len();
            let inner = (outer - cdims.bp_h()).max(0.0);
            let spec = cell.b.style.height.resolve(None);
            // In quirks mode, the height of a cell has its padding and its border, and it is a minimum.
            let forced = spec.filter(|_| cx.in_quirks()).map(|h| (h - cdims.bp_v()).max(0.0));
            let frag = cx.layout_box(cell.b, inner, cell_cb, forced);
            let abs = cx.abs.drain(mark..).collect();
            let mut h = frag.rect.height;
            if cx.in_quirks() {
                h = h.max(cx.cells.get(&super::cell_key(cell.b, inner, forced.into())).copied().unwrap_or(0.0));
            } else if let Some(spec) = spec {
                let spec = if cell.b.style.box_sizing == BoxSizing::ContentBox { spec + cdims.bp_v() } else { spec };
                h = h.max(spec);
            }
            if cell.rowspan == 1 {
                row_h[ri] = row_h[ri].max(h);
            }
            done.push(Done { row: ri, cell: ci, frag, abs, size: GSize::new(inner, h), height: forced.into() });
        }
    }
    // A cell that spans rows makes its last row higher if it needs more.
    for d in &done {
        let cell = &grid.rows[d.row].cells[d.cell];
        if cell.rowspan > 1 {
            let last = d.row + cell.rowspan - 1;
            let have: f32 = row_h[d.row..=last].iter().sum::<f32>() + sv * (cell.rowspan - 1) as f32;
            let need = if cx.in_quirks() { d.size.height } else { d.frag.rect.height };
            if need > have {
                row_h[last] += need - have;
            }
        }
    }
    // A table with a height gives the extra height to its rows.
    let v_gaps = if grid.rows.is_empty() { 0.0 } else { sv * (grid.rows.len() - 1) as f32 + 2.0 * sve };
    let rows_total: f32 = row_h.iter().sum::<f32>() + v_gaps;
    let wanted = cx.definite_height(style, cb.height, &dims).unwrap_or(0.0);
    let wanted = cx.clamp_height(style, wanted.max(rows_total), cb.height, &dims);
    if wanted > rows_total && !row_h.is_empty() {
        let add = (wanted - rows_total) / row_h.len() as f32;
        for h in &mut row_h {
            *h += add;
        }
    }
    let mut row_y = Vec::with_capacity(row_h.len());
    let mut y = sve;
    for h in &row_h {
        row_y.push(y);
        y += h + sv;
    }
    let grid_h = if row_h.is_empty() { wanted } else { y - sv + sve };

    // The fragments: table, row groups, rows, cells.
    let mut frag = cx.make_box(table, GSize::new(content_w, grid_h), &dims, "table");
    let (ox, oy) = (dims.content_x(), dims.content_y());
    let row_x = se.max(0.0);
    let row_w = (content_w - 2.0 * se.max(0.0)).max(0.0);
    let mut row_frags: Vec<Fragment> = grid
        .rows
        .iter()
        .enumerate()
        .map(|(ri, row)| part(row.b, &row.b.style, row.b.node, Rect::new(ox + row_x, oy + row_y[ri], row_w, row_h[ri]), "row"))
        .collect();
    let mut first_baseline = None;
    let mut end_baseline = None;
    for d in done {
        let cell = &grid.rows[d.row].cells[d.cell];
        let last = d.row + cell.rowspan - 1;
        let height = row_y[last] + row_h[last] - row_y[d.row];
        let (mut f, mut abs, mut given) = (d.frag, d.abs, d.height);
        // In quirks mode, the percentages in a cell read its used height if the table, the row, or the cell has a height.
        let sized = || [&style.height, &grid.rows[d.row].b.style.height, &cell.b.style.height].iter().any(|h| !h.is_auto());
        if cx.in_quirks() && sized() && (height - f.rect.height).abs() > 0.01 && cx.reads_height(cell.b) {
            let mark = cx.abs.len();
            given = BoxHeight::Fixed((height - cx.dims(&cell.b.style, content_w).bp_v()).max(0.0));
            f = cx.layout_box(cell.b, d.size.width, cell_cb, given);
            abs = cx.abs.drain(mark..).collect();
        }
        // The height of the content of the cell: a cell with a `height` is higher than its content.
        let content_bottom = f.children.iter().map(|c| c.rect.bottom()).fold(0.0, f32::max);
        let natural = match f.as_box() {
            Some(bf) if !f.children.is_empty() => content_bottom + bf.border.bottom + bf.padding.bottom,
            _ => f.rect.height,
        };
        let natural = match cx.cells.get(&super::cell_key(cell.b, d.size.width, given)) {
            Some(h) if cx.in_quirks() => *h,
            _ => natural,
        };
        // The content of the cell moves down for `vertical-align: middle` and `bottom`.
        let shift = match cell.b.style.vertical_align {
            VerticalAlign::Middle => (height - natural) / 2.0,
            VerticalAlign::Bottom => height - natural,
            _ => 0.0,
        }
        .max(0.0);
        f.rect.height = height;
        for c in &mut f.children {
            c.rect.y += shift;
        }
        if let Some(bf) = f.as_box_mut() {
            bf.first_baseline = bf.first_baseline.map(|v| v + shift);
            bf.last_baseline = bf.last_baseline.map(|v| v + shift);
        }
        let (rx, ry) = cx.relative(&mut f, &cell.b.style, cell_cb, style.direction == Direction::Rtl);
        // The position is relative to the row fragment.
        // The first column of a table from right to left is at the right (CSS 2.2 section 17.5).
        let x = if style.direction == Direction::Rtl { grid_w - col_x[cell.col] - f.rect.width } else { col_x[cell.col] };
        f.rect.x = x - row_x + rx;
        f.rect.y = ry;
        let row_rect = row_frags[d.row].rect;
        if first_baseline.is_none() {
            first_baseline = f.as_box().and_then(|bf| bf.first_baseline).map(|v| v + row_rect.y);
        }
        // The baseline of the last row is the one that its cells share: the first one of a cell.
        if d.row + 1 == grid.rows.len() && end_baseline.is_none() {
            end_baseline = f.as_box().and_then(|bf| bf.first_baseline).map(|v| v + row_rect.y);
        }
        for mut e in abs {
            e.pos.x += f.rect.x + row_rect.x;
            e.pos.y += f.rect.y + row_rect.y + shift;
            cx.abs.push(e);
        }
        row_frags[d.row].children.push(f);
    }
    // The rows go into the fragments of their row groups.
    let mut group_frags: Vec<Option<Fragment>> = grid.groups.iter().map(|_| None).collect();
    for (ri, rf) in row_frags.into_iter().enumerate() {
        match grid.rows[ri].group {
            None => frag.children.push(rf),
            Some(g) => {
                let gb = grid.groups[g];
                let gf = group_frags[g].get_or_insert_with(|| part(gb, &gb.style, gb.node, rf.rect, "row-group"));
                let union = gf.rect.union(&rf.rect);
                // The children of the group are relative to the group. The group grows down only, so they stay valid.
                gf.rect.width = union.width;
                gf.rect.height = union.height;
                let mut rf = rf;
                rf.rect.x -= gf.rect.x;
                rf.rect.y -= gf.rect.y;
                gf.children.push(rf);
            }
        }
    }
    frag.children.extend(group_frags.into_iter().flatten());
    if let Some(bf) = frag.as_box_mut() {
        bf.first_baseline = first_baseline;
        bf.last_baseline = first_baseline;
        bf.end_baseline = end_baseline;
    }
    if grid.captions.is_empty() {
        return frag;
    }

    // The captions are outside the border of the table: a wrapper holds the captions and the table.
    let table_w = frag.rect.width;
    let wrapper_style = Rc::new(ComputedStyle::anonymous(style, Display::Block));
    let mut wrapper = part(table, &wrapper_style, None, Rect::new(0.0, 0.0, table_w, 0.0), "table-wrapper");
    let mut top = 0.0;
    let mut bottoms = Vec::new();
    for c in &grid.captions {
        let cdims = cx.dims(&c.style, table_w);
        let mark = cx.abs.len();
        let w = (table_w - cdims.margin.horizontal() - cdims.bp_h()).max(0.0);
        let mut cf = cx.layout_box(c, w, Cb { width: table_w, height: None }, None);
        cf.rect.x = cdims.margin.left;
        if c.style.caption_side == CaptionSide::Bottom {
            bottoms.push((cf, cdims, mark));
        } else {
            cf.rect.y = top + cdims.margin.top;
            cx.shift_abs(mark, cf.rect.x, cf.rect.y);
            top = cf.rect.bottom() + cdims.margin.bottom;
            wrapper.children.push(cf);
        }
    }
    // The positioned boxes of the table were recorded before the captions. Their offsets are small errors here:
    // the table moves down by the height of the top captions.
    frag.rect.y = top;
    let mut y = frag.rect.bottom();
    if let Some(bf) = wrapper.as_box_mut() {
        bf.first_baseline = first_baseline.map(|v| v + top);
        bf.last_baseline = bf.first_baseline;
        bf.end_baseline = end_baseline.map(|v| v + top);
    }
    wrapper.children.push(frag);
    for (mut cf, cdims, mark) in bottoms {
        cf.rect.y = y + cdims.margin.top;
        cx.shift_abs(mark, cf.rect.x, cf.rect.y);
        y = cf.rect.bottom() + cdims.margin.bottom;
        wrapper.children.push(cf);
    }
    wrapper.rect.height = y;
    wrapper
}
