//! Grid layout: CSS Grid Layout Level 1, and `subgrid` of Level 2 (section 9). Placement is section 8. Track
//! sizing is section 11.
//!
//! A subgrid has no tracks of its own on a subgridded axis. The grid that owns the tracks collects the
//! contributions of the items of its subgrids (`column_spans`, `row_spans`), sizes the tracks, and gives each
//! subgrid the positions of the tracks that it covers (`SubAxis`, `LayoutCx::set_subgrid`).
//!
//! An item can get its width from the height of its area (an image with `height: 100%`, for example). Then the
//! columns get their sizes again after the rows (section 11.1, step 3 and 4; `set_area_heights`).

use super::gaps::Gaps;
use super::fragment::{Fragment, GridTracks};
use super::tree::{BoxKind, LayoutBox, Replaced};
use super::{AbsPending, BoxHeight, Cb, Dims, LayoutCx};
use crate::css::grid::{is_subgrid, subgrid_names, subgrid_span, MAX_TRACKS};
use crate::css::values::LP;
use crate::dom::NodeId;
use crate::geom::{Edges, Point, Rect, Size as GSize};
use crate::style::*;
use std::collections::HashMap;
use std::rc::Rc;

const COL: usize = 0;
const ROW: usize = 1;
const EPS: f32 = 0.001;

/// The explicit grid on one axis.
struct Explicit {
    /// The sizing functions of the tracks of the template.
    template: Vec<TrackSize<LP>>,
    /// The number of explicit tracks: the tracks of the template or of the areas, the larger number of the two.
    count: usize,
    /// The names of each line: `count + 1` lists. An area gives the names `name-start` and `name-end`.
    names: Vec<Vec<String>>,
    /// The tracks of `repeat(auto-fit, ...)`: the first index and the index after the last.
    auto_fit: Option<(usize, usize)>,
    /// True for a subgridded axis: the grid has no implicit tracks on this axis.
    fixed: bool,
}

/// What a subgrid gets from the grid of its parent for one axis (CSS Grid Layout Level 2, section 9).
#[derive(Clone, Debug, PartialEq)]
pub struct SubAxis {
    /// The names of the lines that the subgrid covers: one list for each line.
    names: Vec<Vec<String>>,
    /// The start and the size of each track, relative to the content box of the subgrid. The list is empty
    /// while the tracks have no sizes.
    tracks: Vec<(f32, f32)>,
    /// The gutter between these tracks.
    track_gap: f32,
    /// The gap of the parent: the gap of the subgrid if its own gap is `normal`.
    gap: f32,
}

/// What a subgrid gets for the columns and for the rows. `None`: the box is not a subgrid on that axis.
pub type SubInfo = [Option<Rc<SubAxis>>; 2];

/// The axes on which a child of a grid container is a subgrid. A box out of flow is not a subgrid.
fn sub_axes(b: &LayoutBox) -> [bool; 2] {
    let grid = b.kind == BoxKind::Grid && !b.is_out_of_flow();
    [grid && is_subgrid(&b.style.grid_template_columns), grid && is_subgrid(&b.style.grid_template_rows)]
}

/// Makes the explicit grid of a subgridded axis: the tracks are the tracks of the parent that the subgrid
/// covers. A line has the names of the line of the parent, the names that the subgrid gives, and the names of
/// the areas of the subgrid.
fn subgrid_axis(list: &[TrackEntry<LP>], areas: &GridAreas, axis: usize, sa: &SubAxis) -> Explicit {
    let count = sa.names.len().saturating_sub(1).max(1);
    let mut names = sa.names.clone();
    names.resize(count + 1, Vec::new());
    for (line, own) in names.iter_mut().zip(subgrid_names(list, count + 1)) {
        line.extend(own);
    }
    for a in &areas.areas {
        let (start, end) = if axis == COL { a.columns } else { a.rows };
        names[start.min(count)].push(format!("{}-start", a.name));
        names[end.min(count)].push(format!("{}-end", a.name));
    }
    Explicit { template: Vec::new(), count, names, auto_fit: None, fixed: true }
}

/// True if a row of the container has a percentage of the height of the container.
pub(super) fn percent_rows(style: &ComputedStyle) -> bool {
    fn track(t: &TrackSize<LP>) -> bool {
        [&t.min, &t.max].iter().any(|b| matches!(b, Breadth::Len(lp) | Breadth::FitContent(lp) if lp.has_percent()))
    }
    let entry = |e: &TrackEntry<LP>| matches!(e, TrackEntry::Track(t) if track(t));
    style.grid_auto_rows.iter().any(track)
        || style.grid_template_rows.iter().any(|e| entry(e) || matches!(e, TrackEntry::Repeat { entries, .. } if entries.iter().any(entry)))
}

/// The size of a track for the count of an automatic repetition: the maximum if it is definite, or the minimum.
fn fixed_size(t: &TrackSize<LP>, base: Option<f32>) -> f32 {
    let len = |b: &Breadth<LP>| match b {
        Breadth::Len(lp) => lp.resolve_opt(base),
        _ => None,
    };
    match (len(&t.min), len(&t.max)) {
        (Some(a), Some(b)) => a.max(b),
        (a, b) => b.or(a).unwrap_or(0.0),
    }
}

/// Makes the explicit grid of one axis. `available` is the size of the content box, if it is definite:
/// an automatic repetition fills it (section 7.2.3.2).
fn explicit_axis(list: &[TrackEntry<LP>], areas: &GridAreas, axis: usize, available: Option<f32>, gap: f32) -> Explicit {
    let (mut fixed_sum, mut fixed_n, mut repeat_sum, mut repeat_n) = (0.0f32, 0usize, 0.0f32, 0usize);
    for e in list {
        match e {
            TrackEntry::Track(t) => {
                fixed_sum += fixed_size(t, available);
                fixed_n += 1;
            }
            TrackEntry::Repeat { entries, .. } => {
                for e in entries {
                    if let TrackEntry::Track(t) = e {
                        repeat_sum += fixed_size(t, available);
                        repeat_n += 1;
                    }
                }
            }
            TrackEntry::Names(_) | TrackEntry::Subgrid | TrackEntry::NameRepeat(_) => {}
        }
    }
    let mut repetitions = 1usize;
    if let (Some(a), true) = (available, repeat_n > 0) {
        let per = repeat_sum + gap * repeat_n as f32;
        let space = a + gap - fixed_sum - gap * fixed_n as f32;
        if per > 0.0 && space > per {
            repetitions = (space / per + EPS).floor() as usize;
        }
        repetitions = repetitions.clamp(1, ((MAX_TRACKS.saturating_sub(fixed_n)) / repeat_n).max(1));
    }

    let mut template: Vec<TrackSize<LP>> = Vec::new();
    let mut names: Vec<Vec<String>> = vec![Vec::new()];
    let mut auto_fit = None;
    let add = |e: &TrackEntry<LP>, template: &mut Vec<TrackSize<LP>>, names: &mut Vec<Vec<String>>| match e {
        TrackEntry::Names(n) => names[template.len()].extend(n.iter().cloned()),
        TrackEntry::Track(t) => {
            template.push(t.clone());
            names.push(Vec::new());
        }
        TrackEntry::Repeat { .. } | TrackEntry::Subgrid | TrackEntry::NameRepeat(_) => {}
    };
    for e in list {
        match e {
            TrackEntry::Repeat { fit, entries } => {
                let start = template.len();
                for _ in 0..repetitions {
                    for e in entries {
                        add(e, &mut template, &mut names);
                    }
                }
                if *fit {
                    auto_fit = Some((start, template.len()));
                }
            }
            e => add(e, &mut template, &mut names),
        }
    }
    let area_count = if axis == COL { areas.columns } else { areas.rows };
    let count = template.len().max(area_count);
    names.resize(count + 1, Vec::new());
    for a in &areas.areas {
        let (start, end) = if axis == COL { a.columns } else { a.rows };
        names[start].push(format!("{}-start", a.name));
        names[end].push(format!("{}-end", a.name));
    }
    Explicit { template, count, names, auto_fit, fixed: false }
}

impl Explicit {
    /// The line with the number `k` of the lines that have the name. The lines of the implicit grid all have the
    /// name (section 8.3). The result is an index of a line; the first explicit line is 0.
    fn nth_named(&self, name: &str, k: i32) -> i32 {
        let lines: Vec<i32> =
            self.names.iter().enumerate().filter(|(_, n)| n.iter().any(|x| x == name)).map(|(i, _)| i as i32).collect();
        let found = lines.len() as i32;
        if k > 0 {
            if found >= k {
                lines[(k - 1) as usize]
            } else {
                self.count as i32 + (k - found)
            }
        } else if found >= -k {
            lines[(found + k) as usize]
        } else {
            -(-k - found)
        }
    }

    /// The index of a line that is not `auto` and not a span. `suffix` is `-start` or `-end`.
    fn line(&self, line: &GridLine, suffix: &str) -> Option<i32> {
        match line {
            GridLine::Line(k, None) => Some(if *k > 0 { k - 1 } else { self.count as i32 + 1 + k }),
            GridLine::Line(k, Some(name)) => Some(self.nth_named(name, *k)),
            GridLine::Ident(name) => {
                let edge = format!("{name}{suffix}");
                match self.names.iter().position(|n| n.contains(&edge)) {
                    Some(i) => Some(i as i32),
                    None => Some(self.nth_named(name, 1)),
                }
            }
            GridLine::Auto | GridLine::Span(..) => None,
        }
    }

    /// The line that is `k` lines with the name away from the line `from`, in the direction `forward`.
    fn span_to_named(&self, name: &str, k: u32, from: i32, forward: bool) -> i32 {
        let has = |i: i32| self.names.get(i as usize).is_some_and(|n| n.iter().any(|x| x == name));
        let k = k as i32;
        if forward {
            let lines: Vec<i32> = ((from + 1).max(0)..=self.count as i32).filter(|i| has(*i)).collect();
            match lines.get((k - 1) as usize) {
                Some(l) => *l,
                None => (self.count as i32).max(from) + (k - lines.len() as i32),
            }
        } else {
            let lines: Vec<i32> = (0..from.min(self.count as i32 + 1)).rev().filter(|i| has(*i)).collect();
            match lines.get((k - 1) as usize) {
                Some(l) => *l,
                None => 0.min(from) - (k - lines.len() as i32),
            }
        }
    }

    /// The placement of an item on this axis (section 8.3, with the conflict rules of section 8.3.1).
    /// `default` is the span of an item without a span: 1, or the span that the line names of a subgrid give.
    fn placement(&self, start: &GridLine, end: &GridLine, default: usize) -> Placement {
        let max = MAX_TRACKS as i32;
        let s = self.line(start, "-start").map(|v| v.clamp(-max, max));
        let e = self.line(end, "-end").map(|v| v.clamp(-max, max));
        let span_of = |l: &GridLine| match l {
            // A span to a named line without a definite line on the other side is a span of 1.
            GridLine::Span(k, None) => (*k).clamp(1, MAX_TRACKS as u32) as i32,
            GridLine::Auto => default as i32,
            _ => 1,
        };
        match (s, e) {
            (Some(a), Some(b)) if a > b => Placement::Definite(b, a),
            (Some(a), Some(b)) if a == b => Placement::Definite(a, a + 1),
            (Some(a), Some(b)) => Placement::Definite(a, b),
            (Some(a), None) => match end {
                GridLine::Span(k, Some(name)) => Placement::Definite(a, self.span_to_named(name, *k, a, true).min(a + max)),
                _ => Placement::Definite(a, a + span_of(end)),
            },
            (None, Some(b)) => match start {
                GridLine::Span(k, Some(name)) => Placement::Definite(self.span_to_named(name, *k, b, false).max(b - max), b),
                _ => Placement::Definite(b - span_of(start), b),
            },
            // Two spans: the span of the end is removed.
            (None, None) => match start {
                GridLine::Span(..) => Placement::Auto(span_of(start) as usize),
                _ => Placement::Auto(span_of(end) as usize),
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Placement {
    /// The start line and the end line. The first explicit line is 0; a line before it has a negative index.
    Definite(i32, i32),
    /// A position that the auto-placement finds, with a span.
    Auto(usize),
}

struct Item<'a> {
    b: &'a LayoutBox,
    /// The first track and the track after the last, for each axis.
    span: [(usize, usize); 2],
    /// The axes on which the item is a subgrid.
    sub: [bool; 2],
    dims: Dims,
    frag: Option<Fragment>,
    abs: Vec<AbsPending<'a>>,
    /// The distance that the item moves down for the baseline of its row.
    shim: f32,
    /// The height of the area and the content-box height that the stretch gives in it, after the first row sizing.
    /// The contributions to the columns read them.
    area_h: Option<(f32, Option<f32>)>,
}

struct Grid<'a> {
    items: Vec<Item<'a>>,
    explicit: [Explicit; 2],
    /// The number of implicit tracks before the explicit grid.
    offset: [usize; 2],
    /// The number of tracks.
    count: [usize; 2],
    /// The empty tracks of `repeat(auto-fit)`.
    collapsed: [Vec<bool>; 2],
}

/// The cells that items occupy. The first index is the major axis: the axis in which the grid grows.
#[derive(Default)]
struct Occupancy {
    cells: Vec<Vec<bool>>,
}

impl Occupancy {
    fn is_free(&self, major: usize, minor: usize, major_span: usize, minor_span: usize) -> bool {
        (major..major + major_span)
            .all(|m| self.cells.get(m).is_none_or(|row| (minor..minor + minor_span).all(|n| !row.get(n).copied().unwrap_or(false))))
    }
    fn mark(&mut self, major: usize, minor: usize, major_span: usize, minor_span: usize) {
        if self.cells.len() < major + major_span {
            self.cells.resize(major + major_span, Vec::new());
        }
        for row in &mut self.cells[major..major + major_span] {
            if row.len() < minor + minor_span {
                row.resize(minor + minor_span, false);
            }
            for cell in &mut row[minor..minor + minor_span] {
                *cell = true;
            }
        }
    }
}

/// The value of `grid-template-columns` or of `grid-template-rows`.
fn template(style: &ComputedStyle, axis: usize) -> &[TrackEntry<LP>] {
    if axis == COL {
        &style.grid_template_columns
    } else {
        &style.grid_template_rows
    }
}

/// Makes the explicit grid and places the items (section 8.5). `sub` is what the box gets as a subgrid.
fn place<'a>(b: &'a LayoutBox, available: [Option<f32>; 2], gaps: [f32; 2], sub: &SubInfo) -> Grid<'a> {
    let style = &b.style;
    let areas = &style.grid_template_areas;
    let axis = |axis: usize| {
        let list = template(style, axis);
        match &sub[axis] {
            Some(sa) if is_subgrid(list) => subgrid_axis(list, areas, axis, sa),
            // `subgrid` on a box that is not a subgrid is `none`.
            _ if is_subgrid(list) => explicit_axis(&[], areas, axis, available[axis], gaps[axis]),
            _ => explicit_axis(list, areas, axis, available[axis], gaps[axis]),
        }
    };
    let explicit = [axis(COL), axis(ROW)];
    let mut boxes: Vec<&LayoutBox> =
        b.children.iter().filter(|c| !c.is_out_of_flow() && !matches!(c.kind, BoxKind::Marker(_))).collect();
    boxes.sort_by_key(|c| c.style.order);
    let child_sub: Vec<[bool; 2]> = boxes.iter().map(|c| sub_axes(c)).collect();
    let mut placements: Vec<[Placement; 2]> = boxes
        .iter()
        .zip(&child_sub)
        .map(|(c, sub)| {
            let s = &c.style;
            // A subgrid without a span covers the tracks that its line names or its areas give.
            let span = |axis: usize| {
                let own_areas = &s.grid_template_areas;
                match sub[axis] {
                    true => subgrid_span(template(s, axis), if axis == COL { own_areas.columns } else { own_areas.rows }),
                    false => 1,
                }
            };
            [
                explicit[COL].placement(&s.grid_column_start, &s.grid_column_end, span(COL)),
                explicit[ROW].placement(&s.grid_row_start, &s.grid_row_end, span(ROW)),
            ]
        })
        .collect();
    // A subgridded axis has no implicit tracks: a position out of the explicit grid goes to its last track
    // on that side, and a span ends at its last line (Level 2, section 9.2; Level 1, section 7.6).
    for (axis, ex) in explicit.iter().enumerate().filter(|(_, ex)| ex.fixed) {
        let n = ex.count as i32;
        for p in placements.iter_mut() {
            p[axis] = match p[axis] {
                Placement::Definite(_, e) if e <= 0 => Placement::Definite(0, 1),
                Placement::Definite(s, _) if s >= n => Placement::Definite(n - 1, n),
                Placement::Definite(s, e) => Placement::Definite(s.max(0), e.min(n)),
                Placement::Auto(k) => Placement::Auto(k.min(ex.count)),
            };
        }
    }
    // The implicit tracks before the explicit grid: a definite line can have a negative index.
    let mut offset = [0usize; 2];
    for (axis, slot) in offset.iter_mut().enumerate() {
        let min = placements
            .iter()
            .filter_map(|p| match p[axis] {
                Placement::Definite(s, _) => Some(s),
                Placement::Auto(_) => None,
            })
            .min()
            .unwrap_or(0);
        *slot = (-min.min(0)) as usize;
    }
    let mut start: Vec<[Option<usize>; 2]> = Vec::with_capacity(boxes.len());
    let mut span: Vec<[usize; 2]> = Vec::with_capacity(boxes.len());
    for p in &placements {
        let (mut st, mut sp) = ([None; 2], [1usize; 2]);
        for axis in 0..2 {
            match p[axis] {
                Placement::Definite(s, e) => {
                    st[axis] = Some((s + offset[axis] as i32) as usize);
                    sp[axis] = (e - s).max(1) as usize;
                }
                Placement::Auto(n) => sp[axis] = n.max(1),
            }
        }
        start.push(st);
        span.push(sp);
    }

    // `mi` is the axis with a fixed number of tracks for the auto-placement. `ma` is the axis that grows.
    let (mi, ma) = if style.grid_auto_flow.column { (ROW, COL) } else { (COL, ROW) };
    let dense = style.grid_auto_flow.dense;
    let mut occ = Occupancy::default();
    // Step 1: the items with a definite position on the two axes.
    for i in 0..boxes.len() {
        if let (Some(m), Some(n)) = (start[i][ma], start[i][mi]) {
            occ.mark(m, n, span[i][ma], span[i][mi]);
        }
    }
    // Step 2: the items that are locked to a row (for the row flow).
    let mut cursors: HashMap<usize, usize> = HashMap::new();
    for i in 0..boxes.len() {
        let (Some(m), None) = (start[i][ma], start[i][mi]) else { continue };
        let mut n = if dense { 0 } else { cursors.get(&m).copied().unwrap_or(0) };
        while !occ.is_free(m, n, span[i][ma], span[i][mi]) {
            n += 1;
        }
        start[i][mi] = Some(n);
        occ.mark(m, n, span[i][ma], span[i][mi]);
        cursors.insert(m, n + span[i][mi]);
    }
    // Step 3: the number of tracks on the minor axis.
    let mut minor_count = offset[mi] + explicit[mi].count;
    for i in 0..boxes.len() {
        minor_count = minor_count.max(start[i][mi].unwrap_or(0) + span[i][mi]);
    }
    // Step 4: the other items, with the cursor of the auto-placement.
    let (mut cm, mut cn) = (0usize, 0usize);
    for i in 0..boxes.len() {
        if start[i][ma].is_some() {
            continue;
        }
        let (sm, sn) = (span[i][ma], span[i][mi]);
        match start[i][mi] {
            Some(n) => {
                if dense {
                    cm = 0;
                } else if n < cn {
                    cm += 1;
                }
                cn = n;
                while !occ.is_free(cm, cn, sm, sn) {
                    cm += 1;
                }
            }
            None => {
                if dense {
                    (cm, cn) = (0, 0);
                }
                'search: loop {
                    while cn + sn <= minor_count {
                        if occ.is_free(cm, cn, sm, sn) {
                            break 'search;
                        }
                        cn += 1;
                    }
                    cm += 1;
                    cn = 0;
                }
            }
        }
        start[i][ma] = Some(cm);
        start[i][mi] = Some(cn);
        occ.mark(cm, cn, sm, sn);
    }

    let mut count = [offset[COL] + explicit[COL].count, offset[ROW] + explicit[ROW].count];
    let mut items = Vec::with_capacity(boxes.len());
    for (i, c) in boxes.into_iter().enumerate() {
        let mut item_span = [(0, 0); 2];
        for axis in 0..2 {
            let (mut s, mut n) = (start[i][axis].unwrap_or(0), span[i][axis]);
            if explicit[axis].fixed {
                // The auto-placement can go past the end of a subgridded axis.
                s = s.min(explicit[axis].count - 1);
                n = n.min(explicit[axis].count - s);
            }
            item_span[axis] = (s, s + n);
            count[axis] = count[axis].max(s + n);
        }
        items.push(Item { b: c, span: item_span, sub: child_sub[i], dims: Dims::default(), frag: None, abs: Vec::new(), shim: 0.0, area_h: None });
    }
    let mut collapsed = [vec![false; count[COL]], vec![false; count[ROW]]];
    for axis in 0..2 {
        if let Some((s, e)) = explicit[axis].auto_fit {
            for (t, slot) in collapsed[axis].iter_mut().enumerate().take(e + offset[axis]).skip(s + offset[axis]) {
                *slot = !items.iter().any(|i| i.span[axis].0 <= t && t < i.span[axis].1);
            }
        }
    }
    Grid { items, explicit, offset, count, collapsed }
}

impl Grid<'_> {
    /// The sizing function of each track of one axis. An implicit track uses `grid-auto-columns` or `grid-auto-rows`.
    fn defs(&self, style: &ComputedStyle, axis: usize) -> Vec<TrackSize<LP>> {
        let ex = &self.explicit[axis];
        let off = self.offset[axis];
        let auto = if axis == COL { &style.grid_auto_columns } else { &style.grid_auto_rows };
        (0..self.count[axis])
            .map(|i| {
                if auto.is_empty() || (i >= off && i < off + ex.template.len()) {
                    ex.template.get(i.wrapping_sub(off)).cloned().unwrap_or_else(TrackSize::auto)
                } else if i < off {
                    auto[auto.len() - 1 - (off - 1 - i) % auto.len()].clone()
                } else {
                    auto[(i - off - ex.template.len()) % auto.len()].clone()
                }
            })
            .collect()
    }

    /// The names that the template gives a line. The names of the areas come after them in the list of the line.
    fn template_names(&self, style: &ComputedStyle, axis: usize, line: usize) -> Vec<String> {
        let mut names = self.line_names(axis, line);
        let own = line.wrapping_sub(self.offset[axis]);
        let of_areas: usize = style
            .grid_template_areas
            .areas
            .iter()
            .map(|a| if axis == COL { a.columns } else { a.rows })
            .map(|(start, end)| (start == own) as usize + (end == own) as usize)
            .sum();
        names.truncate(names.len().saturating_sub(of_areas));
        names
    }

    /// The names of a line. The index counts the implicit tracks before the explicit grid.
    fn line_names(&self, axis: usize, line: usize) -> Vec<String> {
        line.checked_sub(self.offset[axis]).and_then(|l| self.explicit[axis].names.get(l)).cloned().unwrap_or_default()
    }
}

/// The tracks of one axis after the sizing.
struct AxisGeom {
    /// The start and the size of each track in the content box of the container. These are the areas of the items.
    pos: Vec<(f32, f32)>,
    /// The tracks without the change for the gap of a subgrid. A subgrid in this grid gets these.
    raw: Vec<(f32, f32)>,
    /// The gutter between the tracks of `raw`.
    track_gap: f32,
    /// The used gap of this grid.
    gap: f32,
}

impl AxisGeom {
    /// The tracks that the grid sized.
    fn own(pos: Vec<(f32, f32)>, gap: f32) -> AxisGeom {
        AxisGeom { raw: pos.clone(), pos, track_gap: gap, gap }
    }

    /// The tracks of a subgrid whose content box has the size `size`. The margin, the border, and the padding
    /// of the subgrid take space from the tracks at its edges: an area ends at the content box. If the subgrid
    /// has its own gap, each side of a track that has a gutter moves by one half of the difference between the
    /// gap of the tracks and the gap of the subgrid (Level 2, section 9.2).
    fn of_subgrid(sa: &SubAxis, own_gap: &LP, size: f32) -> AxisGeom {
        let gap = if own_gap.is_normal() { sa.gap } else { own_gap.resolve_positive(size) };
        let half = (sa.track_gap - gap) / 2.0;
        let last = sa.tracks.len().saturating_sub(1);
        let pos = sa
            .tracks
            .iter()
            .enumerate()
            .map(|(k, &(start, track))| {
                let (before, after) = (if k > 0 { half } else { 0.0 }, if k < last { half } else { 0.0 });
                let (from, to) = ((start - before).max(0.0), (start + track + after).min(size));
                (from, (to - from).max(0.0))
            })
            .collect();
        AxisGeom { pos, raw: sa.tracks.clone(), track_gap: sa.track_gap, gap }
    }
}

/// What a child that is a subgrid gets from `grid`. `geom` has the tracks of an axis and the position of the
/// content box of the child on that axis, if the tracks have their sizes.
fn child_info(grid: &Grid, item: &Item, geom: [Option<(&AxisGeom, f32)>; 2]) -> SubInfo {
    let mut info: SubInfo = [None, None];
    for axis in 0..2 {
        if !item.sub[axis] {
            continue;
        }
        let (start, end) = item.span[axis];
        let names = (start..=end).map(|line| grid.line_names(axis, line)).collect();
        let (tracks, track_gap, gap) = match geom[axis] {
            Some((g, origin)) => {
                (g.raw.get(start..end).unwrap_or_default().iter().map(|t| (t.0 - origin, t.1)).collect(), g.track_gap, g.gap)
            }
            None => (Vec::new(), 0.0, 0.0),
        };
        info[axis] = Some(Rc::new(SubAxis { names, tracks, track_gap, gap }));
    }
    info
}

/// Gives a child that is a subgrid the tracks that it covers. `rows` is `None` before the rows have their sizes.
fn give_tracks(cx: &mut LayoutCx, grid: &Grid, item: &Item, cols: &AxisGeom, rows: Option<&AxisGeom>) {
    let (ax, aw) = area(&cols.pos, item.span[COL]);
    let dims = cx.dims(&item.b.style, aw);
    let x = ax + dims.margin.left + dims.content_x();
    let rows = rows.map(|r| (r, area(&r.pos, item.span[ROW]).0 + dims.margin.top + dims.content_y()));
    cx.set_subgrid(item.b, child_info(grid, item, [Some((cols, x)), rows]));
}

/// How the tracks of a subgrid map to the tracks of the grid that sizes them.
#[derive(Clone, Copy)]
struct Map {
    /// The index of the first track of the subgrid in the tracks that are sized.
    base: usize,
    /// The number of tracks of the subgrid.
    count: usize,
    /// The space that an item at the first line and at the last line needs in addition: the margins, the
    /// borders, and the paddings of the subgrids on that side.
    edge: [f32; 2],
    /// The gutter between the tracks that are sized.
    track_gap: f32,
    /// The used gap of the subgrid.
    gap: f32,
}

impl Map {
    /// The map of the grid that sizes the tracks.
    fn root(count: usize, gap: f32) -> Map {
        Map { base: 0, count, edge: [0.0, 0.0], track_gap: gap, gap }
    }

    /// The space that an item needs in addition before and after its span. A side with a gutter has one half
    /// of the difference between the gap of the subgrid and the gap of the tracks; it can be negative.
    fn extras(&self, span: (usize, usize)) -> (f32, f32) {
        let inner = (self.gap - self.track_gap) / 2.0;
        (if span.0 == 0 { self.edge[0] } else { inner }, if span.1 >= self.count { self.edge[1] } else { inner })
    }

    /// The span in the tracks that are sized.
    fn span(&self, span: (usize, usize)) -> (usize, usize) {
        (self.base + span.0, self.base + span.1)
    }

    /// The map of a subgrid that covers `span`. `before` and `after` are its margin, border, and padding.
    fn child(&self, span: (usize, usize), before: f32, after: f32, own_gap: &LP) -> Map {
        let (start, end) = self.extras(span);
        Map {
            base: self.base + span.0,
            count: span.1 - span.0,
            edge: [start + before, end + after],
            track_gap: self.track_gap,
            // A percentage needs the size of the subgrid, which is not known here: it is zero.
            gap: if own_gap.is_normal() { self.gap } else { own_gap.resolve_positive(0.0) },
        }
    }
}

/// A contribution with more space on the two sides.
fn widen(mut s: Span, extra: f32) -> Span {
    s.minimum += extra;
    s.min_content += extra;
    s.max_content += extra;
    s
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum MinFn {
    Fixed(f32),
    MinContent,
    MaxContent,
    Auto,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum MaxFn {
    Fixed(f32),
    Fr(f32),
    MinContent,
    MaxContent,
    Auto,
    /// The limit of `fit-content()`.
    FitContent(f32),
}

#[derive(Clone, Debug)]
struct Track {
    min: MinFn,
    max: MaxFn,
    base: f32,
    /// The growth limit.
    limit: f32,
    planned: f32,
    infinitely_growable: bool,
    collapsed: bool,
    /// The gutter before the track. A collapsed track has no gutter.
    gap_before: f32,
}

impl Track {
    fn is_flexible(&self) -> bool {
        matches!(self.max, MaxFn::Fr(_))
    }
}

/// The space that the tracks get.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Avail {
    Definite(f32),
    MinContent,
    MaxContent,
}

/// The sizes that an item gives to the tracks that it spans (section 11.5): the outer sizes of the margin box.
struct Span {
    start: usize,
    end: usize,
    /// The minimum contribution.
    minimum: f32,
    min_content: f32,
    max_content: f32,
}

/// Makes the tracks of one axis with their initial sizes (section 11.4). A percentage of an unknown size is `auto`.
fn make_tracks(defs: &[TrackSize<LP>], collapsed: &[bool], percent_base: Option<f32>, gap: f32) -> Vec<Track> {
    let mut seen = false;
    defs.iter()
        .zip(collapsed)
        .map(|(d, &collapsed)| {
            let mut min = match &d.min {
                Breadth::Len(lp) => lp.resolve_opt(percent_base).map_or(MinFn::Auto, |v| MinFn::Fixed(v.max(0.0))),
                Breadth::MinContent => MinFn::MinContent,
                Breadth::MaxContent => MinFn::MaxContent,
                _ => MinFn::Auto,
            };
            let mut max = match &d.max {
                Breadth::Len(lp) => lp.resolve_opt(percent_base).map_or(MaxFn::Auto, |v| MaxFn::Fixed(v.max(0.0))),
                Breadth::Fr(f) => MaxFn::Fr(*f),
                Breadth::MinContent => MaxFn::MinContent,
                Breadth::MaxContent => MaxFn::MaxContent,
                Breadth::Auto => MaxFn::Auto,
                Breadth::FitContent(lp) => MaxFn::FitContent(lp.resolve_opt(percent_base).unwrap_or(f32::INFINITY)),
            };
            if collapsed {
                (min, max) = (MinFn::Fixed(0.0), MaxFn::Fixed(0.0));
            }
            if let (MinFn::Fixed(a), MaxFn::Fixed(b)) = (min, max) {
                if b < a {
                    max = MaxFn::Fixed(a);
                }
            }
            let base = if let MinFn::Fixed(v) = min { v } else { 0.0 };
            let limit = if let MaxFn::Fixed(v) = max { v.max(base) } else { f32::INFINITY };
            let gap_before = if seen && !collapsed { gap } else { 0.0 };
            seen |= !collapsed;
            Track { min, max, base, limit, planned: 0.0, infinitely_growable: false, collapsed, gap_before }
        })
        .collect()
}

/// The sum of the sizes of the tracks and of the gutters.
fn total(tracks: &[Track]) -> f32 {
    tracks.iter().map(|t| t.base + t.gap_before).sum()
}

/// The gutters between the tracks of a span.
fn inner_gaps(tracks: &[Track], start: usize, end: usize) -> f32 {
    tracks[start..end].iter().skip(1).map(|t| t.gap_before).sum()
}

/// True if an item in these tracks has a content-based automatic minimum size (section 6.6).
fn has_content_minimum(tracks: &[Track], start: usize, end: usize) -> bool {
    let r = &tracks[start..end];
    r.iter().any(|t| t.min == MinFn::Auto) && (r.len() == 1 || !r.iter().any(Track::is_flexible))
}

/// The sum of the maximums of the tracks of a span, if each one is a length.
fn fixed_max(tracks: &[Track], start: usize, end: usize) -> Option<f32> {
    limit_of(tracks, start, end, false)
}

/// `fixed_max`. With `fit_content`, the limit of a `fit-content()` is a maximum too.
fn limit_of(tracks: &[Track], start: usize, end: usize, fit_content: bool) -> Option<f32> {
    let mut sum = inner_gaps(tracks, start, end);
    for t in &tracks[start..end] {
        match t.max {
            MaxFn::Fixed(v) => sum += v,
            MaxFn::FitContent(v) if fit_content => sum += v,
            _ => return None,
        }
    }
    Some(sum)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    IntrinsicMin,
    ContentMin,
    MaxContentMin,
    IntrinsicMax,
    MaxContentMax,
}

/// Gives `space` to the entries: each entry gets a part in proportion to its weight, and not more than its room.
/// Returns the space that is left.
fn spread(incr: &mut [f32], room: &[f32], weights: &[f32], mut space: f32) -> f32 {
    for _ in 0..=incr.len() {
        let open: Vec<usize> = (0..incr.len()).filter(|&k| room[k] - incr[k] > EPS && weights[k] > 0.0).collect();
        let sum: f32 = open.iter().map(|&k| weights[k]).sum();
        if space <= EPS || open.is_empty() || sum <= 0.0 {
            break;
        }
        let mut used = 0.0;
        for &k in &open {
            let add = (space * weights[k] / sum).min(room[k] - incr[k]);
            incr[k] += add;
            used += add;
        }
        space -= used;
    }
    space.max(0.0)
}

/// Section 11.5.1: gives the extra space of the items of one group to the tracks that they span.
/// `flex_only` is the step for the items that span a flexible track: only flexible tracks get space.
fn run_phases(tracks: &mut [Track], group: &[&Span], avail: Avail, flex_only: bool) {
    use Phase::*;
    let phases: &[Phase] =
        if flex_only { &[IntrinsicMin, ContentMin, MaxContentMin] } else { &[IntrinsicMin, ContentMin, MaxContentMin, IntrinsicMax, MaxContentMax] };
    for &phase in phases {
        let base_phase = matches!(phase, IntrinsicMin | ContentMin | MaxContentMin);
        for t in tracks.iter_mut() {
            t.planned = 0.0;
            if phase == IntrinsicMax {
                t.infinitely_growable = false;
            }
        }
        // The tracks that an item of the group spans and that this phase changes.
        let mut touched = vec![false; tracks.len()];
        for item in group {
            let affects = |t: &Track| {
                (!flex_only || t.is_flexible())
                    && match phase {
                        IntrinsicMin => !matches!(t.min, MinFn::Fixed(_)),
                        ContentMin => matches!(t.min, MinFn::MinContent | MinFn::MaxContent),
                        // The size of the `fr` reads the max-content contributions to the flexible tracks (section 11.7).
                        MaxContentMin => t.min == MinFn::MaxContent || (avail == Avail::MaxContent && t.min == MinFn::Auto && !flex_only),
                        IntrinsicMax => matches!(t.max, MaxFn::MinContent | MaxFn::MaxContent | MaxFn::Auto | MaxFn::FitContent(_)),
                        MaxContentMax => matches!(t.max, MaxFn::MaxContent | MaxFn::Auto | MaxFn::FitContent(_)),
                    }
            };
            let affected: Vec<usize> = (item.start..item.end).filter(|&i| affects(&tracks[i])).collect();
            if affected.is_empty() {
                continue;
            }
            for &i in &affected {
                touched[i] = true;
            }
            // A limited contribution: not more than the fixed maximums of the tracks, and not less than the minimum.
            // The limit of `fit-content()` is such a maximum.
            let limited = |c: f32| match limit_of(tracks, item.start, item.end, true) {
                Some(limit) => c.min(limit).max(item.minimum),
                None => c,
            };
            let contribution = match phase {
                IntrinsicMin => item.minimum,
                ContentMin | IntrinsicMax => item.min_content,
                MaxContentMin if avail == Avail::MaxContent => limited(item.max_content),
                MaxContentMin | MaxContentMax => item.max_content,
            };
            let mut space = contribution - inner_gaps(tracks, item.start, item.end);
            for t in &tracks[item.start..item.end] {
                space -= if base_phase || t.limit.is_infinite() { t.base } else { t.limit };
            }
            if space <= EPS {
                continue;
            }
            let room: Vec<f32> = affected
                .iter()
                .map(|&i| {
                    let t = &tracks[i];
                    if base_phase {
                        let limit = match t.max {
                            MaxFn::FitContent(f) => t.limit.min(f.max(t.base)),
                            _ => t.limit,
                        };
                        (limit - t.base).max(0.0)
                    } else if t.limit.is_infinite() || t.infinitely_growable {
                        f32::INFINITY
                    } else {
                        0.0
                    }
                })
                .collect();
            let flex_sum: f32 = affected.iter().map(|&i| if let MaxFn::Fr(f) = tracks[i].max { f } else { 0.0 }).sum();
            let weights: Vec<f32> = affected
                .iter()
                .map(|&i| match tracks[i].max {
                    MaxFn::Fr(f) if flex_only && flex_sum > 0.0 => f,
                    _ => 1.0,
                })
                .collect();
            let mut incr = vec![0.0f32; affected.len()];
            space = spread(&mut incr, &room, &weights, space);
            if space > EPS {
                // The space beyond the limits goes to the tracks that can take content of any size.
                let wanted = |t: &Track| match phase {
                    _ if flex_only => true,
                    IntrinsicMin | ContentMin => !matches!(t.max, MaxFn::Fixed(_) | MaxFn::Fr(_)),
                    MaxContentMin => matches!(t.max, MaxFn::MaxContent | MaxFn::Auto | MaxFn::FitContent(_)),
                    IntrinsicMax | MaxContentMax => true,
                };
                let mut beyond: Vec<f32> =
                    affected.iter().zip(&weights).map(|(&i, w)| if wanted(&tracks[i]) { *w } else { 0.0 }).collect();
                if beyond.iter().all(|w| *w == 0.0) {
                    beyond = weights.clone();
                }
                let unlimited = vec![f32::INFINITY; affected.len()];
                let mut more = vec![0.0f32; affected.len()];
                spread(&mut more, &unlimited, &beyond, space);
                for (a, b) in incr.iter_mut().zip(more) {
                    *a += b;
                }
            }
            for (k, &i) in affected.iter().enumerate() {
                tracks[i].planned = tracks[i].planned.max(incr[k]);
            }
        }
        for (t, touched) in tracks.iter_mut().zip(touched) {
            if touched && !base_phase && t.limit.is_infinite() {
                // The track has a growth limit now, also if its base size is sufficient.
                t.limit = t.base + t.planned;
                t.infinitely_growable = phase == IntrinsicMax;
            } else if t.planned > 0.0 {
                if base_phase {
                    t.base += t.planned;
                } else {
                    t.limit += t.planned;
                }
            }
            if phase == MaxContentMin && t.limit < t.base {
                t.limit = t.base;
            }
            if let (false, MaxFn::FitContent(f)) = (base_phase, t.max) {
                if t.limit.is_finite() {
                    t.limit = t.limit.min(f.max(t.base));
                }
            }
        }
    }
}

/// Section 11.7.1: the size of one `fr` for the tracks `start..end` and the space that they must fill.
fn find_fr(tracks: &[Track], start: usize, end: usize, space: f32) -> f32 {
    let r = &tracks[start..end];
    let gaps = inner_gaps(tracks, start, end);
    let mut rigid = vec![false; r.len()];
    loop {
        let (mut leftover, mut flex) = (space - gaps, 0.0f32);
        for (k, t) in r.iter().enumerate() {
            match t.max {
                MaxFn::Fr(f) if !rigid[k] => flex += f,
                _ => leftover -= t.base,
            }
        }
        let hyp = leftover / flex.max(1.0);
        let mut changed = false;
        for (k, t) in r.iter().enumerate() {
            if let MaxFn::Fr(f) = t.max {
                if !rigid[k] && hyp * f < t.base - EPS {
                    rigid[k] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            return hyp.max(0.0);
        }
    }
}

/// The track sizing algorithm for one axis (section 11.3). `stretch` is true if the content distribution
/// property is `normal` or `stretch`: then the `auto` tracks take the free space.
fn size_tracks(tracks: &mut [Track], spans: &[Span], avail: Avail, stretch: bool) {
    // Section 11.5: the intrinsic sizes.
    let crosses_flex = |s: &Span, tracks: &[Track]| tracks[s.start..s.end].iter().any(Track::is_flexible);
    let mut plain: Vec<&Span> = spans.iter().filter(|s| s.end > s.start && !crosses_flex(s, tracks)).collect();
    plain.sort_by_key(|s| s.end - s.start);
    let mut i = 0;
    while i < plain.len() {
        let n = plain[i].end - plain[i].start;
        let j = i + plain[i..].iter().take_while(|s| s.end - s.start == n).count();
        run_phases(tracks, &plain[i..j], avail, false);
        i = j;
    }
    let flexed: Vec<&Span> = spans.iter().filter(|s| crosses_flex(s, tracks)).collect();
    if !flexed.is_empty() {
        run_phases(tracks, &flexed, avail, true);
    }
    for t in tracks.iter_mut() {
        if t.limit.is_infinite() {
            t.limit = t.base;
        }
    }
    // Section 11.6: maximize the tracks.
    match avail {
        Avail::Definite(a) => {
            let mut free = a - total(tracks);
            for _ in 0..=tracks.len() {
                let open: Vec<usize> = (0..tracks.len()).filter(|&i| tracks[i].limit - tracks[i].base > EPS).collect();
                if free <= EPS || open.is_empty() {
                    break;
                }
                let share = free / open.len() as f32;
                for i in open {
                    let add = share.min(tracks[i].limit - tracks[i].base);
                    tracks[i].base += add;
                    free -= add;
                }
            }
        }
        Avail::MaxContent => {
            for t in tracks.iter_mut() {
                t.base = t.limit;
            }
        }
        Avail::MinContent => {}
    }
    // Section 11.7: expand the flexible tracks.
    if tracks.iter().any(Track::is_flexible) {
        let fr = match avail {
            Avail::MinContent => 0.0,
            Avail::Definite(a) => find_fr(tracks, 0, tracks.len(), a),
            Avail::MaxContent => {
                let mut fr = 0.0f32;
                for t in tracks.iter() {
                    if let MaxFn::Fr(f) = t.max {
                        fr = fr.max(if f > 1.0 { t.base / f } else { t.base });
                    }
                }
                for s in spans.iter().filter(|s| crosses_flex(s, tracks)) {
                    fr = fr.max(find_fr(tracks, s.start, s.end, s.max_content));
                }
                fr
            }
        };
        for t in tracks.iter_mut() {
            if let MaxFn::Fr(f) = t.max {
                t.base = t.base.max(fr * f);
            }
        }
    }
    // Section 11.8: stretch the `auto` tracks.
    if let (true, Avail::Definite(a)) = (stretch, avail) {
        let free = a - total(tracks);
        let autos: Vec<usize> = (0..tracks.len()).filter(|&i| tracks[i].max == MaxFn::Auto && !tracks[i].collapsed).collect();
        if free > EPS && !autos.is_empty() {
            let add = free / autos.len() as f32;
            for i in autos {
                tracks[i].base += add;
            }
        }
    }
}

/// How the tracks are put into the content box (`justify-content`, `align-content`).
#[derive(Clone, Copy, PartialEq)]
enum Distribution {
    Start,
    End,
    Center,
    Between,
    Around,
    Evenly,
}

/// The start and the size of each track in the content box of the container.
fn positions(tracks: &[Track], size: f32, d: Distribution, safe: bool) -> Vec<(f32, f32)> {
    let n = tracks.iter().filter(|t| !t.collapsed).count() as f32;
    let free = size - total(tracks);
    let (mut pos, between) = match d {
        _ if safe && free < 0.0 => (0.0, 0.0),
        Distribution::End => (free, 0.0),
        Distribution::Center => (free / 2.0, 0.0),
        Distribution::Between if free > 0.0 && n > 1.0 => (0.0, free / (n - 1.0)),
        Distribution::Around if free > 0.0 && n > 0.0 => (free / n / 2.0, free / n),
        Distribution::Evenly if free > 0.0 && n > 0.0 => (free / (n + 1.0), free / (n + 1.0)),
        _ => (0.0, 0.0),
    };
    let mut seen = false;
    tracks
        .iter()
        .map(|t| {
            if seen && !t.collapsed {
                pos += t.gap_before + between;
            }
            seen |= !t.collapsed;
            let start = pos;
            pos += t.base;
            (start, t.base)
        })
        .collect()
}

/// The start and the size of the area of the tracks `span`.
fn area(pos: &[(f32, f32)], span: (usize, usize)) -> (f32, f32) {
    match (pos.get(span.0), pos.get(span.1.wrapping_sub(1))) {
        (Some(first), Some(last)) if span.1 > span.0 => (first.0, last.0 + last.1 - first.0),
        _ => (0.0, 0.0),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Align {
    Start,
    End,
    Center,
    Stretch,
    Baseline,
    LastBaseline,
}

fn is_replaced(b: &LayoutBox) -> bool {
    matches!(b.kind, BoxKind::Replaced(_))
}

/// The content-box size of a replaced item. `stretch` (not `normal`) gives it the size of its area.
fn replaced_item<'a>(cx: &mut LayoutCx<'a>, container: &ComputedStyle, b: &'a LayoutBox, r: &Replaced, cb: Cb, dims: &Dims) -> GSize {
    let s = &b.style;
    let across = s.width.is_auto() && !s.margin_left.is_auto() && !s.margin_right.is_auto()
        && match s.justify_self.or_items(container.justify_items).kind {
            AlignKind::Stretch => true,
            AlignKind::Auto | AlignKind::Normal => !b.keeps_size(),
            _ => false,
        };
    let down = s.height.is_auto() && !s.margin_top.is_auto() && !s.margin_bottom.is_auto() && matches!(s.align_self.kind, AlignKind::Normal | AlignKind::Stretch);
    let fill = (cb.width - dims.margin.horizontal() - dims.bp_h()).max(0.0);
    let w = if across { Some(fill) } else { cx.definite_width(s, cb.width, dims) };
    let h = match cb.height {
        Some(h) if down => Some((h - dims.margin.vertical() - dims.bp_v()).max(0.0)),
        _ => cx.definite_height(s, cb.height, dims),
    };
    cx.replaced_size_of(b, r, cb, dims, fill, (w, h), (true, true))
}

/// The side that an alignment names. `forward` is true if the axis of the item has the direction of the container, and
/// `ltr` is true if the start is the left side.
fn side_of(kind: AlignKind, forward: bool, ltr: bool) -> Align {
    use AlignKind as K;
    let side = |start: bool| if start { Align::Start } else { Align::End };
    match kind {
        K::Start | K::FlowStart => Align::Start,
        K::End | K::FlowEnd => Align::End,
        K::SelfStart => side(forward),
        K::SelfEnd => side(!forward),
        K::Left => side(ltr),
        K::Right => side(!ltr),
        K::Center | K::AnchorCenter => Align::Center,
        K::Baseline => Align::Baseline,
        K::LastBaseline => Align::LastBaseline,
        K::Auto | K::Normal | K::Stretch | K::SpaceBetween | K::SpaceAround | K::SpaceEvenly => Align::Stretch,
    }
}

/// The alignment of an item with the free space `free` on the inline axis. `normal` is `stretch`, and `start` for a
/// replaced element.
fn justify_in(container: &ComputedStyle, b: &LayoutBox, free: f32) -> Align {
    let v = b.style.justify_self.or_items(container.justify_items).used(free);
    match side_of(v, b.style.direction == container.direction, container.direction == Direction::Ltr) {
        Align::Stretch if b.keeps_size() => Align::Start,
        Align::Baseline => Align::Start,
        Align::LastBaseline => Align::End,
        other => other,
    }
}

fn justify_of(container: &ComputedStyle, b: &LayoutBox) -> Align {
    justify_in(container, b, 0.0)
}

/// True for a box whose width comes from its height through `aspect-ratio`, because its width does not stretch.
fn width_from_height(container: &ComputedStyle, b: &LayoutBox) -> bool {
    let s = &b.style;
    let auto_h = s.margin_left.is_auto() || s.margin_right.is_auto();
    !is_replaced(b) && s.aspect_ratio.ratio().is_some() && s.width.is_auto() && (auto_h || justify_of(container, b) != Align::Stretch)
}

/// The alignment of an item with the free space `free` on the block axis.
fn align_in(container: &ComputedStyle, b: &LayoutBox, free: f32) -> Align {
    let v = b.style.align_self.or_items(container.align_items);
    match side_of(v.used(free), true, true) {
        Align::Stretch if b.keeps_size() => Align::Start,
        // `normal` is `start` for a box with a ratio whose width is known: the ratio gives the height (section 6.2).
        // `align-items: stretch` of the container has the same value as `normal` here.
        Align::Stretch if b.style.align_self.kind == AlignKind::Auto && b.style.aspect_ratio.ratio().is_some() && !width_from_height(container, b) => Align::Start,
        other => other,
    }
}

fn align_of(container: &ComputedStyle, b: &LayoutBox) -> Align {
    align_in(container, b, 0.0)
}

/// The alignment of a box out of flow in the area of its static position (`AbsPending::anchor`).
fn anchor_of(container: &ComputedStyle, b: &LayoutBox, rtl: bool) -> (f32, f32) {
    let part = |a: Align| match a {
        Align::Start | Align::Stretch | Align::Baseline => 0.0,
        Align::Center => 0.5,
        Align::End | Align::LastBaseline => 1.0,
    };
    let x = part(justify_of(container, b));
    (if rtl { 1.0 - x } else { x }, part(align_of(container, b)))
}

/// The contribution of an item to the columns `start..end`.
fn column_span<'a>(cx: &mut LayoutCx<'a>, item: &Item<'a>, tracks: &[Track], (start, end): (usize, usize)) -> Span {
    let b = item.b;
    let s = &b.style;
    let dims = cx.dims(s, 0.0);
    let mbp = dims.bp_h() + dims.margin.horizontal();
    let (min_content, max_content) = match item.area_h {
        None => cx.outer_intrinsic(b),
        Some((area, stretched)) => {
            let height = cx.own_height(s, Some(area), &dims).or(stretched);
            let (min, max) = cx.contributions(b, Some(area), height);
            match (stretched, cx.ratio(b)) {
                (Some(h), Some(ratio)) if s.width.is_auto() && !is_replaced(b) => {
                    let w = ratio.width(h, &dims) + mbp;
                    (min.max(w), max.max(w))
                }
                _ => (min, max),
            }
        }
    };
    let definite = |v: &Size| match v {
        Size::Lp(lp) if !lp.has_percent() => Some(LayoutCx::inner_width(s, lp.px.max(0.0), &dims) + mbp),
        _ => None,
    };
    let mut minimum = if definite(&s.width).is_some() {
        min_content
    } else if let Some(m) = definite(&s.min_width) {
        m
    } else if s.min_width.needs_base() || s.scrolls() || !has_content_minimum(tracks, start, end) {
        mbp
    } else {
        min_content
    };
    if let (Size::Auto, Some(limit)) = (&s.min_width, fixed_max(tracks, start, end)) {
        minimum = minimum.min(limit.max(mbp));
    }
    Span { start, end, minimum, min_content, max_content }
}

/// The contributions of the items of `grid` to the columns. The items of a subgrid give their contributions
/// to the columns that the subgrid covers; the subgrid counts as an item without content.
fn column_spans<'a>(cx: &mut LayoutCx<'a>, grid: &Grid<'a>, tracks: &[Track], map: Map, out: &mut Vec<Span>) {
    for item in &grid.items {
        let (before, after) = map.extras(item.span[COL]);
        let (start, end) = map.span(item.span[COL]);
        if !item.sub[COL] {
            out.push(widen(column_span(cx, item, tracks, (start, end)), before + after));
            continue;
        }
        let style = &item.b.style;
        let dims = cx.dims(style, 0.0);
        let (left, right) = (dims.margin.left + dims.content_x(), dims.margin.right + dims.border.right + dims.padding.right);
        let own = before + left + right + after;
        out.push(Span { start, end, minimum: own, min_content: own, max_content: own });
        if crate::guard::stack_low() {
            continue;
        }
        let inner = place(item.b, [None, None], [0.0, 0.0], &child_info(grid, item, [None, None]));
        column_spans(cx, &inner, tracks, map.child(item.span[COL], left, right, &style.column_gap), out);
    }
}

/// The columns that a grid sizes: the tracks with their positions in a content box of the width `content_w`.
fn own_columns<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, grid: &Grid<'a>, content_w: f32) -> AxisGeom {
    let style = &b.style;
    let gap = style.column_gap.resolve_positive(content_w);
    let (distribution, stretch) = distribution_of(style.justify_content, style.direction == Direction::Ltr);
    let defs = grid.defs(style, COL);
    let mut cols = make_tracks(&defs, &grid.collapsed[COL], Some(content_w), gap);
    let mut spans = Vec::new();
    column_spans(cx, grid, &cols, Map::root(grid.count[COL], gap), &mut spans);
    size_tracks(&mut cols, &spans, Avail::Definite(content_w), stretch);
    AxisGeom::own(positions(&cols, content_w, distribution, style.justify_content.safe == Some(true)), gap)
}

/// The columns of a grid: the columns of the parent for a subgrid, or the columns that the grid sizes.
fn columns<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, grid: &Grid<'a>, content_w: f32, sub: &SubInfo) -> AxisGeom {
    match &sub[COL] {
        Some(sa) => AxisGeom::of_subgrid(sa, &b.style.column_gap, content_w),
        None => own_columns(cx, b, grid, content_w),
    }
}

/// Gives each item its fragment at the width of its columns. The height of the fragment sizes the rows. An item
/// that is a subgrid on the rows gets no fragment here: its items size the rows (`row_spans`). `fills` is true if
/// the grid has a definite height, or if it can get a second layout with a definite height (`LayoutCx::keeps`): the
/// rows can grow to fill it.
fn first_layouts<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, grid: &mut Grid<'a>, cols: &AxisGeom, fills: bool) {
    let mut items = std::mem::take(&mut grid.items);
    // The number of items in each row. A row with more than one item can be higher than an item in it.
    let mut in_row = vec![0u32; grid.count[ROW]];
    for item in &items {
        for n in in_row.iter_mut().take(item.span[ROW].1).skip(item.span[ROW].0) {
            *n += 1;
        }
    }
    for item in items.iter_mut().filter(|i| !i.sub[ROW]) {
        if item.sub[COL] {
            give_tracks(cx, grid, item, cols, None);
        }
        let (_, w) = area(&cols.pos, item.span[COL]);
        let taller = fills || in_row.iter().take(item.span[ROW].1).skip(item.span[ROW].0).any(|n| *n > 1);
        layout_item(cx, &b.style, item, w, None, taller);
    }
    grid.items = items;
}

/// Gives the items whose width can come from their height the height of their area. Returns false if there is none.
fn set_area_heights<'a>(cx: &mut LayoutCx<'a>, container: &ComputedStyle, grid: &mut Grid<'a>, rows: &[(f32, f32)]) -> bool {
    let mut any = false;
    for item in grid.items.iter_mut().filter(|i| i.sub == [false, false]) {
        let s = &item.b.style;
        let percent = [&s.height, &s.min_height, &s.max_height].into_iter().any(Size::needs_base);
        let ratio = cx.ratio(item.b).is_some();
        let stretches = s.height.is_auto()
            && !s.margin_top.is_auto()
            && !s.margin_bottom.is_auto()
            && matches!(s.align_self.or_items(container.align_items).kind, AlignKind::Normal | AlignKind::Stretch)
            && (s.align_self.kind != AlignKind::Auto || !is_replaced(item.b));
        if (ratio && (percent || stretches)) || ((percent || stretches) && cx.reads_height(item.b)) {
            let (_, h) = area(rows, item.span[ROW]);
            let dims = cx.dims(s, 0.0);
            let width = item.frag.as_ref().map_or(0.0, |f| f.rect.width - dims.bp_h());
            let inner = cx.clamp_forced(item.b, (h - dims.margin.vertical() - dims.bp_v()).max(0.0), width, Cb { width, height: Some(h) }, &dims);
            item.area_h = Some((h, stretches.then_some(inner)));
            any = true;
        }
    }
    any
}

/// The contributions of the items of `grid` to the rows, after `first_layouts`. The items of a subgrid give
/// their contributions to the rows that the subgrid covers: this function places them and lays them out.
fn row_spans<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, grid: &Grid<'a>, cols: &AxisGeom, tracks: &[Track], map: Map, out: &mut Vec<Span>) {
    for item in &grid.items {
        let (before, after) = map.extras(item.span[ROW]);
        let (start, end) = map.span(item.span[ROW]);
        if !item.sub[ROW] {
            out.push(widen(row_span(item, tracks, (start, end)), before + after));
            continue;
        }
        let child = item.b;
        let style = &child.style;
        let (ax, aw) = area(&cols.pos, item.span[COL]);
        let dims = cx.dims(style, aw);
        let (top, bottom) = (dims.margin.top + dims.content_y(), dims.margin.bottom + dims.border.bottom + dims.padding.bottom);
        let own = before + top + bottom + after;
        out.push(Span { start, end, minimum: own, min_content: own, max_content: own });
        if crate::guard::stack_low() {
            continue;
        }
        let info = child_info(grid, item, [Some((cols, ax + dims.margin.left + dims.content_x())), None]);
        let content_w = item_width(cx, &b.style, item, Cb { width: aw, height: None }, &dims);
        let mut inner = place(child, [Some(content_w), None], [style.column_gap.resolve_positive(content_w), 0.0], &info);
        let inner_cols = columns(cx, child, &inner, content_w, &info);
        first_layouts(cx, child, &mut inner, &inner_cols, true);
        row_spans(cx, child, &inner, &inner_cols, tracks, map.child(item.span[ROW], top, bottom, &style.row_gap), out);
    }
}

/// The contribution of an item to the rows `start..end`. The item has its fragment at the width of its columns.
fn row_span(item: &Item, tracks: &[Track], (start, end): (usize, usize)) -> Span {
    let s = &item.b.style;
    let dims = &item.dims;
    let mbp = dims.bp_v() + dims.margin.vertical();
    let height = item.frag.as_ref().map_or(0.0, |f| f.rect.height) + dims.margin.vertical() + item.shim;
    let definite = |v: &Size| match v {
        Size::Lp(lp) if !lp.has_percent() => Some(LayoutCx::inner_height(s, lp.px.max(0.0), dims) + mbp),
        _ => None,
    };
    let mut minimum = if definite(&s.height).is_some() {
        height
    } else if let Some(m) = definite(&s.min_height) {
        m
    } else if s.min_height.needs_base() || s.scrolls() || !has_content_minimum(tracks, start, end) {
        mbp
    } else {
        height
    };
    if let (Size::Auto, Some(limit)) = (&s.min_height, fixed_max(tracks, start, end)) {
        minimum = minimum.min(limit.max(mbp));
    }
    Span { start, end, minimum, min_content: height, max_content: height }
}

/// The content-box width of an item in an area of the width `cb.width`.
fn item_width<'a>(cx: &mut LayoutCx<'a>, container: &ComputedStyle, item: &Item<'a>, cb: Cb, dims: &Dims) -> f32 {
    let b = item.b;
    let s = &b.style;
    let area_w = cb.width;
    let auto_h = s.margin_left.is_auto() || s.margin_right.is_auto();
    match &b.kind {
        // A subgrid fills its area on a subgridded axis: the alignment and the sizes of its style do not apply
        // (Level 2, section 9.2).
        _ if item.sub[COL] => (area_w - dims.margin.horizontal() - dims.bp_h()).max(0.0),
        BoxKind::Replaced(r) => replaced_item(cx, container, b, r, cb, dims).width,
        // A definite height and the ratio give the width.
        _ if s.width.is_auto() && cx.ratio_width(s, cb.height, dims).is_some() => cx.auto_or_specified_width(b, cb, area_w, dims),
        _ if justify_of(container, b) == Align::Stretch && s.width.is_auto() && !auto_h => {
            let w = cx.limit_by_ratio(s, area_w - dims.margin.horizontal() - dims.bp_h(), cb.height, dims);
            cx.clamp_width(b, w.max(0.0), cb.width, dims)
        }
        _ => cx.auto_or_specified_width(b, cb, area_w, dims),
    }
}

/// Lays out an item in its area. `area_h` is `None` before the rows have their sizes. `taller` is true if the area
/// can be higher than the item: the item shares a row with another item, or the rows fill the grid.
fn layout_item<'a>(cx: &mut LayoutCx<'a>, container: &ComputedStyle, item: &mut Item<'a>, area_w: f32, area_h: Option<f32>, taller: bool) {
    let b = item.b;
    let s = &b.style;
    let cb = Cb { width: area_w, height: area_h };
    let dims = cx.dims(s, area_w);
    let auto_v = s.margin_top.is_auto() || s.margin_bottom.is_auto();
    let stretch = align_of(container, b) == Align::Stretch && s.height.is_auto() && !auto_v;
    let forced = match area_h {
        Some(h) if item.sub[ROW] => Some((h - dims.margin.vertical() - dims.bp_v()).max(0.0)),
        _ if is_replaced(b) => match &b.kind {
            BoxKind::Replaced(r) => Some(replaced_item(cx, container, b, r, cb, &dims).height),
            _ => None,
        },
        Some(h) if stretch => {
            let width = if super::reads_content(s) { item_width(cx, container, item, cb, &dims) } else { 0.0 };
            Some(cx.clamp_forced(b, (h - dims.margin.vertical() - dims.bp_v()).max(0.0), width, cb, &dims))
        }
        _ => None,
    };
    let width = match (forced, cx.ratio(b)) {
        (Some(h), Some(ratio)) if width_from_height(container, b) => {
            let least = if s.scrolls() || !s.min_width.is_auto() { 0.0 } else { cx.intrinsic_in(b, forced).0 };
            cx.clamp_width(b, ratio.width(h, &dims).max(least), area_w, &dims)
        }
        _ => item_width(cx, container, item, cb, &dims),
    };
    let percent = [&s.height, &s.min_height, &s.max_height].into_iter().any(Size::needs_base);
    if let (Some(_), Some(frag)) = (area_h, &item.frag) {
        // The second layout is necessary only if the height of the area changes the result.
        let same = forced.is_none_or(|h| (frag.rect.height - dims.bp_v() - h).abs() < 0.01);
        let same = same && (frag.rect.width - dims.bp_h() - width).abs() < 0.01;
        if same && !percent && !(forced.is_some() && cx.reads_height(b)) {
            return;
        }
    }
    // An item that the height of its area can change gets a second layout with that height. The boxes in it keep
    // the results of this first layout for the second one.
    let keep = area_h.is_none() && (percent || (taller && stretch));
    let mark = cx.abs.len();
    let frag = cx.layout_box_keeping(b, width, cb, forced.into(), keep);
    item.abs = cx.abs.drain(mark..).collect();
    item.frag = Some(frag);
    item.dims = dims;
}

/// The distribution of the tracks, and true if the `auto` tracks stretch. `ltr` is true if the start is the left side.
fn distribution_of(v: Alignment, ltr: bool) -> (Distribution, bool) {
    use AlignKind as K;
    let distribution = match v.kind {
        K::SpaceBetween => Distribution::Between,
        K::SpaceAround => Distribution::Around,
        K::SpaceEvenly => Distribution::Evenly,
        kind => match side_of(kind, true, ltr) {
            Align::End | Align::LastBaseline => Distribution::End,
            Align::Center => Distribution::Center,
            Align::Start | Align::Stretch | Align::Baseline => Distribution::Start,
        },
    };
    (distribution, matches!(v.kind, K::Normal | K::Stretch))
}

/// The min-content and max-content widths of a grid container.
pub fn intrinsic<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox) -> (f32, f32) {
    let style = &b.style;
    // A gap with a percentage of an unknown width is zero.
    let gap = style.column_gap.resolve_positive(0.0);
    let grid = place(b, [None, None], [gap, 0.0], &SubInfo::default());
    let defs = grid.defs(style, COL);
    let mut run = |avail: Avail| {
        let mut tracks = make_tracks(&defs, &grid.collapsed[COL], None, gap);
        let mut spans = Vec::new();
        column_spans(cx, &grid, &tracks, Map::root(grid.count[COL], gap), &mut spans);
        size_tracks(&mut tracks, &spans, avail, false);
        total(&tracks)
    };
    let min = run(Avail::MinContent);
    let max = run(Avail::MaxContent);
    (min, max.max(min))
}

/// The limits of the content-box height of a grid whose height the caller did not decide.
fn height_limits(style: &ComputedStyle, cb: Cb, height: BoxHeight, dims: &Dims) -> (Option<f32>, Option<f32>) {
    let limit = |v: &Size| match height.value() {
        Some(_) => None,
        None => LayoutCx::height_of(style, v, cb.height, dims),
    };
    (limit(&style.min_height), limit(&style.max_height))
}

/// The rows that a grid sizes, and the content-box height of the grid. Each item gets its fragment at the width of
/// its columns `cols`.
fn own_rows<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, grid: &mut Grid<'a>, cols: &AxisGeom, cb: Cb, height: BoxHeight) -> (AxisGeom, f32) {
    let style = &b.style;
    let dims = cx.dims(style, cb.width);
    let definite_h = cx.known_height(style, height, cb.height, &dims);
    let (min_h, max_h) = height_limits(style, cb, height, &dims);
    let row_gap = style.row_gap.resolve_positive(height.base(definite_h).unwrap_or(0.0));
    // Each item gets its fragment at the width of its columns. The height of the fragment sizes the rows.
    let fills = definite_h.is_some() || cx.keeps();
    first_layouts(cx, b, grid, cols, fills);
    // The items of one row with `baseline` alignment move down to the baseline that is the lowest. The items with `last
    // baseline` move up from the end of the row to the last baseline that is the highest.
    for align in [Align::Baseline, Align::LastBaseline] {
        let distance = |item: &Item| {
            let frag = item.frag.as_ref();
            let height = frag.map_or(0.0, |f| f.rect.height);
            let boxed = frag.and_then(|f| f.as_box());
            match align {
                Align::Baseline => item.dims.margin.top + boxed.and_then(|bf| bf.first_baseline).unwrap_or(height),
                _ => item.dims.margin.bottom + height - boxed.and_then(|bf| bf.end_baseline.or(bf.last_baseline)).unwrap_or(height),
            }
        };
        let takes_part = |item: &Item| align_of(style, item.b) == align && item.span[ROW].1 - item.span[ROW].0 == 1 && !item.sub[ROW];
        let mut row_baseline: HashMap<usize, f32> = HashMap::new();
        for item in grid.items.iter().filter(|i| takes_part(i)) {
            let e = row_baseline.entry(item.span[ROW].0).or_insert(f32::NEG_INFINITY);
            *e = e.max(distance(item));
        }
        for item in grid.items.iter_mut().filter(|i| takes_part(i)) {
            item.shim = row_baseline[&item.span[ROW].0] - distance(item);
        }
    }

    // The rows. A contribution reads only the sizing functions of the tracks, so one list is correct for
    // each run of the track sizing.
    let (row_distribution, row_stretch) = distribution_of(style.align_content, true);
    let row_defs = grid.defs(style, ROW);
    let mut spans = Vec::new();
    let probe = make_tracks(&row_defs, &grid.collapsed[ROW], height.base(definite_h), row_gap);
    row_spans(cx, b, grid, cols, &probe, Map::root(grid.count[ROW], row_gap), &mut spans);
    let size_rows = |avail: Avail| {
        let mut rows = make_tracks(&row_defs, &grid.collapsed[ROW], height.base(definite_h), row_gap);
        size_tracks(&mut rows, &spans, avail, row_stretch);
        rows
    };
    let mut rows = match definite_h {
        Some(h) => size_rows(Avail::Definite(h)),
        None => size_rows(Avail::MaxContent),
    };
    if definite_h.is_none() {
        // `min-height` and `max-height` make the height definite when the content does not fit them.
        let sum = total(&rows);
        let max = max_h.filter(|m| sum > *m);
        let min = min_h.filter(|m| sum < *m);
        if let Some(h) = max.or(min) {
            rows = size_rows(Avail::Definite(h.max(min_h.unwrap_or(0.0))));
        }
    }
    // The percentages of the rows and of the gap read the height that the rows gave to the container (CSS Grid
    // Layout 1, section 7.2.1).
    let percent = percent_rows(style) || style.row_gap.has_percent();
    let mut row_gap = row_gap;
    let content_h = definite_h.unwrap_or_else(|| cx.content_height(b, height, total(&rows), cb.height, &dims));
    if height.base(definite_h).is_none() && percent {
        row_gap = style.row_gap.resolve_positive(content_h);
        rows = make_tracks(&row_defs, &grid.collapsed[ROW], Some(content_h), row_gap);
        size_tracks(&mut rows, &spans, Avail::Definite(content_h), row_stretch);
    }
    (AxisGeom::own(positions(&rows, content_h, row_distribution, style.align_content.safe == Some(true)), row_gap), content_h)
}

/// The items in the order of `reading-flow`.
fn reading_order(b: &LayoutBox, grid: &Grid) -> Vec<NodeId> {
    let place: HashMap<*const LayoutBox, usize> = b.children.iter().enumerate().map(|(i, c)| (std::ptr::from_ref(c), i)).collect();
    let mut items: Vec<&Item> = grid.items.iter().collect();
    items.sort_by_key(|i| {
        let (column, row) = (i.span[COL].0, i.span[ROW].0);
        let cell = match b.style.reading_flow {
            ReadingFlow::GridRows => (row, column),
            ReadingFlow::GridColumns => (column, row),
            _ => (0, 0),
        };
        (cell, i.b.style.order, place.get(&std::ptr::from_ref(i.b)).copied())
    });
    items.into_iter().filter_map(|i| i.b.item_node()).collect()
}

pub fn layout<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, content_w: f32, cb: Cb, height: BoxHeight) -> Fragment {
    let style = &b.style;
    let dims = cx.dims(style, cb.width);
    // What the box gets as a subgrid. Only a grid item of a grid has it: for another box, `subgrid` is `none`.
    let mut sub = cx.subgrid(b);
    for (axis, slot) in sub.iter_mut().enumerate() {
        if !is_subgrid(template(style, axis)) {
            *slot = None;
        }
    }
    let definite_h = cx.known_height(style, height, cb.height, &dims);
    let max_h = height_limits(style, cb, height, &dims).1;
    let col_gap = style.column_gap.resolve_positive(content_w);
    let row_gap = style.row_gap.resolve_positive(height.base(definite_h).unwrap_or(0.0));
    let mut grid = place(b, [Some(content_w), definite_h.or(max_h)], [col_gap, row_gap], &sub);

    // The columns.
    let mut cols = columns(cx, b, &grid, content_w, &sub);

    let (rows, content_h) = if let Some(sa) = &sub[ROW] {
        // The rows of the parent. The parent gave the height.
        let content_h = height.value().unwrap_or_else(|| sa.tracks.last().map_or(0.0, |t| (t.0 + t.1).max(0.0)));
        let rows = AxisGeom::of_subgrid(sa, &style.row_gap, content_h);
        (rows, content_h)
    } else {
        let mut result = own_rows(cx, b, &mut grid, &cols, cb, height);
        if sub[COL].is_none() && set_area_heights(cx, style, &mut grid, &result.0.pos) {
            let again = own_columns(cx, b, &grid, content_w);
            if again.pos.iter().zip(&cols.pos).any(|(a, b)| (a.0 - b.0).abs() > 0.01 || (a.1 - b.1).abs() > 0.01) {
                cols = again;
                result = own_rows(cx, b, &mut grid, &cols, cb, height);
            }
        }
        result
    };
    let (col_pos, row_pos) = (&cols.pos, &rows.pos);

    let mut frag = cx.make_box(b, GSize::new(content_w, content_h), &dims, "grid");
    let (ox, oy) = (dims.content_x(), dims.content_y());

    // The positioned children. A child with a grid position has its grid area as its containing block, if the
    // grid is its containing block.
    let container = cx.abs_container(b);
    let abs_rtl = style.direction == Direction::Rtl;
    let mut anchored = Vec::new();
    for c in b.children.iter().filter(|c| c.is_out_of_flow()) {
        let cs = &c.style;
        let lines = [(&cs.grid_column_start, &cs.grid_column_end), (&cs.grid_row_start, &cs.grid_row_end)];
        let no_position = lines.iter().all(|(s, e)| **s == GridLine::Auto && **e == GridLine::Auto);
        let contained = match container {
            Some(fixed) => fixed || cs.position != Position::Fixed,
            None => false,
        };
        if no_position || !contained || cx.is_measuring() {
            let anchor = anchor_of(style, c, abs_rtl);
            // The area is the content box, or the padding box if the grid is the containing block.
            let p = if contained { dims.padding } else { Edges::default() };
            let (x, y) = (ox - p.left + anchor.0 * (content_w + p.horizontal()), oy - p.top + anchor.1 * (content_h + p.vertical()));
            cx.push_abs_at(c, Point::new(x, y), anchor);
            continue;
        }
        let mut edges = [(0.0f32, 0.0f32); 2];
        for axis in 0..2 {
            let pos = if axis == COL { col_pos } else { row_pos };
            // The column lines of a grid from right to left go from the right edge.
            let (pad_start, pad_end, size) = if axis == COL && abs_rtl {
                (dims.padding.right, dims.padding.left, content_w)
            } else if axis == COL {
                (dims.padding.left, dims.padding.right, content_w)
            } else {
                (dims.padding.top, dims.padding.bottom, content_h)
            };
            // A line that is `auto` or not in the grid is the padding edge of the container.
            let index = |line: &GridLine, suffix: &str| {
                let i = grid.explicit[axis].line(line, suffix)? + grid.offset[axis] as i32;
                (0..=grid.count[axis] as i32).contains(&i).then_some(i as usize)
            };
            let start = match index(lines[axis].0, "-start") {
                Some(i) if i < pos.len() => pos[i].0,
                Some(_) => pos.last().map_or(0.0, |p| p.0 + p.1),
                None => -pad_start,
            };
            let end = match index(lines[axis].1, "-end") {
                Some(0) => pos.first().map_or(0.0, |p| p.0),
                Some(i) => pos[i - 1].0 + pos[i - 1].1,
                None => size + pad_end,
            };
            edges[axis] = (start, (end - start).max(0.0));
        }
        let col_start = if abs_rtl { content_w - edges[COL].0 - edges[COL].1 } else { edges[COL].0 };
        let rect = Rect::new(ox + col_start, oy + edges[ROW].0, edges[COL].1, edges[ROW].1);
        let anchor = anchor_of(style, c, abs_rtl);
        let static_pos = Point::new(rect.x + anchor.0 * rect.width, rect.y + anchor.1 * rect.height);
        if super::anchor::is_anchored(c) {
            // An item of the grid can be its anchor.
            anchored.push((c, rect, static_pos, anchor));
            continue;
        }
        let child = cx.layout_abs_in(c, &frag, rect, static_pos, anchor);
        frag.children.push(child);
    }

    let mut first_baseline: Option<((usize, usize), f32)> = None;
    let mut end_baseline: Option<((usize, usize), f32)> = None;
    // The column lines of a grid from right to left go from the right edge of the content box.
    let rtl = style.direction == Direction::Rtl;
    let reading = matches!(style.reading_flow, ReadingFlow::GridRows | ReadingFlow::GridColumns | ReadingFlow::GridOrder);
    if style.rules.shows() || reading {
        let items: Vec<_> = grid.items.iter().map(|i| [i.span[COL], i.span[ROW]]).collect();
        let mut gaps = if style.rules.shows() { Gaps::grid([col_pos, row_pos], &items) } else { Gaps::default() };
        gaps.mirror = rtl.then_some(content_w);
        if reading {
            gaps.reading = reading_order(b, &grid);
        }
        frag.children.extend(gaps.fragment(cx, ox, oy));
    }
    for mut item in std::mem::take(&mut grid.items) {
        let (mut ax, aw) = area(col_pos, item.span[COL]);
        if rtl {
            ax = content_w - ax - aw;
        }
        let (ay, ah) = area(row_pos, item.span[ROW]);
        if item.sub[COL] || item.sub[ROW] {
            give_tracks(cx, &grid, &item, &cols, Some(&rows));
        }
        layout_item(cx, style, &mut item, aw, Some(ah), false);
        let Some(mut f) = item.frag.take() else { continue };
        let cs = &item.b.style;
        let m = item.dims.margin;
        let place = |free: f32, auto_start: bool, auto_end: bool, margin_start: f32, align: &dyn Fn(f32) -> Align| match (auto_start, auto_end) {
            (true, true) => free.max(0.0) / 2.0,
            (true, false) => free.max(0.0),
            (false, true) => margin_start,
            (false, false) => match align(free) {
                Align::End | Align::LastBaseline => free + margin_start,
                Align::Center => free / 2.0 + margin_start,
                _ => margin_start,
            },
        };
        let x = if rtl {
            let from_right = place(
                aw - f.rect.width - m.horizontal(),
                cs.margin_right.is_auto(),
                cs.margin_left.is_auto(),
                m.right,
                &|free| justify_in(style, item.b, free),
            );
            aw - f.rect.width - from_right
        } else {
            place(aw - f.rect.width - m.horizontal(), cs.margin_left.is_auto(), cs.margin_right.is_auto(), m.left, &|free| justify_in(style, item.b, free))
        };
        let shim = if align_of(style, item.b) == Align::LastBaseline { -item.shim } else { item.shim };
        let y = shim
            + place(
                ah - f.rect.height - m.vertical(),
                cs.margin_top.is_auto(),
                cs.margin_bottom.is_auto(),
                m.top,
                &|free| align_in(style, item.b, free),
            );
        let (w, h) = (f.rect.width, f.rect.height);
        if let Some(bf) = f.as_box_mut() {
            // The used values of the `auto` margins.
            let take = |free: f32, start: bool, end: bool| {
                let each = free.max(0.0) / if start && end { 2.0 } else { 1.0 };
                (if start { each } else { 0.0 }, if end { each } else { 0.0 })
            };
            let (left, right) = take(aw - w - m.horizontal(), cs.margin_left.is_auto(), cs.margin_right.is_auto());
            let (top, bottom) = take(ah - h - m.vertical(), cs.margin_top.is_auto(), cs.margin_bottom.is_auto());
            bf.margin = Edges { top: m.top + top, right: m.right + right, bottom: m.bottom + bottom, left: m.left + left };
        }
        let (rx, ry) = cx.relative(&mut f, cs, Cb { width: aw, height: Some(ah) }, rtl);
        f.rect.x = ox + ax + x + rx;
        f.rect.y = oy + ay + y + ry;
        // The baseline of the container is the baseline of the first item of the first row.
        let key = (item.span[ROW].0, item.span[COL].0);
        if first_baseline.is_none_or(|(k, _)| key < k) {
            // An item without a baseline has its baseline at its bottom border edge.
            first_baseline = Some((key, f.rect.y + f.as_box().and_then(|bf| bf.first_baseline).unwrap_or(f.rect.height)));
        }
        let key = (item.span[ROW].1, item.span[COL].1);
        if end_baseline.is_none_or(|(k, _)| key > k) {
            end_baseline = Some((key, f.rect.y + f.as_box().and_then(|bf| bf.end_baseline.or(bf.last_baseline)).unwrap_or(f.rect.height)));
        }
        for mut e in item.abs {
            e.pos.x += f.rect.x;
            e.pos.y += f.rect.y;
            cx.abs.push(e);
        }
        frag.children.push(f);
    }
    for (c, rect, static_pos, anchor) in anchored {
        let child = cx.layout_abs_in(c, &frag, rect, static_pos, anchor);
        frag.children.push(child);
    }
    if let Some(bf) = frag.as_box_mut() {
        bf.first_baseline = first_baseline.map(|(_, v)| v);
        bf.last_baseline = bf.first_baseline;
        bf.end_baseline = end_baseline.map(|(_, v)| v);
        // The tracks are the content that has the padding at its end, not the items.
        let end = |pos: &[(f32, f32)]| pos.last().map_or(0.0, |p| p.0 + p.1);
        bf.flow_end = (end(col_pos), end(row_pos));
        if !cx.is_measuring() {
            let tracks = [(COL, &cols), (ROW, &rows)].map(|(axis, geom)| GridTracks {
                subgrid: sub[axis].is_some(),
                sizes: geom.raw.iter().map(|t| t.1).collect(),
                names: match sub[axis] {
                    Some(_) => subgrid_names(template(style, axis), grid.count[axis] + 1),
                    None => (0..=grid.count[axis]).map(|line| grid.template_names(style, axis, line)).collect(),
                },
            });
            let bytes = |t: &GridTracks| t.sizes.len() * 4 + t.names.iter().map(|n| 24 + n.iter().map(|s| 24 + s.len()).sum::<usize>()).sum::<usize>();
            super::meter::add(tracks.iter().map(bytes).sum());
            bf.tracks = Some(Rc::new(tracks));
        }
    }
    frag
}
