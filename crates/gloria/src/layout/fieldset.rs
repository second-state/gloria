//! The layout of a `fieldset` with a rendered legend (HTML Standard, section 15.3.13).
//!
//! The tree builder gives such a box two children (`tree::Fieldset::Legend`): the legend, and an anonymous box with
//! the other content, which is a flex container or a grid if the `fieldset` is one. The legend is in the border at
//! the block start. The space of that border grows to the height of the legend, and the fragment has the space as its
//! border width. The paint draws the border in the middle of the legend, with a gap (`paint::build`).

use super::fragment::{BoxContent, Fragment};
use super::tree::{BoxKind, LayoutBox};
use super::{BoxHeight, Cb, LayoutCx};
use crate::geom::{Rect, Size as GSize};
use crate::style::*;

/// Lays out the box. The fragment is at (0, 0). `LayoutCx::layout_box_now` is in each level of a deep tree: this
/// function stays out of its frame.
#[inline(never)]
pub(super) fn layout<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, content_w: f32, cb: Cb, box_height: BoxHeight) -> Fragment {
    let style = &b.style;
    let (legend, content) = (&b.children[0], &b.children[1]);
    let mut dims = cx.dims(style, cb.width);
    let inner_cb = Cb { width: content_w, height: cx.base_through(b, cb.height, &dims) };

    // The legend shrinks to fit the content box of the `fieldset`.
    let mark = cx.abs.len();
    let margin = cx.dims(&legend.style, content_w).margin;
    let mut top = cx.layout_shrink(legend, inner_cb, content_w);
    let free = (content_w - top.rect.width - margin.horizontal()).max(0.0);
    let rtl = style.direction == Direction::Rtl;
    let before = match (legend.style.margin_left.is_auto(), legend.style.margin_right.is_auto()) {
        (true, true) => free / 2.0,
        (true, false) => free,
        (false, true) => 0.0,
        (false, false) => match legend.style.justify_self.used(free) {
            AlignKind::Center | AlignKind::AnchorCenter => free / 2.0,
            AlignKind::Left => 0.0,
            AlignKind::Right => free,
            AlignKind::End | AlignKind::SelfEnd | AlignKind::FlowEnd | AlignKind::LastBaseline => if rtl { 0.0 } else { free },
            _ => if rtl { content_w - top.rect.width - margin.horizontal() } else { 0.0 },
        },
    };
    // The middle of the legend is at the middle of the border, and the legend does not go out of the box. The top
    // margin has no effect, as in the other engines.
    let at = Rect::new(dims.content_x() + before + margin.left, ((dims.border.top - top.rect.height) / 2.0).max(0.0), top.rect.width, top.rect.height);
    let (rx, ry) = cx.relative_offset(&legend.style, inner_cb, rtl);
    (top.rect.x, top.rect.y) = (at.x + rx, at.y + ry);
    cx.shift_abs(mark, top.rect.x, top.rect.y);
    let space = dims.border.top.max(at.bottom() + margin.bottom);
    let extra = space - dims.border.top;

    // The part of the legend that is not in the border takes its space from a height that the style gives.
    let height = cx.known_height(style, box_height, cb.height, &dims);
    let mark = cx.abs.len();
    let mut body = cx.layout_box(content, content_w, inner_cb, height.map(|h| (h - extra).max(0.0)));
    let used = match height {
        Some(h) => (h - extra).max(0.0),
        None => (cx.content_height(b, box_height, body.rect.height + extra, cb.height, &dims) - extra).max(0.0),
    };
    if used > body.rect.height && content.kind != BoxKind::Block {
        // `min-height` makes the box higher: a flex container and a grid align their content in the new height.
        cx.abs.truncate(mark);
        body = cx.layout_box(content, content_w, inner_cb, Some(used));
    }
    // With size containment the legend does not make the box higher.
    let height = cx.contained(b).1.map(|_| cx.content_height(b, box_height, 0.0, cb.height, &dims) + dims.bp_v()).filter(|_| height.is_none());
    dims.border.top = space;
    (body.rect.x, body.rect.y) = (dims.content_x(), dims.content_y());
    cx.shift_abs(mark, body.rect.x, body.rect.y);

    let mut frag = cx.make_box(b, GSize::new(content_w, used), &dims, "fieldset");
    frag.rect.height = height.unwrap_or(frag.rect.height);
    if let Some(bf) = frag.as_box_mut() {
        bf.content = BoxContent::Fieldset(at);
        let inner = body.as_box();
        bf.first_baseline = inner.and_then(|i| i.first_baseline).map(|v| v + body.rect.y);
        bf.last_baseline = inner.and_then(|i| i.last_baseline).map(|v| v + body.rect.y);
    }
    frag.children = vec![top, body];
    frag
}
