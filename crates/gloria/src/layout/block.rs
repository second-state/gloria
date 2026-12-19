//! Block layout: block formatting contexts, margin collapsing, and the place of floats.

use super::float::FloatCtx;
use super::fragment::{BoxContent, FragKind, Fragment, TextFrag};
use super::marker;
use super::tree::{BoxKind, Control, Fieldset, LayoutBox, Marker};
use super::trim::Trim;
use super::{inline, BoxHeight, Cb, Dims, LayoutCx};
use crate::geom::{Point, Rect, Size as GSize};
use crate::style::*;

/// A set of margins that collapse: the largest positive one and the most negative one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Margin {
    pos: f32,
    neg: f32,
    /// The largest positive margin that can go away in quirks mode (`super::quirks`).
    quirk: f32,
}

impl Margin {
    pub fn of(v: f32) -> Margin {
        if v >= 0.0 {
            Margin { pos: v, ..Margin::default() }
        } else {
            Margin { neg: v, ..Margin::default() }
        }
    }
    pub(super) fn quirky(v: f32) -> Margin {
        if v >= 0.0 { Margin { quirk: v, ..Margin::default() } } else { Margin::of(v) }
    }
    /// The margins without the ones that can go away.
    pub(super) fn solid(self) -> Margin {
        Margin { quirk: 0.0, ..self }
    }
    pub fn merge(&mut self, o: Margin) {
        self.pos = self.pos.max(o.pos);
        self.neg = self.neg.min(o.neg);
        self.quirk = self.quirk.max(o.quirk);
    }
    pub fn value(&self) -> f32 {
        self.pos.max(self.quirk) + self.neg
    }
}

/// The result of the layout of the content of a block container.
#[derive(Default)]
pub struct Flow {
    /// The fragments. The positions are relative to the content box.
    pub fragments: Vec<Fragment>,
    pub height: f32,
    /// The margin at the bottom that collapses with the bottom margin of the container.
    pub bottom_margin: Margin,
    /// The baselines, relative to the top of the content box.
    pub first_baseline: Option<f32>,
    pub last_baseline: Option<f32>,
    /// The baseline of the last row of the last child, if it is not `last_baseline` (`BoxFrag::end_baseline`).
    pub end_baseline: Option<f32>,
    /// The width of the widest line (inline content only).
    pub max_line_width: f32,
    /// A child without a size has clearance: its place does not change with the margin of the box, so the margins
    /// of the box do not collapse through it.
    pub cleared: bool,
    /// `line-clamp` gave the height (`super::clamp`): the floats do not make the box higher.
    pub clamped: bool,
    /// The last line has the trim of `text-box-trim`.
    pub trims_end: bool,
}

/// A block-level box after layout, at its position in the content box of its container.
pub struct Placed {
    pub fragment: Fragment,
    pub bottom_margin: Margin,
    /// True if the top and bottom margins of the box collapse through it.
    pub through: bool,
}

/// True if a block box makes a new block formatting context. The margins of the root element do not collapse (CSS 2.2,
/// section 8.3.1).
pub fn establishes_bfc(b: &LayoutBox) -> bool {
    let s = &b.style;
    b.kind != BoxKind::Block
        || s.is_root
        || s.scrolls()
        || s.containment(false).has(Contain::LAYOUT | Contain::PAINT)
        || b.control.is_some()
        || b.fieldset != Fieldset::No
        || matches!(s.display, Display::FlowRoot | Display::InlineBlock | Display::TableCell | Display::TableCaption | Display::RubyText)
        || s.is_floating()
        || s.is_out_of_flow()
        || s.is_multicol()
        || s.column_span == ColumnSpan::All
        || crate::css::container::contains(s)
        || s.clamp().is_some()
}

/// The side of a float as a bit: 1 is the left side, and 2 is the right side.
pub(super) fn side_bit(side: Float) -> u8 {
    if side == Float::Right { 2 } else { 1 }
}

/// The sides that `clear` names, as bits.
fn clear_bits(clear: Clear) -> u8 {
    match clear {
        Clear::None => 0,
        Clear::Left => 1,
        Clear::Right => 2,
        Clear::Both => 3,
        // `clear_side` gives no flow-relative side.
        Clear::InlineStart | Clear::InlineEnd => 0,
    }
}

impl<'a> LayoutCx<'a> {
    /// The content-box width of an in-flow block box. `available` is the width between the floats for a box with `width: auto` or
    /// `stretch`.
    fn flow_width(&mut self, b: &'a LayoutBox, cb: Cb, available: f32, dims: &Dims) -> f32 {
        let style = &b.style;
        let w = match (&b.kind, &style.width) {
            (BoxKind::Replaced(r), _) => return self.replaced_size(b, r, cb, dims).width,
            (BoxKind::Table, _) => return self.auto_or_specified_width(b, cb, available, dims),
            (BoxKind::Orthogonal, _) if !super::parallel(b) => return self.auto_or_specified_width(b, cb, available, dims),
            // A form control has its own width, also with `display: block`.
            (_, Size::Auto) if b.control.is_some() => return self.auto_or_specified_width(b, cb, available, dims),
            // A definite height and `aspect-ratio` give the width.
            (_, Size::Auto) if self.ratio_width(style, cb.height, dims).is_some() => return self.auto_or_specified_width(b, cb, available, dims),
            (_, Size::Auto) => self.limit_by_ratio(style, available - dims.margin.horizontal() - dims.bp_h(), cb.height, dims),
            (_, Size::Stretch) => available - dims.margin.horizontal() - dims.bp_h(),
            // `calc-size(auto, ...)`: `size` is the width that `auto` gives.
            (_, Size::Calc(c)) if c.basis == SizeBasis::Auto && b.control.is_none() => {
                let fill = (available - dims.margin.horizontal() - dims.bp_h()).max(0.0);
                c.used(fill, Some(cb.width), dims.bp_h(), style.box_sizing)
            }
            (_, w) if w.is_given() => self.definite_width(style, cb.width, dims).unwrap_or(0.0),
            _ => return self.auto_or_specified_width(b, cb, available, dims),
        };
        self.clamp_width(b, w.max(0.0), cb.width, dims)
    }

    /// True if the box has no content and no size, so that its margins collapse through it.
    fn collapses_through(&self, b: &LayoutBox, cb_width: f32) -> bool {
        let key = (b as *const LayoutBox, cb_width.to_bits());
        if let Some(v) = self.through.borrow().get(&key) {
            return *v;
        }
        let v = self.find_collapses_through(b, cb_width);
        self.through.borrow_mut().insert(key, v);
        v
    }

    /// True if a child of `b` has `clear` and comes after a float of `b` on that side.
    fn clears_own_float(b: &LayoutBox) -> bool {
        let mut sides = 0;
        b.children.iter().any(|c| {
            if c.is_floating() {
                sides |= side_bit(c.style.float_side());
                return false;
            }
            !c.is_out_of_flow() && sides & clear_bits(c.style.clear_side()) != 0
        })
    }

    fn find_collapses_through(&self, b: &LayoutBox, cb_width: f32) -> bool {
        if b.kind != BoxKind::Block || establishes_bfc(b) || self.fills(b) || crate::guard::stack_low() {
            return false;
        }
        let s = &b.style;
        let dims = self.dims(s, cb_width);
        if dims.border.vertical() != 0.0 || dims.padding.vertical() != 0.0 {
            return false;
        }
        let zero = |v: &Size| match v {
            Size::Auto => true,
            Size::Lp(lp) => lp.px == 0.0 && lp.percent == 0.0,
            _ => false,
        };
        // A box with `aspect-ratio` has a height from its width.
        if !zero(&s.height) || !zero(&s.min_height) || s.aspect_ratio.ratio().is_some() || self.contained(b).1.is_some_and(|h| h > 0.0) {
            return false;
        }
        if Self::clears_own_float(b) {
            return false;
        }
        b.children.iter().all(|c| match &c.kind {
            BoxKind::Text(t) => {
                !c.style.keeps_spaces()
                    && t.chars().all(|ch| matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0C'))
            }
            BoxKind::Marker(_) => false,
            _ if c.is_out_of_flow() || c.is_floating() => true,
            _ => !c.is_inline_level() && self.collapses_through(c, cb_width),
        })
    }

    /// The margins that collapse with the top margin of the box: its own, the ones of its first children,
    /// and its bottom margin if the margins collapse through the box.
    /// `sides` has the sides on which the formatting context has a float before the box (`FloatCtx::sides`).
    pub fn top_margin_chain(&self, b: &LayoutBox, cb_width: f32, sides: u8) -> Margin {
        let key = (b as *const LayoutBox, cb_width.to_bits(), sides);
        if let Some(m) = self.top_margins.borrow().get(&key) {
            return *m;
        }
        let m = self.find_top_margin_chain(b, cb_width, sides);
        self.top_margins.borrow_mut().insert(key, m);
        m
    }

    fn find_top_margin_chain(&self, b: &LayoutBox, cb_width: f32, sides: u8) -> Margin {
        let dims = self.dims(&b.style, cb_width);
        let mut m = self.own_top_margin(&b.style, &dims);
        if b.kind != BoxKind::Block || establishes_bfc(b) || crate::guard::stack_low() {
            return m;
        }
        let trim = b.style.margin_trim;
        if self.collapses_through(b, cb_width) {
            for c in b.children.iter().filter(|_| trim == MarginTrim::None) {
                if !c.is_inline_level() && !c.is_out_of_flow() && !c.is_floating() {
                    m.merge(self.top_margin_chain(c, cb_width, sides));
                }
            }
            m.merge(self.own_through_margin(&b.style, &dims));
            return m;
        }
        if dims.border.top != 0.0 || dims.padding.top != 0.0 || b.has_inline_children() || trim.start() {
            return m;
        }
        let mut sides = sides;
        let drops = self.drops_margins(b);
        for c in &b.children {
            if c.is_floating() {
                sides |= side_bit(c.style.float_side());
            }
            if c.is_out_of_flow() || c.is_floating() || matches!(c.kind, BoxKind::Marker(_)) {
                continue;
            }
            if sides & clear_bits(c.style.clear_side()) != 0 {
                break;
            }
            let top = self.top_margin_chain(c, cb_width, sides);
            m.merge(if drops { top.solid() } else { top });
            if !self.collapses_through(c, cb_width) {
                break;
            }
        }
        m
    }

    /// Lays out the content of a block container: lines, or block-level boxes.
    /// `origin` is the position of the content box in the coordinates of the float context.
    #[allow(clippy::too_many_arguments)]
    pub fn layout_contents(
        &mut self,
        b: &'a LayoutBox,
        content_w: f32,
        cb_height: Option<f32>,
        floats: &mut FloatCtx,
        origin: Point,
        collapse_top: bool,
        collapse_bottom: bool,
    ) -> Flow {
        let mut flow = self.layout_flow(b, content_w, cb_height, floats, origin, collapse_top, collapse_bottom);
        // The marker of a list item is on a line of its own if the item has no line and no other baseline.
        if let Some(LayoutBox { kind: BoxKind::Marker(_), style, .. }) = b.children.first().filter(|_| flow.first_baseline.is_none()) {
            flow.height = flow.height.max(self.line_height(style)).max(self.line_height(&b.style));
        }
        flow
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_flow(
        &mut self,
        b: &'a LayoutBox,
        content_w: f32,
        cb_height: Option<f32>,
        floats: &mut FloatCtx,
        origin: Point,
        collapse_top: bool,
        collapse_bottom: bool,
    ) -> Flow {
        if b.has_inline_children() {
            return inline::layout_inline(self, b, content_w, cb_height, floats, origin);
        }
        let cb = Cb { width: content_w, height: cb_height };
        let trim = self.trim_of(b);
        let outer_trim = self.trim;
        // The first and the last child in normal flow.
        let in_flow = |c: &LayoutBox| !matches!(c.kind, BoxKind::Marker(_)) && !c.is_out_of_flow() && !c.is_floating();
        let mut first = trim.start;
        let last = if trim.end { b.children.iter().rposition(in_flow) } else { None };
        let mut flow = Flow { trims_end: trim.end, ..Flow::default() };
        // `margin-trim`: the margins before the first child with a size and after the last one are zero.
        let mut trims_top = b.style.margin_trim.start();
        let solid = |c: &LayoutBox| in_flow(c) && !self.collapses_through(c, content_w);
        // The number of the children up to the last one with a size.
        let trims_after = if b.style.margin_trim.end() { b.children.iter().rposition(solid).map_or(0, |i| i + 1) } else { usize::MAX };
        let mut y = 0.0f32;
        let mut pending = Margin::default();
        let mut at_top = collapse_top;
        // The floats of this box before the child.
        let mut own_floats = 0;
        // In quirks mode, some margins go away before the first child with a size and after the last one.
        let drops = self.drops_margins(b);
        let mut leading = drops;
        for (i, c) in b.children.iter().enumerate() {
            if matches!(c.kind, BoxKind::Marker(_)) {
                continue;
            }
            if c.is_out_of_flow() {
                let rtl = b.style.direction == Direction::Rtl;
                self.push_abs(c, Point::new(if rtl { content_w } else { 0.0 }, y + pending.value()), rtl);
                continue;
            }
            if c.is_floating() {
                let fy = if at_top { y } else { y + pending.value() };
                let frag = self.layout_float(c, cb, floats, origin, fy);
                flow.fragments.push(frag);
                own_floats |= side_bit(c.style.float_side());
                continue;
            }
            let trimmed = trims_top || i >= trims_after;
            let mut top = if trimmed { Margin::default() } else { self.top_margin_chain(c, content_w, 0) };
            if leading {
                top = top.solid();
            }
            let mut total = pending;
            total.merge(top);
            if !trimmed && floats.sides() != 0 && y + total.value() < floats.bottom() - origin.y {
                // A float before the box can give clearance to a first child: the margin of that child is not here.
                top = self.top_margin_chain(c, content_w, floats.sides());
                if leading {
                    top = top.solid();
                }
                total = pending;
                total.merge(top);
            }
            let mut cy = if at_top { 0.0 } else { y + total.value() };
            let clears = clear_bits(c.style.clear_side());
            let mut cleared = false;
            if clears & floats.sides() != 0 && !(at_top && clears & own_floats == 0 && floats.bottom() <= origin.y) {
                // The margin of a first child is not in the top margin of its parent (`top_margin_chain`). A float
                // of the same parent moves with the parent, so the child always goes below it.
                if at_top && clears & own_floats == 0 {
                    cy = total.value();
                }
                let clear_y = floats.clear_y(c.style.clear_side()) - origin.y;
                let before = if self.collapses_through(c, content_w) {
                    // The bottom margin of a box without a size is not above the place that the clearance compares.
                    let mut m = pending;
                    m.merge(self.own_top_margin(&c.style, &self.dims(&c.style, content_w)));
                    if at_top { cy } else { y + m.value() }
                } else {
                    cy
                };
                if clear_y > before {
                    cy = clear_y;
                    cleared = true;
                }
                at_top = false;
                leading = false;
            }
            if trim.any() {
                self.trim_child(c, Trim { start: std::mem::take(&mut first), end: last == Some(i) }, content_w);
            }
            let placed = self.layout_block_level(c, cb, floats, origin, cy, Some(&b.style));
            self.trim = outer_trim;
            let frag = placed.fragment;
            if placed.through {
                pending = total;
                if cleared {
                    // The clearance is above the top margin of the child (CSS 2.2, section 9.5.2).
                    let margin = self.dims(&c.style, content_w).margin.top;
                    y = cy - margin;
                    pending = top;
                    flow.cleared = true;
                }
                flow.fragments.push(frag);
                continue;
            }
            at_top = false;
            leading = false;
            flow.cleared = false;
            if let Some(bf) = frag.as_box() {
                if flow.first_baseline.is_none() {
                    flow.first_baseline = bf.first_baseline.map(|v| v + frag.rect.y);
                }
                // A block container that scrolls gives no last baseline to its parent.
                if bf.style.scrolls() && !matches!(c.kind, BoxKind::Flex | BoxKind::Grid) {
                    (flow.last_baseline, flow.end_baseline) = (None, None);
                } else {
                    if let Some(end) = bf.end_baseline.or(bf.last_baseline) {
                        flow.end_baseline = Some(end + frag.rect.y);
                    }
                    // The baseline of an `inline-block` does not read the tables in it.
                    if let Some(l) = bf.last_baseline.filter(|_| c.kind != BoxKind::Table) {
                        flow.last_baseline = Some(l + frag.rect.y);
                    }
                }
            }
            // The relative offset moves the fragment. It does not move the flow.
            let (_, ry) = self.relative_offset(&c.style, cb, false);
            y = frag.rect.y - ry + frag.rect.height;
            pending = if i + 1 == trims_after { Margin::default() } else { placed.bottom_margin };
            trims_top = false;
            flow.fragments.push(frag);
        }
        let marker = matches!(b.children.first(), Some(LayoutBox { kind: BoxKind::Marker(_), .. }));
        if at_top && collapse_top && !(marker && collapse_bottom) {
            // No child has a size: the margins of the children are part of the top margin of the container. The line of
            // a marker (`layout_contents`) is between them and the bottom margin.
            pending = Margin::default();
        }
        // The margins of a child with clearance do not collapse with the bottom margin of the container
        // (CSS 2.2, section 8.3.1).
        if collapse_bottom && !flow.cleared {
            flow.bottom_margin = pending;
            flow.height = y;
        } else {
            flow.height = y + if drops { pending.solid() } else { pending }.value();
        }
        flow
    }

    /// The space that a float with `shape-outside` takes. `None`: its margin box.
    fn float_shape(&mut self, b: &LayoutBox, shape: &crate::shape::Shape<crate::css::values::LP>, margin: f32, boxes: &crate::shape::Boxes) -> Option<crate::shape::FloatShape> {
        use crate::shape::FloatShape;
        let crate::shape::Form::Image(image) = &shape.form else { return Some(FloatShape::new(shape, margin, boxes)) };
        let (style, content) = (&b.style, boxes.content.0);
        let zoom = style.used_zoom();
        // The image of a replaced element has the place of its picture. For the other boxes it has its natural size.
        let place = match &b.kind {
            BoxKind::Replaced(r) => Some(crate::paint::build::object_rect(style, self.natural_size(r, zoom), content)),
            _ => None,
        };
        let (image, density) = image.used();
        match image {
            BgImage::Url(url) => {
                // The image comes from the page: an intrinsic width that reads it does not stay.
                self.unkept.set(true);
                let rows = (self.shape_rows)(url, style.shape_image_threshold, self.text)?;
                let (w, h) = (rows.size.0 / density * zoom, rows.size.1 / density * zoom);
                let place = place.unwrap_or_else(|| {
                    let scale = if rows.ratio_only { (content.width / w).min(content.height / h) } else { 1.0 };
                    crate::geom::Rect::new(content.x, content.y, w * scale, h * scale)
                });
                let (x, y) = (place.width / rows.width as f32, place.height / rows.rows.len() as f32);
                let list = rows.rows.iter().enumerate().map(|(i, (first, end))| {
                    let edge = |i: usize| place.y + i as f32 * y;
                    [edge(i), edge(i + 1), place.x + *first as f32 * x, place.x + *end as f32 * x]
                });
                Some(FloatShape::of_rows(list, rows.rows.len(), margin, boxes))
            }
            BgImage::Gradient(g) => {
                let rows = crate::paint::build::gradient_rows(g, style, place.unwrap_or(content), &mut self.shape_work)?;
                let count = rows.len();
                Some(FloatShape::of_rows(rows.into_iter(), count, margin, boxes))
            }
            BgImage::None | BgImage::Set(..) => None,
        }
    }

    /// Lays out a float and puts it into the float context. `y` is the highest position, in the content box of the container.
    pub fn layout_float(&mut self, c: &'a LayoutBox, cb: Cb, floats: &mut FloatCtx, origin: Point, y: f32) -> Fragment {
        let mark = self.abs.len();
        let dims = self.dims(&c.style, cb.width);
        let mut frag = self.layout_shrink(c, cb, cb.width);
        let mut fy = y;
        if c.style.clear_side() != Clear::None {
            fy = fy.max(floats.clear_y(c.style.clear_side()) - origin.y);
        }
        let mw = frag.rect.width + dims.margin.horizontal();
        let mh = frag.rect.height + dims.margin.vertical();
        let p = floats.place(c.style.float_side(), mw, mh.max(0.0), origin.y + fy, origin.x, origin.x + cb.width);
        if let (Some(shape), Some(b), crate::writing::Mode::Htb) = (&c.style.shape_outside, frag.as_box(), c.style.space) {
            let border = crate::geom::Rect::new(p.x + dims.margin.left, p.y + dims.margin.top, frag.rect.width, frag.rect.height);
            let boxes = crate::paint::build::shape_boxes(b, border);
            if let Some(shape) = self.float_shape(c, shape, c.style.shape_margin.resolve_positive(cb.width), &boxes) {
                floats.set_shape(c.style.float_side(), shape);
            }
        }
        let (rx, ry) = self.relative(&mut frag, &c.style, cb, false);
        frag.rect.x = p.x - origin.x + dims.margin.left + rx;
        frag.rect.y = p.y - origin.y + dims.margin.top + ry;
        self.shift_abs(mark, frag.rect.x, frag.rect.y);
        frag
    }

    /// Lays out one block-level box in normal flow. `cy` is the position of its top border edge in the content box
    /// of its container. `origin` is the position of that content box in the float context.
    pub fn layout_block_level(
        &mut self,
        c: &'a LayoutBox,
        cb: Cb,
        floats: &mut FloatCtx,
        origin: Point,
        cy: f32,
        parent: Option<&ComputedStyle>,
    ) -> Placed {
        let style = &c.style;
        let cb = self.in_cell(c, cb);
        let dims = self.dims(style, cb.width);
        if style.column_span == ColumnSpan::All {
            if let Some(list) = &mut self.spanners {
                // The multi-column container lays out the box. An empty line box keeps the place.
                list.push((c, origin.y + cy));
                let fragment = Fragment::new(Rect::new(0.0, cy, 0.0, 0.0), FragKind::Line, Vec::new());
                return Placed { fragment, bottom_margin: Margin::default(), through: false };
            }
        }
        // The stack is low (`gloria_js::guard`): the box is empty.
        if crate::guard::stack_low() {
            let mut fragment = self.make_box(c, GSize::new(0.0, 0.0), &dims, "block");
            fragment.rect.y = cy;
            return Placed { fragment, bottom_margin: Margin::default(), through: false };
        }
        let mark = self.abs.len();
        let independent = establishes_bfc(c);
        let base_cb = parent.map_or(cb, |p| self.cb_in(p, c, cb));
        let mut cy = cy;

        // The band between the floats. A box that shares the float context of its container ignores the floats:
        // its lines go around them.
        let mut band = (0.0f32, cb.width);
        let mut content_w = self.flow_width(c, cb, cb.width, &dims);
        if independent && !floats.is_empty() {
            let fills = matches!(c.kind, BoxKind::Block | BoxKind::Flex | BoxKind::Grid)
                && (style.width == Size::Stretch || (style.width.is_auto() && c.control.is_none()));
            let needed = if fills {
                let (min, _) = self.intrinsic(c);
                self.clamp_width(c, min.min(content_w), cb.width, &dims) + dims.bp_h()
            } else {
                content_w + dims.bp_h()
            };
            // The border box goes next to the margin boxes of the floats. Its own margins can be below the floats.
            let (ml, mr) = (dims.margin.left, dims.margin.right);
            let (l, r, ny) = floats.fit(origin.y + cy, needed, 1.0, origin.x + ml, origin.x + cb.width - mr);
            cy = ny - origin.y;
            band = (l - origin.x - ml, r - origin.x + mr);
            if fills || matches!(c.kind, BoxKind::Table) {
                content_w = self.flow_width(c, cb, band.1 - band.0, &dims);
            }
        }

        // The horizontal margins (CSS 2.2 section 10.3.3).
        let band_w = band.1 - band.0;
        let (auto_l, auto_r) = (style.margin_left.is_auto(), style.margin_right.is_auto());
        let place = |border_w: f32| {
            let free = band_w - border_w - dims.margin.horizontal();
            let ml = match (auto_l, auto_r) {
                (true, true) => (free / 2.0).max(0.0),
                (true, false) => free.max(0.0),
                _ => {
                    // `text-align: -webkit-center` (the `center` element) also centers block boxes.
                    let centered = parent.is_some_and(|p| p.text_align == TextAlign::WebkitCenter);
                    let side = parent.map_or(0.0, |p| match p.text_align {
                        TextAlign::WebkitLeft if p.direction == Direction::Rtl => -free,
                        TextAlign::WebkitRight if p.direction == Direction::Ltr => free,
                        _ => 0.0,
                    });
                    // The box is over-constrained: the margin at the end of the containing block takes the free
                    // space. That is the left margin when the containing block is from right to left.
                    let rtl = parent.is_some_and(|p| p.direction == Direction::Rtl);
                    if side != 0.0 && free > 0.0 && !auto_l && !auto_r {
                        dims.margin.left + side.max(0.0)
                    } else if centered && free > 0.0 {
                        dims.margin.left + free / 2.0
                    } else if rtl && !auto_l {
                        dims.margin.left + free
                    } else {
                        dims.margin.left
                    }
                }
            };
            (free, ml)
        };
        let (mut free, mut ml) = place(content_w + dims.bp_h());
        let mut x = band.0 + ml;

        let mut bottom_margin = self.own_bottom_margin(style, &dims);
        let mut through = false;
        // The percentages in an anonymous block read the height of the block around it (CSS 2.2, section 9.2.1.1).
        let anonymous = c.node.is_none() && c.kind == BoxKind::Block && style.height.is_auto();
        let mut frag = if independent {
            self.layout_box(c, content_w, base_cb, None)
        } else {
            let ratio_h = self.ratio_height(style, content_w, cb.height, &dims);
            let inner_h = self.definite_height(style, cb.height, &dims).or(ratio_h);
            let collapse_top = dims.border.top == 0.0 && dims.padding.top == 0.0;
            let collapse_bottom = dims.border.bottom == 0.0 && dims.padding.bottom == 0.0 && inner_h.is_none();
            let content_origin = Point::new(origin.x + x + dims.content_x(), origin.y + cy + dims.content_y());
            let base = inner_h.or(cb.height.filter(|_| anonymous)).or_else(|| self.base_through(c, base_cb.height, &dims));
            let passed = self.base_passed;
            self.base_passed = inner_h.is_none() && base.is_some() && !self.fills(c) && (!anonymous || passed);
            let cell = self.cell;
            if !anonymous {
                self.cell = Default::default();
            }
            let flow = self.layout_contents(c, content_w, base, floats, content_origin, collapse_top, collapse_bottom);
            (self.base_passed, self.cell) = (passed, cell);
            // The automatic minimum of a height from `aspect-ratio` is the content, unless the box clips its content.
            let grow = if ratio_h.is_some() && !style.scrolls() && style.min_height.is_auto() { self.contained(c).1.unwrap_or(flow.height) } else { 0.0 };
            let content_h = match inner_h {
                Some(h) => {
                    // The height from the ratio is the height that a content keyword names.
                    let content = ratio_h.unwrap_or_else(|| self.contained(c).1.unwrap_or(flow.height));
                    Self::clamp_height_in(style, h.max(grow), Some(content), cb.height, &dims)
                }
                None => {
                    // The body fills the root element, with its margins and the margins that collapse with them.
                    let fill = cb.height.filter(|_| self.fills(c)).map_or(0.0, |h| {
                        let mut end = bottom_margin;
                        if collapse_bottom {
                            end.merge(flow.bottom_margin);
                        }
                        h - cy - end.value() - dims.bp_v()
                    });
                    self.auto_height(c, flow.height.max(fill), cb.height, &dims)
                }
            };
            if collapse_bottom && content_h <= self.contained(c).1.unwrap_or(flow.height) {
                bottom_margin.merge(flow.bottom_margin);
            }
            through = !flow.cleared && self.collapses_through(c, cb.width);
            let mut frag = self.finish_block(c, flow, GSize::new(content_w, content_h), &dims, mark);
            if let Some(fixed) = self.abs_container(c) {
                let pb = frag.padding_box();
                self.resolve_abs(mark, &mut frag, pb, fixed);
            }
            frag
        };
        if c.kind == BoxKind::Table && frag.rect.width != content_w + dims.bp_h() {
            // A table gets its width from its layout: a collapsed column makes it narrower.
            (free, ml) = place(frag.rect.width);
            x = band.0 + ml;
        }
        if let Some(bf) = frag.as_box_mut() {
            // The used values of the `auto` margins.
            (bf.margin.left, bf.margin.right) = match (auto_l, auto_r) {
                (true, true) => (ml, ml),
                (true, false) => (ml, dims.margin.right),
                (false, true) => (dims.margin.left, free.max(0.0)),
                (false, false) => (dims.margin.left, dims.margin.right),
            };
        }
        let (rx, ry) = self.relative(&mut frag, style, cb, parent.is_some_and(|p| p.direction == Direction::Rtl));
        frag.rect.x = x + rx;
        frag.rect.y = cy + ry;
        self.shift_abs(mark, frag.rect.x, frag.rect.y);
        Placed { fragment: frag, bottom_margin, through }
    }

    /// Makes the fragment of a block container from the layout of its content.
    /// The entries of the list of positioned boxes from `mark` on move to the coordinates of the new fragment.
    fn finish_block(&mut self, b: &'a LayoutBox, flow: Flow, content: GSize, dims: &Dims, mark: usize) -> Fragment {
        let role = match b.kind {
            BoxKind::Cell => "cell",
            BoxKind::Caption => "caption",
            _ if matches!(b.control, Some(Control::Symbol(_))) => "symbol",
            _ if b.control.is_some() => "control",
            _ if b.style.display == Display::RubyText => "ruby-text",
            _ => "block",
        };
        let mut frag = self.make_box(b, content, dims, role);
        let (ox, mut oy) = (dims.content_x(), dims.content_y());
        // The content of a button and of a one-line text field is in the middle of the box.
        if matches!(b.control, Some(Control::Button | Control::InputButton | Control::Select { rows: 1, .. })) && content.height > flow.height {
            oy += (content.height - flow.height) / 2.0;
        }
        let mut first = flow.first_baseline.map(|v| v + oy);
        let mut last = flow.last_baseline.map(|v| v + oy);
        let mut end = flow.end_baseline.map(|v| v + oy);
        if matches!(b.control, Some(Control::TextInput { .. })) {
            let (top, baseline) = self.field_place(&b.style, content);
            (first, last, end) = (Some(oy + baseline), Some(oy + baseline), None);
            oy += top;
        }
        for mut f in flow.fragments {
            f.rect.x += ox;
            f.rect.y += oy;
            frag.children.push(f);
        }
        self.shift_abs(mark, ox, oy);
        if let Some(bf) = frag.as_box_mut() {
            bf.first_baseline = first;
            bf.last_baseline = last;
            bf.end_baseline = end;
            if matches!(b.control, Some(Control::Select { rows: 1, .. })) {
                bf.content = BoxContent::SelectArrow;
            }
        }
        if let Some(Control::Symbol(ty)) = b.control {
            let ascent = self.metrics(&b.style).ascent;
            let baseline = Some(self.metrics_on(&b.style, inline::is_central(&b.style)).ascent);
            let symbol = marker::Symbol::new(ty, &b.style, ascent);
            frag.children.push(marker::fragment(symbol.rect, &b.style, BoxContent::Bullet(ty)));
            if let Some(bf) = frag.as_box_mut() {
                (bf.first_baseline, bf.last_baseline) = (baseline, baseline);
            }
        }
        if let Some(LayoutBox { kind: BoxKind::Marker(kind), style, .. }) = b.children.first() {
            let m = self.metrics_on(style, inline::is_central(&b.style));
            let ascent = self.metrics(style).ascent;
            let mirrored = b.style.space == crate::writing::Mode::Vlr;
            let baseline = match first {
                Some(v) => v,
                None => {
                    let lh = self.line_height(style);
                    let over = style.leading_above(&m, lh) + m.ascent;
                    oy + if mirrored { lh - over } else { over }
                }
            };
            // The top of a part of the marker. `over` is the distance from the baseline to its side over the text.
            let top = |over: f32, height: f32| if mirrored { baseline + over - height } else { baseline - over };
            // The marker is outside the start side of the content box: at the right in a list item from right
            // to left.
            let rtl = b.style.direction == Direction::Rtl;
            let side = |w: f32, gap: f32| if rtl { ox + content.width + gap } else { ox - w - gap };
            // The number of the fragments of the marker that are in the box already.
            let mut marker_count = 0;
            let marker_frag = match kind {
                Marker::Text(text) => {
                    let w = self.measure(style, text);
                    // The text is one paragraph with the direction of the marker. Each run of one level is a
                    // fragment, and the fragments are in visual order: "1." shows as ".1" from right to left.
                    let mut runs = inline::marker_runs(text, style.direction == Direction::Rtl);
                    let font = self.font(style);
                    let mut x = side(w, 0.0);
                    let last = runs.pop();
                    let mut run_frag = |cx: &mut Self, (run, run_rtl): (String, bool)| {
                        let rw = cx.measure(style, &run);
                        let f = Fragment::new(
                            Rect::new(x, top(m.ascent, m.ascent + m.descent), rw, m.ascent + m.descent),
                            FragKind::Text(Box::new(TextFrag {
                                text: run,
                                style: style.clone(),
                                node: None,
                                font,
                                ascent,
                                justify: 0.0,
                                spread: 0.0,
                                rtl: run_rtl,
                                flow: crate::writing::text_flow(style, 'A'),
                                src: (0, 0),
                                insets: None,
                            })),
                            Vec::new(),
                        );
                        x += rw;
                        f
                    };
                    for (i, run) in runs.into_iter().enumerate() {
                        let f = run_frag(self, run);
                        frag.children.insert(i, f);
                        marker_count += 1;
                    }
                    run_frag(self, last.unwrap_or_default())
                }
                Marker::Image(info) => {
                    let (w, h) = (info.width as f32 * style.used_zoom(), info.height as f32 * style.used_zoom());
                    let rect = Rect::new(side(w, marker::image_space(style)), top(h, h), w, h);
                    let mut image = marker::fragment(rect, style, BoxContent::Image(info.id, 1.0));
                    image.compute_overflow();
                    image
                }
                Marker::Bullet(ty) => {
                    let s = marker::Symbol::new(*ty, style, ascent);
                    let rect = s.rect.translate(side(s.width, s.offset - s.width), top(m.ascent - s.rect.y, s.rect.height) - s.rect.y);
                    marker::fragment(rect, style, BoxContent::Bullet(*ty))
                }
            };
            frag.children.insert(marker_count, marker_frag);
        }
        frag
    }

    /// Lays out a block container that makes its own block formatting context. The fragment is at (0, 0).
    pub fn layout_block_root(&mut self, b: &'a LayoutBox, content_w: f32, cb: Cb, height: BoxHeight) -> Fragment {
        let style = &b.style;
        let dims = self.dims(style, cb.width);
        let mark = self.abs.len();
        let ratio_h = match height {
            BoxHeight::Style => self.ratio_height(style, content_w, cb.height, &dims),
            BoxHeight::Content => self.ratio(b).map(|r| r.height(content_w, &dims)),
            BoxHeight::Fixed(_) | BoxHeight::Loose(_) | BoxHeight::Measure(..) => None,
        };
        let inner_h = self.known_height(style, height, cb.height, &dims).or(ratio_h);
        let mut floats = FloatCtx::new();
        let base = height.base(inner_h).or_else(|| if matches!(height, BoxHeight::Fixed(_)) { None } else { self.base_through(b, cb.height, &dims) });
        let passed = self.base_passed;
        self.base_passed = inner_h.is_none() && base.is_some() && !self.fills(b);
        if b.kind == BoxKind::Cell {
            // In quirks mode, the height of a cell has its border and its padding.
            let own = match &style.height {
                Size::Lp(lp) if !lp.has_percent() => Some(if self.in_quirks() { lp.px - dims.bp_v() } else { Self::inner_height(style, lp.px, &dims) }),
                _ => None,
            };
            self.cell = super::CellBase { replaced: own.map(|h| h.max(0.0)), measure: matches!(height, BoxHeight::Measure(_, true)) };
        }
        let mut flow = self.layout_contents(b, content_w, base, &mut floats, Point::default(), false, false);
        (self.base_passed, self.cell) = (passed, Default::default());
        if let Some((lines, hides)) = style.clamp() {
            super::clamp::apply(self, b, &mut flow, lines, hides);
        }
        let content_h = match inner_h {
            Some(h) if height.value().is_some() => h,
            Some(h) if ratio_h.is_some() => {
                // The automatic minimum of the height from `aspect-ratio` is the content, unless the box clips its content.
                let least = if style.scrolls() || !style.min_height.is_auto() { 0.0 } else { self.contained(b).1.unwrap_or(flow.height) };
                // The height from the ratio is the height that a content keyword names.
                if height == BoxHeight::Content { h.max(least) } else { Self::clamp_height_in(style, h.max(least), Some(h), cb.height, &dims) }
            }
            Some(h) => {
                let content = self.control_size(b).1.or(self.contained(b).1).unwrap_or(flow.height.max(floats.bottom()));
                Self::clamp_height_in(style, h, Some(content), cb.height, &dims)
            }
            None => {
                let mut h = if flow.clamped { flow.height } else { flow.height.max(floats.bottom()) };
                // A form control has the height of its rows. Content that is higher scrolls in the control.
                if let (_, Some(ch)) = self.control_size(b) {
                    h = ch;
                }
                h = h.max(self.fill_height(b, cb.height, &dims).unwrap_or(0.0));
                self.content_height(b, height, h, cb.height, &dims)
            }
        };
        self.finish_root(b, flow, &floats, GSize::new(content_w, content_h), &dims, mark)
    }

    /// The end of `layout_block_root`: the fragment of a block container from the layout of its content in a content box
    /// with the size `content`.
    pub(super) fn finish_root(&mut self, b: &'a LayoutBox, flow: Flow, floats: &FloatCtx, content: GSize, dims: &Dims, mark: usize) -> Fragment {
        let cell = b.kind == BoxKind::Cell;
        let contained = if cell { self.contained(b).1 } else { None };
        let flow_end = contained.unwrap_or(flow.height.max(floats.bottom()));
        // A line whose end `text-overflow` replaces still has its full width for the scroll range, as in Chrome: scripts
        // compare `scrollWidth` with `clientWidth` to know if the text has an ellipsis.
        let cut = b.style.text_overflow != TextOverflow::Clip && flow.max_line_width > content.width;
        let line_end = if cut { flow.max_line_width } else { 0.0 };
        let mut frag = self.finish_block(b, flow, content, dims, mark);
        if let Some(bf) = frag.as_box_mut().filter(|bf| cell || bf.style.scrolls()) {
            bf.flow_end = (line_end, flow_end);
        }
        frag
    }
}
