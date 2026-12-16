//! `line-clamp` (CSS Overflow 4, section 5) and `-webkit-line-clamp`: a block container ends after a number of lines,
//! and its last line ends with an ellipsis. The function runs after the layout of the content.

use super::block::{establishes_bfc, Flow, Margin};
use super::fragment::{BoxContent, FragKind, Fragment};
use super::inline::put_ellipsis;
use super::tree::LayoutBox;
use super::LayoutCx;
use crate::style::*;
use std::rc::Rc;

/// True if the lines in the fragment are lines of the formatting context of the block container around it.
fn shares_context(f: &Fragment) -> bool {
    let Some(b) = f.as_box() else { return false };
    let s = &b.style;
    b.role == "block"
        && !b.inline
        && b.content == BoxContent::None
        && !s.clips_overflow()
        && !s.is_multicol()
        && !matches!(s.display, Display::FlowRoot | Display::InlineBlock)
        && s.clamp().is_none()
}

/// The place of the line with the number `lines`: the index of each fragment on the way to it. `None`: no line or
/// box with a height is after it.
fn find(fragments: &[Fragment], lines: usize) -> Option<Vec<usize>> {
    // The lists of fragments in work, and the next index in each.
    let mut stack: Vec<(&[Fragment], usize)> = vec![(fragments, 0)];
    let (mut count, mut found) = (0, None);
    while let Some((list, next)) = stack.last_mut() {
        let Some(f) = list.get(*next) else {
            stack.pop();
            continue;
        };
        *next += 1;
        if f.as_box().is_some_and(|b| b.style.is_floating() || b.style.is_out_of_flow()) {
            continue;
        }
        if shares_context(f) {
            stack.push((&f.children, 0));
        } else if f.rect.height > 0.0 {
            if found.is_some() {
                return found;
            }
            if matches!(f.kind, FragKind::Line) {
                count += 1;
                if count == lines {
                    found = Some(stack.iter().map(|(_, next)| next - 1).collect());
                }
            }
        }
    }
    None
}

/// Ends the content of `b` after `lines` lines, if it has more. The content after them shows only if it overflows the
/// box, and `hides` removes it.
pub fn apply(cx: &mut LayoutCx, b: &LayoutBox, flow: &mut Flow, lines: usize, hides: bool) {
    debug_assert!(establishes_bfc(b));
    let Some(path) = find(&flow.fragments, lines) else { return };
    // The bottom edges of the boxes on the way to the line, from the innermost box: each box with an automatic height
    // ends after the line.
    let mut list = &mut flow.fragments;
    let mut style: Rc<ComputedStyle> = b.style.clone();
    // For each box: the place of its top edge, its space below the content, and its height if it keeps it.
    let mut boxes: Vec<(f32, f32, Option<f32>)> = Vec::new();
    let Some((&last, outer)) = path.split_last() else { return };
    for &i in outer {
        if hides {
            list.truncate(i + 1);
        }
        let f = &mut list[i];
        let Some(bf) = f.as_box() else { return };
        let keeps = !bf.style.height.is_auto() || !matches!(bf.style.min_height, Size::Auto);
        boxes.push((f.rect.y, bf.padding.bottom + bf.border.bottom, keeps.then_some(f.rect.height)));
        style = bf.style.clone();
        list = &mut f.children;
    }
    if hides {
        list.truncate(last + 1);
    }
    let line = &mut list[last];
    let baseline = put_ellipsis(cx, &style, line);
    let mut bottom = line.rect.bottom();
    if flow.trims_end && boxes.iter().all(|b| b.1 == 0.0) {
        bottom = line.rect.y + baseline + cx.text_edges(&style).1;
    }
    let mut heights = Vec::new();
    for (y, below, keeps) in boxes.iter().rev() {
        let height = keeps.unwrap_or(bottom + below);
        heights.push(height);
        bottom = y + height;
    }
    let mut list = &mut flow.fragments;
    let mut top = 0.0;
    for (&i, height) in outer.iter().zip(heights.into_iter().rev()) {
        let f = &mut list[i];
        f.rect.height = height;
        top += f.rect.y;
        list = &mut f.children;
    }
    flow.last_baseline = Some(top + list[last].rect.y + baseline);
    flow.height = bottom;
    flow.bottom_margin = Margin::default();
    flow.clamped = true;
}
