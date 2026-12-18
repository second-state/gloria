//! The min-content and max-content widths of an inline formatting context from one list of units. Without this,
//! `LayoutCx::flow_intrinsic` lays out the lines two times: one time at the width 0 and one time at an infinite
//! width. Each layout makes the units again and builds the fragments of each line, but the result is only the
//! width of the widest line.
//!
//! `lines` breaks the lines as the loop of `layout_inline` does, and `line_width` adds the widths of a line as
//! `build_line` does: change the three together. Content that needs more rules (floats, tabs, soft hyphens, ruby,
//! `::first-line`, cloned inline boxes, hanging punctuation, `text-autospace`, the spaces of `break-spaces`) gets the
//! two layouts. Content with the breaks of `overflow-wrap: anywhere` gets the layout at the width 0 only: these breaks
//! cut words, but only on a line that is too narrow. The test `the_intrinsic_widths_of_inline_content_are_the_widths_of_the_lines`
//! in `tests/layout_time.rs` compares the two ways.

use super::first::{self, Prepared};
use super::super::tree::LayoutBox;
use super::super::{Cb, LayoutCx};
use super::{closing_edges, layout_inline, layout_prepared, IBox, Run, Unit, TAB};
use super::super::float::FloatCtx;
use crate::geom::Point;
use crate::style::*;

/// The min-content and max-content widths of the inline content of `b`, a block container whose content-box height
/// is `height`, if it is definite. The caller counts the layout as one that finds an intrinsic width (`sizing`).
pub(in crate::layout) fn widths<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, height: Option<f32>) -> (f32, f32) {
    let mut floats = FloatCtx::new();
    let min = if b.line.is_some() || b.style.display == Display::RubyText {
        layout_inline(cx, b, 0.0, height, &mut floats, Point::default())
    } else {
        // The units of the layout at the width 0: an atomic inline has its min-content layout in them.
        let abs_mark = cx.abs.len();
        let prepared = first::prepare(cx, b, 0.0, Cb { width: 0.0, height }, false, None);
        match from_units(cx, b, height, &prepared) {
            Some((Some(min), max)) => {
                // The units go away with this function.
                super::super::meter::sub(prepared.bytes);
                return (min, max);
            }
            Some((None, max)) => {
                let min = layout_prepared(cx, b, 0.0, height, &mut floats, Point::default(), (prepared, abs_mark));
                return (min.max_line_width, max);
            }
            None => layout_prepared(cx, b, 0.0, height, &mut floats, Point::default(), (prepared, abs_mark)),
        }
    };
    // The content needs the two layouts of its lines.
    let mut floats = FloatCtx::new();
    let max = layout_inline(cx, b, f32::INFINITY, height, &mut floats, Point::default());
    (min.max_line_width, max.max_line_width)
}

/// The min-content and the max-content widths from the units of the layout at the width 0, without lines. `None`: the
/// content needs the layouts of its lines. A min-content width of `None`: the content needs the layout at the width 0.
fn from_units<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, height: Option<f32>, prepared: &Prepared<'a>) -> Option<(Option<f32>, f32)> {
    let Prepared { units, runs, boxes, pairs, .. } = prepared;
    if !pairs.is_empty() || boxes.iter().any(IBox::clones) || !runs.iter().all(plain_run) || !units.iter().all(plain_unit) {
        return None;
    }
    let mut narrow = Vec::new();
    let mut wide = Vec::new();
    for u in units {
        let Unit::Atomic { b: ab, frag, dims, .. } = u else { continue };
        let width = frag.as_ref().map_or(0.0, |f| f.rect.width);
        // The layout at an infinite width. It is the layout of the unit if the two have the same width.
        let cb = cx.in_cell(ab, Cb { width: 0.0, height });
        let w = cx.shrink_width(ab, cb, f32::INFINITY);
        let wide_width = if frag.is_some() && cx.shrink_width(ab, cb, 0.0).to_bits() == w.to_bits() { width } else { cx.layout_box(ab, w, cb, None).rect.width };
        narrow.push(width + dims.margin.horizontal());
        wide.push(wide_width + dims.margin.horizontal());
    }
    let anywhere = runs.iter().any(|r| r.break_anywhere && r.anywhere_min);
    let min = (!anywhere).then(|| lines(units, runs, boxes, &b.style, 0.0, &narrow));
    Some((min, lines(units, runs, boxes, &b.style, f32::INFINITY, &wide)))
}

/// True if the text of a run needs no rule that `lines` does not have.
fn plain_run(r: &Run) -> bool {
    r.style.inherited.text.hanging == HangingPunctuation::NONE
}

/// True if `lines` and `line_width` handle the unit.
fn plain_unit(u: &Unit) -> bool {
    match u {
        Unit::Word { shy, .. } => !shy,
        Unit::Space { text, solid, .. } => !solid && text != TAB,
        Unit::Raw { .. } | Unit::Newline(..) | Unit::Open(_) | Unit::Close(_) | Unit::Atomic { .. } | Unit::Abs(_) => true,
        Unit::Float(_) | Unit::Done | Unit::PairOpen(..) | Unit::PairClose(_) | Unit::Soft(_) | Unit::Gap { .. } => false,
    }
}

/// The width of the widest line of the content in lines with the room `avail`: 0 for the min-content width, infinite for
/// the max-content width. `atoms` has the width of the margin box of each atomic inline, in the order of the units.
fn lines(units: &[Unit], runs: &[Run], boxes: &[IBox], style: &ComputedStyle, avail: f32, atoms: &[f32]) -> f32 {
    // The index of each unit in `atoms`.
    let mut atom_at = Vec::with_capacity(units.len());
    let mut n = 0;
    for u in units {
        atom_at.push(n);
        n += usize::from(matches!(u, Unit::Atomic { .. }));
    }
    let width_of = |j: usize| match &units[j] {
        Unit::Word { width, .. } => *width,
        Unit::Atomic { .. } => atoms.get(atom_at[j]).copied().unwrap_or(0.0),
        _ => 0.0,
    };
    let indent = &style.inherited.text.indent;
    // The containing block has the width 0 in the two layouts: a percentage is 0.
    let indent_of = |named: bool| if named != indent.hanging { indent.length.resolve(0.0) } else { 0.0 };
    let (mut i, mut first_line, mut after_forced, mut widest) = (0, true, false, 0.0f32);
    while i < units.len() && !super::super::meter::over() {
        let indent = indent_of(first_line || (after_forced && indent.each_line));
        let mut w = indent;
        let (mut end, mut last_break, mut has_content, mut forced) = (units.len(), None, false, false);
        let mut j = i;
        while j < units.len() {
            match &units[j] {
                Unit::Newline(..) => {
                    end = j + 1;
                    // The inline boxes that end at the break end on its line.
                    while let Some(Unit::Close(_)) = units.get(end) {
                        end += 1;
                    }
                    forced = true;
                    break;
                }
                Unit::Open(k) => w += boxes[*k].open_room(),
                Unit::Close(k) => w += boxes[*k].close_room(),
                Unit::Space { width, collapsible, .. } => {
                    if has_content || !*collapsible {
                        w += *width;
                    }
                }
                Unit::Word { break_before, .. } | Unit::Atomic { break_before, .. } => {
                    let uw = width_of(j);
                    if *break_before && has_content {
                        // The line can end before this unit. The inline boxes that open here go to the next line.
                        let mut bj = j;
                        while bj > i && matches!(units[bj - 1], Unit::Open(_)) {
                            bj -= 1;
                        }
                        last_break = Some(bj);
                    }
                    if w + uw + closing_edges(units, boxes, j) > avail + 0.01 && has_content {
                        if let Some(bj) = last_break {
                            end = bj;
                            break;
                        }
                    }
                    w += uw;
                    has_content = true;
                }
                _ => {}
            }
            j += 1;
        }
        if end <= i {
            // The line must use one unit or more, or the loop does not end.
            end = i + 1;
        }
        let ends_paragraph = forced || end >= units.len();
        // `text-indent` takes room from the line.
        if let Some(content) = line_width(units, runs, boxes, (i, end), forced, ends_paragraph, avail - indent, &width_of) {
            widest = widest.max(content + indent);
            first_line = false;
        }
        i = end;
        after_forced = forced;
    }
    widest
}

/// The width of the content of the line with the units `start..end`, as `build_line` adds it. `None`: the line has no
/// content, no edges, and no forced line break, so it has no box. `forced` is true if a forced line break ends the
/// line, and `last` is true if the line ends a paragraph. `avail` is the room of the line.
#[allow(clippy::too_many_arguments)]
fn line_width(units: &[Unit], runs: &[Run], boxes: &[IBox], (start, end): (usize, usize), forced: bool, last: bool, avail: f32, width_of: &dyn Fn(usize) -> f32) -> Option<f32> {
    let mut last_content = None;
    let mut has_edges = false;
    for (idx, u) in units[start..end].iter().enumerate() {
        match u {
            Unit::Word { .. } | Unit::Atomic { .. } | Unit::Space { collapsible: false, .. } => last_content = Some(start + idx),
            Unit::Open(k) => has_edges |= boxes[*k].start_edge() != 0.0,
            Unit::Close(k) => has_edges |= boxes[*k].end_edge() != 0.0,
            _ => {}
        }
    }
    if last_content.is_none() && !has_edges && !forced {
        return None;
    }
    // The preserved spaces at the end of the line hang. A border or a padding between a space and the end of the line
    // stops them.
    let mut hang_from = usize::MAX;
    for (idx, u) in units[start..end].iter().enumerate().rev() {
        match u {
            Unit::Space { collapsible: true, .. } | Unit::Abs(_) | Unit::Raw { .. } | Unit::Newline(..) => {}
            Unit::Space { run, .. } if runs[*run].wrap => hang_from = start + idx,
            Unit::Open(k) | Unit::Close(k) if boxes[*k].dims.bp_h() == 0.0 => {}
            _ => break,
        }
    }
    let (mut content, mut hang, mut seen) = (0.0f32, 0.0f32, false);
    for (idx, u) in units[start..end].iter().enumerate() {
        let idx = start + idx;
        match u {
            Unit::Word { .. } | Unit::Atomic { .. } => {
                content += width_of(idx);
                seen = true;
            }
            Unit::Space { width, collapsible, .. } if !*collapsible || (seen && last_content.is_some_and(|l| idx < l)) => {
                if idx >= hang_from {
                    hang += width;
                } else {
                    content += width;
                }
            }
            Unit::Open(k) => content += boxes[*k].open_room(),
            Unit::Close(k) => content += boxes[*k].close_room(),
            _ => {}
        }
    }
    // Before a forced line break and at the end of the block, the spaces hang only if they do not fit.
    if last {
        content += hang.min((avail - content).max(0.0));
    }
    Some(content)
}
