//! Flex layout: the algorithm of CSS Flexible Box Layout Level 1, section 9.

use super::gaps::Gaps;
use super::fragment::Fragment;
use super::tree::{BoxKind, LayoutBox};
use super::{AbsPending, BoxHeight, Cb, Dims, LayoutCx};
use crate::geom::{Point, Size as GSize};
use crate::style::*;

struct Item<'a> {
    b: &'a LayoutBox,
    dims: Dims,
    grow: f32,
    shrink: f32,
    /// The flex base size and the hypothetical main size (content box).
    base: f32,
    hyp: f32,
    min_main: f32,
    max_main: f32,
    /// The used main size (content box).
    main: f32,
    /// True if the flex base size does not come from the content. Then the used main size is definite.
    definite: bool,
    /// The content-box height of the stretch in a row, if it is definite before the layout of the item.
    stretched: Option<f32>,
    frozen: bool,
    /// The used cross size (border box).
    cross: f32,
    frag: Option<Fragment>,
    abs: Vec<AbsPending<'a>>,
    main_pos: f32,
    cross_pos: f32,
    /// The sizes of the `auto` margins after the alignment: main start, main end, cross start, cross end.
    auto_margins: [f32; 4],
}

impl Item<'_> {
    /// Margin, border, and padding on the main axis.
    fn mbp_main(&self, row: bool) -> f32 {
        if row {
            self.dims.margin.horizontal() + self.dims.bp_h()
        } else {
            self.dims.margin.vertical() + self.dims.bp_v()
        }
    }
    fn margin_cross(&self, row: bool) -> f32 {
        if row {
            self.dims.margin.vertical()
        } else {
            self.dims.margin.horizontal()
        }
    }
    fn outer_hyp(&self, row: bool) -> f32 {
        self.hyp + self.mbp_main(row)
    }
    fn outer_main(&self, row: bool) -> f32 {
        self.main + self.mbp_main(row)
    }
    fn align(&self, container: &ComputedStyle) -> Cross {
        align(self.b, container)
    }
}

/// The alignment of an item on the cross axis. `Start` is the cross-start side, which `wrap-reverse` changes.
#[derive(Clone, Copy, PartialEq)]
enum Cross {
    Start,
    End,
    Center,
    Stretch,
    Baseline,
    LastBaseline,
}

/// The alignment of an item with the free space `free` in its line.
fn align_in(b: &LayoutBox, container: &ComputedStyle, free: f32) -> Cross {
    use AlignKind as K;
    let side = |start: bool| if start { Cross::Start } else { Cross::End };
    let forward = container.wrap() != FlexWrap::WrapReverse;
    // The cross axis of a column is the inline axis, and an item can have its own direction.
    let own = (is_row(container) || b.style.direction == container.direction) == forward;
    // An old flexible box gives each item its alignment (`-webkit-box-align`).
    let own_align = if container.legacy_box { Alignment::AUTO } else { b.style.align_self };
    match own_align.or_items(container.align_items).used(free) {
        K::FlowStart => Cross::Start,
        K::FlowEnd => Cross::End,
        K::Start | K::Left => side(forward),
        K::End | K::Right => side(!forward),
        K::SelfStart => side(own),
        K::SelfEnd => side(!own),
        K::Center | K::AnchorCenter => Cross::Center,
        K::Baseline => Cross::Baseline,
        K::LastBaseline => Cross::LastBaseline,
        K::Auto | K::Normal | K::Stretch | K::SpaceBetween | K::SpaceAround | K::SpaceEvenly => Cross::Stretch,
    }
}

fn align(b: &LayoutBox, container: &ComputedStyle) -> Cross {
    align_in(b, container, 0.0)
}

/// The place of the lines or of the items on an axis: the position of the first one, and the space between two.
/// `reverse` is true if the start of the axis is not the `start` side, and `left` is true if it is the left side.
fn distribute(v: Alignment, free: f32, n: usize, reverse: bool, left: bool) -> (f32, f32) {
    use AlignKind as K;
    let end = |end: bool| (if end { free } else { 0.0 }, 0.0);
    let room = free > 0.0 && n > 0;
    match v.used(free) {
        K::Start => end(reverse),
        K::End => end(!reverse),
        K::FlowEnd => end(true),
        K::Left => end(!left),
        K::Right => end(left),
        K::Center => (free / 2.0, 0.0),
        K::SpaceBetween if room && n > 1 => (0.0, free / (n - 1) as f32),
        K::SpaceAround if room => (free / n as f32 / 2.0, free / n as f32),
        K::SpaceEvenly if room => (free / (n + 1) as f32, free / (n + 1) as f32),
        // The items overflow at the end of the writing direction, not at the end of the axis.
        K::SpaceAround | K::SpaceEvenly if free < 0.0 => end(reverse),
        _ => (0.0, 0.0),
    }
}

/// True if the baseline of an item in a row takes part in the alignment of its line: an `auto` margin on the cross
/// axis takes the place of the alignment.
fn on_baseline(b: &LayoutBox, container: &ComputedStyle, last: bool) -> bool {
    let of = if last { Cross::LastBaseline } else { Cross::Baseline };
    is_row(container) && align(b, container) == of && !b.style.margin_top.is_auto() && !b.style.margin_bottom.is_auto()
}

/// The content-box cross size of an item, if it is definite before the layout of the item: the size that the
/// style gives, or the size of the stretch in the one line of a container with a definite cross size (section
/// 9.8). The limits apply. `cb` is the content box of the container.
fn item_cross<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, container: &ComputedStyle, cb: Cb, dims: &Dims) -> Option<f32> {
    let cs = &b.style;
    let row = is_row(container);
    let given = if row { cx.definite_height(cs, cb.height, dims) } else { cx.definite_width(cs, cb.width, dims) };
    let (size, auto_margin) = if row {
        (&cs.height, cs.margin_top.is_auto() || cs.margin_bottom.is_auto())
    } else {
        (&cs.width, cs.margin_left.is_auto() || cs.margin_right.is_auto())
    };
    let stretches = size.is_auto() && !auto_margin && container.wrap() == FlexWrap::Nowrap && align(b, container) == Cross::Stretch;
    let size = match given {
        Some(v) => v,
        None if !stretches => return None,
        // The limits need the content, and the width of the content is not known.
        _ if row && super::reads_content(cs) && cx.ratio(b).is_none() => return None,
        None if row => (cb.height? - dims.margin.vertical() - dims.bp_v()).max(0.0),
        None => (cb.width - dims.margin.horizontal() - dims.bp_h()).max(0.0),
    };
    Some(if row { cx.clamp_height(cs, size, cb.height, dims) } else { cx.clamp_width(b, size, cb.width, dims) })
}

/// The content-box main size that the ratio of an item gives from its definite cross size.
fn transferred<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, container: &ComputedStyle, cb: Cb, dims: &Dims) -> Option<f32> {
    let ratio = cx.ratio(b)?;
    let cross = item_cross(cx, b, container, cb, dims)?;
    Some(if is_row(container) { ratio.width(cross, dims) } else { ratio.height(cross, dims) })
}

pub(super) fn is_row(style: &ComputedStyle) -> bool {
    matches!(style.flex_direction, FlexDirection::Row | FlexDirection::RowReverse)
}

fn flex_items(b: &LayoutBox) -> Vec<&LayoutBox> {
    let mut items: Vec<&LayoutBox> =
        b.children.iter().filter(|c| !c.is_out_of_flow() && !matches!(c.kind, BoxKind::Marker(_))).collect();
    items.sort_by_key(|c| c.style.flex_in(&b.style).2);
    items
}

/// The min-content and max-content widths of a flex container. `height` is its content-box height, if it is
/// definite.
pub fn intrinsic<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, height: Option<f32>) -> (f32, f32) {
    let style = &b.style;
    let row = is_row(style);
    let items = flex_items(b);
    let gap = if row { style.column_gap.px.max(0.0) } else { 0.0 };
    let gaps = gap * items.len().saturating_sub(1) as f32;
    let (mut min, mut max) = (0.0f32, 0.0f32);
    for c in items {
        let dims = cx.dims(&c.style, 0.0);
        // The height of a stretched item is definite if the height of the container is.
        let cb = Cb { width: 0.0, height };
        let own = if row { item_cross(cx, c, style, cb, &dims) } else { cx.own_height(&c.style, height, &dims) };
        let (mut cmin, mut cmax) = cx.contributions(c, height, own);
        let outer = dims.bp_h() + dims.margin.horizontal();
        // `stretch` as a limit has no containing block here.
        let limits = ![&c.style.min_width, &c.style.max_width].into_iter().any(Size::needs_base);
        if row && (c.style.width.is_auto() || c.style.width.needs_base()) && !matches!(c.kind, BoxKind::Replaced(_)) {
            if let Some(w) = transferred(cx, c, style, cb, &dims) {
                // The automatic minimum width of a box with a ratio is its min-content width.
                let w = if c.style.scrolls() || !c.style.min_width.is_auto() { w } else { w.max(cx.intrinsic_in(c, own).0) };
                let w = if limits { cx.clamp_width(c, w, 0.0, &dims) } else { w };
                (cmin, cmax) = (w + outer, w + outer);
            }
        }
        // The flex base size, if it does not come from the content and does not need the size of the container.
        let basis = match &c.style.flex_basis {
            _ if !row => None,
            Size::Lp(lp) if !lp.has_percent() => Some(LayoutCx::inner_width(&c.style, lp.px.max(0.0), &dims)),
            Size::Auto => None,
            size if size.is_given() || size.of_auto().is_some() || matches!(c.kind, BoxKind::Replaced(_)) => None,
            kw => Some(cx.limit_width(c, kw, 0.0, f32::INFINITY, 0.0, &dims)),
        };
        if let Some(base) = basis {
            // The size of an item that can neither grow nor shrink is its hypothetical size. An item that can do
            // only one of the two has its contribution on that side of the hypothetical size.
            let mut w = base;
            if c.style.min_width.is_auto() && !c.style.scrolls() {
                w = w.max(cx.intrinsic_in(c, own).0.min(cmin - outer));
            }
            let hyp = if limits { cx.clamp_width(c, w, 0.0, &dims) } else { w } + outer;
            let used = |v: f32| {
                let (grow, shrink, _) = c.style.flex_in(style);
                let fixed = if v > hyp { grow == 0.0 } else { shrink == 0.0 };
                if fixed { hyp } else { v }
            };
            (cmin, cmax) = (used(cmin), used(cmax));
        }
        if row {
            max += cmax;
            if style.wrap() == FlexWrap::Nowrap {
                min += cmin;
            } else {
                min = min.max(cmin);
            }
        } else {
            min = min.max(cmin);
            max = max.max(cmax);
        }
    }
    if row {
        max += gaps;
        if style.wrap() == FlexWrap::Nowrap {
            min += gaps;
        }
    }
    (min, max.max(min))
}

/// Lays out one item with a content-box size. The positioned boxes that the layout records go into the item.
fn layout_item<'a>(cx: &mut LayoutCx<'a>, item: &mut Item<'a>, width: f32, cb: Cb, height: impl Into<BoxHeight>) {
    let mark = cx.abs.len();
    let frag = cx.layout_box(item.b, width, cb, height);
    item.abs = cx.abs.drain(mark..).collect();
    item.frag = Some(frag);
}

/// The content-box width that an item has in a column container before stretching.
fn column_item_width<'a>(cx: &mut LayoutCx<'a>, item: &Item<'a>, container: &ComputedStyle, content_w: f32, cb: Cb) -> f32 {
    let b = item.b;
    let stretch = item.align(container) == Cross::Stretch
        && b.style.width.of_auto().is_some()
        && !b.style.margin_left.is_auto()
        && !b.style.margin_right.is_auto()
        && container.wrap() == FlexWrap::Nowrap;
    if stretch && (!b.keeps_size() || cx.ratio(b).is_some()) {
        let w = (content_w - item.dims.margin.horizontal() - item.dims.bp_h()).max(0.0);
        // `calc-size(auto, ...)`: `size` is the width of the stretch.
        let w = b.style.width.of_auto().map_or(w, |c| c.used(w, Some(cb.width), item.dims.bp_h(), b.style.box_sizing));
        cx.clamp_width(b, w, cb.width, &item.dims)
    } else {
        match &b.kind {
            BoxKind::Replaced(r) => cx.replaced_size(b, r, cb, &item.dims).width,
            _ => cx.auto_or_specified_width(b, cb, content_w, &item.dims),
        }
    }
}

pub fn layout<'a>(cx: &mut LayoutCx<'a>, b: &'a LayoutBox, content_w: f32, cb: Cb, height: BoxHeight) -> Fragment {
    let style = &b.style;
    let dims = cx.dims(style, cb.width);
    let row = is_row(style);
    // The inline axis goes from right to left with `direction: rtl`: a row starts at the right, and the cross
    // axis of a column starts at the right.
    let rtl = style.direction == Direction::Rtl;
    let reverse = matches!(style.flex_direction, FlexDirection::RowReverse | FlexDirection::ColumnReverse) != (row && rtl);
    // The start margins of an item are on the side where the axis starts: with `reverse`, the main-start margin is
    // the right one in a row and the bottom one in a column. `cross_flipped` does the same for the cross axis.
    let cross_flipped = (style.wrap() == FlexWrap::WrapReverse) != (!row && rtl);
    let wrap = style.wrap() != FlexWrap::Nowrap;
    // The height of the container, and the same height if the percentages of the items can read it.
    let definite_h = cx.known_height(style, height, cb.height, &dims);
    let item_cb = Cb { width: content_w, height: height.base(definite_h) };
    let main_gap = if row { style.column_gap.resolve_positive(content_w) } else { style.row_gap.resolve_positive(item_cb.height.unwrap_or(0.0)) };
    let cross_gap = if row { style.row_gap.resolve_positive(item_cb.height.unwrap_or(0.0)) } else { style.column_gap.resolve_positive(content_w) };
    // The used main size of an item in a column is definite if the height of the container is (section 9.8), or
    // if the flex base size is.
    let main_height = |item: &Item| if item_cb.height.is_some() || item.definite { BoxHeight::Fixed(item.main) } else { BoxHeight::Loose(item.main) };
    let definite_main = if row { Some(content_w) } else { definite_h };
    let definite_cross = if row { definite_h } else { Some(content_w) };

    // Section 9.2: the flex base size and the hypothetical main size of each item.
    let mut items: Vec<Item<'a>> = Vec::new();
    for c in flex_items(b) {
        let cs = &c.style;
        let idims = cx.dims(cs, content_w);
        let (grow, shrink, _) = cs.flex_in(style);
        let mut item = Item {
            b: c,
            dims: idims,
            grow,
            shrink,
            base: 0.0,
            hyp: 0.0,
            min_main: 0.0,
            max_main: f32::INFINITY,
            main: 0.0,
            definite: false,
            stretched: None,
            frozen: false,
            cross: 0.0,
            frag: None,
            abs: Vec::new(),
            main_pos: 0.0,
            cross_pos: 0.0,
            auto_margins: [0.0; 4],
        };
        let bp_main = if row { idims.bp_h() } else { idims.bp_v() };
        let to_content = |v: f32| match cs.box_sizing {
            BoxSizing::ContentBox => LayoutCx::without_bars(v, if row { cs.bars.horizontal() } else { cs.bars.vertical() }),
            BoxSizing::BorderBox => (v - bp_main).max(0.0),
        };
        // `stretch`: the margin box has the main size of the container. `None` without a definite main size.
        let stretch = definite_main.map(|m| (m - bp_main - if row { idims.margin.horizontal() } else { idims.margin.vertical() }).max(0.0));
        let definite = |size: &Size| match size {
            Size::Lp(lp) => lp.resolve_opt(if row { Some(content_w) } else { item_cb.height }).map(to_content),
            Size::Stretch => stretch,
            Size::Calc(c) if c.basis == SizeBasis::Stretch => stretch.map(|v| c.used(v, definite_main, bp_main, cs.box_sizing)),
            _ => None,
        };
        let main_prop = if row { &cs.width } else { &cs.height };
        let basis = if cs.flex_basis.is_auto() { main_prop } else { &cs.flex_basis };
        // A content keyword is a width on the inline axis (the main axis of a row). On the block axis it is the
        // initial value of its property (CSS Sizing 3, section 3.2).
        let keyword = |cx: &mut LayoutCx<'a>, size: &Size| match size {
            Size::MinContent | Size::MaxContent | Size::FitContent | Size::FitContentFn(_) if row && !matches!(c.kind, BoxKind::Replaced(_)) => {
                Some(cx.keyword_width(c, size, content_w, content_w, &idims))
            }
            Size::Calc(calc) if row && !matches!(c.kind, BoxKind::Replaced(_)) && calc.basis != SizeBasis::Auto => Some(cx.limit_width(c, size, 0.0, content_w, content_w, &idims)),
            _ => None,
        };
        let definite_basis = match basis {
            size if size.is_given() => definite(size).map(|v| v.max(0.0)),
            Size::Auto => None,
            kw => keyword(cx, kw),
        };
        // The main size from the ratio of the item and from its definite cross size (section 9.2, step 3, B).
        // In a column, the layout of the content of a box gives this size too, and it knows if the content is higher.
        let transferred = if row || matches!(c.kind, BoxKind::Replaced(_)) { transferred(cx, c, style, item_cb, &idims) } else { None };
        // The height of an item in a row, for the percentages in its content.
        let cross = if row { item_cross(cx, c, style, item_cb, &idims) } else { None };
        // The content size on the main axis. In a column, it is the height after layout at the width of the item.
        let mut content_main: Option<f32> = None;
        // The main size of a replaced item from its content: neither its main size property nor its limits on the
        // main axis change it.
        let replaced_main = |cx: &mut LayoutCx<'a>, r| {
            let given = if row { (None, cx.definite_height(cs, item_cb.height, &idims)) } else { (cx.definite_width(cs, content_w, &idims), None) };
            let fill = (content_w - idims.bp_h() - idims.margin.horizontal()).max(0.0);
            let size = cx.replaced_size_of(c, r, item_cb, &idims, fill, given, (!row, row));
            if row { size.width } else { size.height }
        };
        let mut content_size = |cx: &mut LayoutCx<'a>, item: &mut Item<'a>| -> f32 {
            if let Some(v) = transferred.or(content_main) {
                return v;
            }
            let v = match &c.kind {
                BoxKind::Replaced(r) => replaced_main(cx, r),
                _ if row => match cx.control_size(c).0 {
                    Some(w) => w,
                    None => {
                        let (min, mut max) = cx.intrinsic_in(c, cross);
                        // An old flexible box gives an item at most its own width.
                        if style.legacy_box {
                            max = max.min(stretch.unwrap_or(max));
                        }
                        cx.limit_by_ratio(cs, max, item_cb.height, &idims).max(min)
                    }
                },
                _ => {
                    let w = column_item_width(cx, item, style, content_w, item_cb);
                    column_content_height(item, cx, w, item_cb)
                }
            };
            content_main = Some(v);
            v
        };
        item.definite = definite_basis.is_some();
        item.base = match definite_basis {
            // The height of a table does not contain its captions.
            Some(_) if !row && cs.flex_basis.is_auto() && c.kind == BoxKind::Table && c.children.iter().any(|c| c.kind == BoxKind::Caption) => {
                let w = column_item_width(cx, &item, style, content_w, item_cb);
                cx.begin_measure();
                let frag = cx.layout_box(c, w, item_cb, BoxHeight::Style);
                cx.end_measure();
                (frag.rect.height - idims.bp_v()).max(0.0)
            }
            Some(v) => v,
            None => {
                let content = content_size(cx, &mut item);
                match basis {
                    // `calc-size()`: `size` is the size that the basis gives on the main axis.
                    Size::Calc(calc) => {
                        let base = if row { keyword(cx, &calc.keyword()).unwrap_or(content) } else { content };
                        calc.used(base, definite_main, bp_main, cs.box_sizing)
                    }
                    _ => content,
                }
            }
        };
        // The minimum and the maximum on the main axis. `min-width: auto` is the content size (section 4.5).
        let (min_prop, max_prop) = if row { (&cs.min_width, &cs.max_width) } else { (&cs.min_height, &cs.max_height) };
        item.max_main = match max_prop {
            size if size.is_given() => definite(size).unwrap_or(f32::INFINITY),
            // The maximum of an item in a column from the height of its content.
            size if !row && size.of_content().is_some() => {
                let content = content_size(cx, &mut item);
                size.of_content().map_or(f32::INFINITY, |c| c.used(content, Some(definite_main.unwrap_or(0.0)), bp_main, cs.box_sizing))
            }
            kw => keyword(cx, kw).unwrap_or(f32::INFINITY),
        };
        let min_keyword = keyword(cx, min_prop);
        item.min_main = match min_prop {
            size if size.is_given() => definite(size).unwrap_or(0.0),
            _ if min_keyword.is_some() => min_keyword.unwrap_or(0.0),
            // `auto` is zero in an old flexible box.
            Size::Auto if cs.scrolls() || style.legacy_box => 0.0,
            _ => {
                let content = match &c.kind {
                    // The size of the content does not read the main size property.
                    BoxKind::Replaced(r) => transferred.unwrap_or_else(|| replaced_main(cx, r)),
                    _ if row => cx.intrinsic_in(c, cross).0.max(transferred.unwrap_or(0.0)),
                    _ => content_size(cx, &mut item),
                };
                let suggestion = match definite(main_prop) {
                    Some(s) => content.min(s),
                    None => content,
                };
                let auto = if cs.scrolls() { 0.0 } else { suggestion.min(item.max_main) };
                // `calc-size(auto, ...)`, and a content keyword in a column: `size` is this height or the height of the content.
                match min_prop.of_content() {
                    Some(c) => c.used(if c.basis == SizeBasis::Auto { auto } else { content }, Some(definite_main.unwrap_or(0.0)), bp_main, cs.box_sizing),
                    None => auto,
                }
            }
        };
        item.hyp = item.base.max(item.min_main).min(item.max_main.max(item.min_main)).max(0.0);
        items.push(item);
    }

    // Section 9.3: the main size of the container and the lines.
    let sum_hyp = |items: &[Item]| -> f32 {
        items.iter().map(|i| i.outer_hyp(row)).sum::<f32>() + main_gap * items.len().saturating_sub(1) as f32
    };
    let main_size = match definite_main {
        Some(m) => m,
        None => {
            // A column with `height: auto`: the content gives the height. `min-height` and `max-height` apply.
            let total = sum_hyp(&items);
            cx.content_height(b, height, total, cb.height, &dims)
        }
    };
    let mut lines: Vec<(usize, usize)> = Vec::new();
    if !wrap || items.is_empty() {
        lines.push((0, items.len()));
    } else {
        let mut start = 0;
        let mut used = 0.0;
        for (i, item) in items.iter().enumerate() {
            let outer = item.outer_hyp(row);
            let gap = if i > start { main_gap } else { 0.0 };
            if i > start && used + gap + outer > main_size + 0.01 {
                lines.push((start, i));
                start = i;
                used = outer;
            } else {
                used += gap + outer;
            }
        }
        lines.push((start, items.len()));
    }

    // Section 9.7: the flexible lengths.
    for &(s, e) in &lines {
        let line = &mut items[s..e];
        let gaps = main_gap * line.len().saturating_sub(1) as f32;
        let total_hyp: f32 = line.iter().map(|i| i.outer_hyp(row)).sum::<f32>() + gaps;
        let growing = total_hyp < main_size;
        for item in line.iter_mut() {
            let factor = if growing { item.grow } else { item.shrink };
            item.main = item.hyp;
            item.frozen = factor == 0.0 || (growing && item.base > item.hyp) || (!growing && item.base < item.hyp);
        }
        let free_of = |line: &[Item]| -> f32 {
            main_size
                - gaps
                - line.iter().map(|i| if i.frozen { i.outer_main(row) } else { i.base + i.mbp_main(row) }).sum::<f32>()
        };
        let initial_free = free_of(line);
        for _ in 0..line.len() + 1 {
            if line.iter().all(|i| i.frozen) {
                break;
            }
            let mut remaining = free_of(line);
            let sum_factor: f32 = line
                .iter()
                .filter(|i| !i.frozen)
                .map(|i| if growing { i.grow } else { i.shrink })
                .sum();
            if sum_factor < 1.0 {
                let scaled = initial_free * sum_factor;
                if scaled.abs() < remaining.abs() {
                    remaining = scaled;
                }
            }
            let sum_scaled: f32 = line.iter().filter(|i| !i.frozen).map(|i| i.shrink * i.base).sum();
            let mut violation = 0.0f32;
            let mut clamped: Vec<(usize, f32, f32)> = Vec::new();
            for (k, item) in line.iter().enumerate() {
                if item.frozen {
                    continue;
                }
                let mut target = item.base;
                if remaining != 0.0 {
                    if growing && sum_factor > 0.0 {
                        target = item.base + remaining * item.grow / sum_factor;
                    } else if !growing && sum_scaled > 0.0 {
                        target = item.base - remaining.abs() * (item.shrink * item.base) / sum_scaled;
                    }
                }
                let c = target.max(item.min_main).min(item.max_main.max(item.min_main)).max(0.0);
                violation += c - target;
                clamped.push((k, target, c));
            }
            for (k, target, c) in clamped {
                let item = &mut line[k];
                item.main = c;
                let freeze = if violation.abs() < 0.001 {
                    true
                } else if violation > 0.0 {
                    c > target
                } else {
                    c < target
                };
                if freeze {
                    item.frozen = true;
                }
            }
        }
    }

    // Section 9.4: the cross sizes. Each item is laid out at its main size.
    for item in items.iter_mut() {
        if row {
            let main = item.main;
            // The stretch in a container with a definite height needs no layout before it.
            item.stretched = if item.b.style.height.is_auto() { item_cross(cx, item.b, style, item_cb, &item.dims) } else { None };
            let h = item.stretched;
            layout_item(cx, item, main, item_cb, h);
        } else {
            let main = item.main;
            let h = main_height(item);
            let cs = &item.b.style;
            let w = match cx.ratio(item.b) {
                // The used main size and the ratio give an `auto` width that the stretch does not give.
                Some(ratio) if cs.width.is_auto() && item_cross(cx, item.b, style, item_cb, &item.dims).is_none() => {
                    let least = match item.b.kind {
                        BoxKind::Replaced(_) => 0.0,
                        _ if cs.scrolls() || !cs.min_width.is_auto() => 0.0,
                        _ => cx.intrinsic(item.b).0,
                    };
                    cx.clamp_width(item.b, ratio.width(main, &item.dims).max(least), content_w, &item.dims)
                }
                _ => column_item_width(cx, item, style, content_w, item_cb),
            };
            layout_item(cx, item, w, item_cb, h);
        }
        let frag = item.frag.as_ref().expect("the item has a fragment");
        item.cross = if row { frag.rect.height } else { frag.rect.width };
    }
    // The distance from the cross-start margin edge of an item in a row to its baseline.
    let baseline_of = |item: &Item| -> f32 {
        let frag = item.frag.as_ref().expect("the item has a fragment");
        let above = item.dims.margin.top + frag.as_box().and_then(|bf| bf.first_baseline).unwrap_or(frag.rect.height);
        if cross_flipped { item.cross + item.margin_cross(true) - above } else { above }
    };
    // The distance from the last baseline of an item to the cross-end margin edge.
    let last_baseline_of = |item: &Item| -> f32 {
        let frag = item.frag.as_ref().expect("the item has a fragment");
        let above = item.dims.margin.top + frag.as_box().and_then(|bf| bf.end_baseline.or(bf.last_baseline)).unwrap_or(frag.rect.height);
        if cross_flipped { above } else { item.cross + item.margin_cross(true) - above }
    };
    let mut line_cross: Vec<f32> = Vec::new();
    let mut line_baseline: Vec<[f32; 2]> = Vec::new();
    for &(s, e) in &lines {
        let line = &items[s..e];
        let mut max_cross = 0.0f32;
        // A baseline can be outside of its item: each of the distances can be negative.
        let (mut max_above, mut max_below) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        let (mut last_above, mut last_below) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        for item in line {
            let outer = item.cross + item.margin_cross(row);
            if on_baseline(item.b, style, false) {
                let above = baseline_of(item);
                max_above = max_above.max(above);
                max_below = max_below.max(outer - above);
            } else if on_baseline(item.b, style, true) {
                let below = last_baseline_of(item);
                last_below = last_below.max(below);
                last_above = last_above.max(outer - below);
            } else {
                max_cross = max_cross.max(outer);
            }
        }
        line_cross.push(max_cross.max(max_above + max_below).max(last_above + last_below));
        line_baseline.push([max_above, last_below]);
    }
    if lines.len() == 1 && !wrap {
        if let Some(c) = definite_cross {
            line_cross[0] = c;
        } else if row {
            // `min-height` and `max-height` of the container limit the line.
            line_cross[0] = cx.content_height(b, height, line_cross[0], cb.height, &dims);
        }
    }
    let cross_gaps = cross_gap * lines.len().saturating_sub(1) as f32;
    let lines_total: f32 = line_cross.iter().sum::<f32>() + cross_gaps;
    let cross_size = match definite_cross {
        Some(c) => c,
        // The one line of a container that does not wrap has the height of the container already.
        None if lines.len() == 1 && !wrap => lines_total,
        None => cx.content_height(b, height, lines_total, cb.height, &dims),
    };
    let free_cross = cross_size - lines_total;
    if matches!(style.align_content.kind, AlignKind::Normal | AlignKind::Stretch) && free_cross > 0.0 && !lines.is_empty() {
        let add = free_cross / lines.len() as f32;
        for c in &mut line_cross {
            *c += add;
        }
    }

    // Section 9.4, step 11: stretched items.
    for (li, &(s, e)) in lines.iter().enumerate() {
        for item in &mut items[s..e] {
            let cs = &item.b.style;
            let (cross_prop, auto_margin) = if row {
                (&cs.height, cs.margin_top.is_auto() || cs.margin_bottom.is_auto())
            } else {
                (&cs.width, cs.margin_left.is_auto() || cs.margin_right.is_auto())
            };
            // `stretch` is `auto` if the container has no definite cross size.
            let cross_prop = if *cross_prop == Size::Stretch && definite_cross.is_none() { &Size::Auto } else { cross_prop };
            let Some(calc) = cross_prop.of_auto() else { continue };
            if item.align(style) != Cross::Stretch || auto_margin {
                continue;
            }
            // An item with `calc-size(auto, ...)` stretches only in a line whose size does not come from the items:
            // the one line of a container with a definite cross size.
            if !cross_prop.is_auto() && (definite_cross.is_none() || wrap) {
                continue;
            }
            let target_border = (line_cross[li] - item.margin_cross(row)).max(0.0);
            // The height of the stretch is definite for the percentages in the item.
            if (target_border - item.cross).abs() < 0.01 && cross_prop.is_auto() && !(row && cx.reads_height(item.b)) {
                continue;
            }
            if row {
                let idims = item.dims;
                // `calc-size(auto, ...)`: `size` is the height of the stretch.
                let fill = calc.used((target_border - idims.bp_v()).max(0.0), item_cb.height, idims.bp_v(), cs.box_sizing);
                let h = cx.clamp_forced(item.b, fill, item.main, item_cb, &idims);
                if item.stretched.is_some_and(|s| (s - h).abs() < 0.01) {
                    continue;
                }
                let main = item.main;
                layout_item(cx, item, main, item_cb, Some(h));
                item.cross = item.frag.as_ref().map(|f| f.rect.height).unwrap_or(0.0);
            } else if !item.b.keeps_size() || cx.ratio(item.b).is_some() {
                let idims = item.dims;
                let fill = calc.used((target_border - idims.bp_h()).max(0.0), Some(item_cb.width), idims.bp_h(), cs.box_sizing);
                let w = cx.clamp_width(item.b, fill, item_cb.width, &idims);
                let h = main_height(item);
                layout_item(cx, item, w, item_cb, h);
                item.cross = item.frag.as_ref().map(|f| f.rect.width).unwrap_or(0.0);
            }
        }
    }

    // Section 9.5: the main axis.
    for &(s, e) in &lines {
        let line = &mut items[s..e];
        let n = line.len();
        let gaps = main_gap * n.saturating_sub(1) as f32;
        let used: f32 = line.iter().map(|i| i.outer_main(row)).sum::<f32>() + gaps;
        let free = main_size - used;
        let auto_count: usize = line
            .iter()
            .map(|i| {
                let cs = &i.b.style;
                let (a, z) = match (row, reverse) {
                    (true, false) => (&cs.margin_left, &cs.margin_right),
                    (true, true) => (&cs.margin_right, &cs.margin_left),
                    (false, false) => (&cs.margin_top, &cs.margin_bottom),
                    (false, true) => (&cs.margin_bottom, &cs.margin_top),
                };
                a.is_auto() as usize + z.is_auto() as usize
            })
            .sum();
        let (mut pos, mut between) = (0.0f32, 0.0f32);
        if auto_count > 0 && free > 0.0 {
            let each = free / auto_count as f32;
            for item in line.iter_mut() {
                let cs = &item.b.style;
                let (a, z) = match (row, reverse) {
                    (true, false) => (&cs.margin_left, &cs.margin_right),
                    (true, true) => (&cs.margin_right, &cs.margin_left),
                    (false, false) => (&cs.margin_top, &cs.margin_bottom),
                    (false, true) => (&cs.margin_bottom, &cs.margin_top),
                };
                if a.is_auto() {
                    item.auto_margins[0] = each;
                }
                if z.is_auto() {
                    item.auto_margins[1] = each;
                }
            }
        } else {
            let backward = matches!(style.flex_direction, FlexDirection::RowReverse | FlexDirection::ColumnReverse);
            // `left` and `right` are `start` in a column.
            let left = if row { !reverse } else { !backward };
            let v = match style.justify_content.kind {
                AlignKind::Right if !row => Alignment { kind: AlignKind::Start, ..style.justify_content },
                _ => style.justify_content,
            };
            (pos, between) = distribute(v, free, n, backward, left);
        }
        for item in line.iter_mut() {
            let margin_start = match (row, reverse) {
                (true, false) => item.dims.margin.left,
                (true, true) => item.dims.margin.right,
                (false, false) => item.dims.margin.top,
                (false, true) => item.dims.margin.bottom,
            };
            pos += item.auto_margins[0];
            item.main_pos = pos + margin_start;
            pos += item.outer_main(row) + item.auto_margins[1] + main_gap + between;
        }
        if reverse {
            for item in line.iter_mut() {
                let border_main = item.main + if row { item.dims.bp_h() } else { item.dims.bp_v() };
                item.main_pos = main_size - item.main_pos - border_main;
            }
        }
    }

    // Section 9.6: the cross axis.
    let n_lines = lines.len();
    let free_cross = cross_size - (line_cross.iter().sum::<f32>() + cross_gaps);
    let wrap_reverse = style.wrap() == FlexWrap::WrapReverse;
    let (mut line_pos, line_between) = distribute(style.align_content, free_cross, n_lines, wrap_reverse, !wrap_reverse);
    if n_lines == 1 && !wrap {
        line_pos = 0.0;
    }
    // The lines with the gaps between their items, for the rules in the gaps.
    let ruled = style.rules.shows();
    let mut ruled_lines: Vec<super::gaps::FlexLine> = Vec::new();
    for (li, &(s, e)) in lines.iter().enumerate() {
        let lc = line_cross[li];
        for item in &mut items[s..e] {
            let cs = &item.b.style;
            let m = &item.dims.margin;
            let (m_start, m_end, start, end) = match (row, cross_flipped) {
                (true, false) => (m.top, m.bottom, &cs.margin_top, &cs.margin_bottom),
                (true, true) => (m.bottom, m.top, &cs.margin_bottom, &cs.margin_top),
                (false, false) => (m.left, m.right, &cs.margin_left, &cs.margin_right),
                (false, true) => (m.right, m.left, &cs.margin_right, &cs.margin_left),
            };
            let (a_start, a_end) = (start.is_auto(), end.is_auto());
            let free = lc - item.cross - m_start - m_end;
            let offset = if a_start || a_end {
                match (a_start, a_end) {
                    (true, true) => free.max(0.0) / 2.0,
                    (true, false) => free.max(0.0),
                    _ => 0.0,
                }
            } else {
                match align_in(item.b, style, free) {
                    Cross::Start | Cross::Stretch => 0.0,
                    Cross::End => free,
                    Cross::Center => free / 2.0,
                    Cross::Baseline if row => line_baseline[li][0] - baseline_of(item),
                    Cross::Baseline => 0.0,
                    Cross::LastBaseline if row => free - (line_baseline[li][1] - last_baseline_of(item)),
                    Cross::LastBaseline => free,
                }
            };
            (item.auto_margins[2], item.auto_margins[3]) = match (a_start, a_end) {
                (true, true) => (offset, offset),
                (true, false) => (offset, 0.0),
                (false, true) => (0.0, free.max(0.0)),
                (false, false) => (0.0, 0.0),
            };
            item.cross_pos = line_pos + offset + m_start;
            if cross_flipped {
                item.cross_pos = cross_size - item.cross_pos - item.cross;
            }
        }
        if ruled {
            let start = if cross_flipped { cross_size - line_pos - lc } else { line_pos };
            let boxes: Vec<(f32, f32)> = items[s..e]
                .iter()
                .map(|item| {
                    let m = &item.dims.margin;
                    let before = item.auto_margins[usize::from(reverse)] + if row { m.left } else { m.top };
                    (item.main_pos - before, item.outer_main(row) + item.auto_margins[0] + item.auto_margins[1])
                })
                .collect();
            let between = boxes.windows(2).filter_map(|w| {
                let end = (w[0].0 + w[0].1).min(w[1].0 + w[1].1);
                let gap = w[0].0.max(w[1].0) - end;
                (gap > 0.01).then_some((end, gap))
            });
            let rtl = style.direction == Direction::Rtl;
            let mirror = |(at, size): (f32, f32), horizontal: bool| if rtl && horizontal { (content_w - at - size, size) } else { (at, size) };
            ruled_lines.push((mirror((start, lc), !row), between.map(|g| mirror(g, row)).collect()));
        }
        line_pos += lc + cross_gap + line_between;
    }

    // The fragment of the container.
    let content = if row { GSize::new(content_w, cross_size) } else { GSize::new(content_w, main_size) };
    let mut frag = cx.make_box(b, content, &dims, "flex");
    let (ox, oy) = (dims.content_x(), dims.content_y());
    let reading = matches!(style.reading_flow, ReadingFlow::FlexVisual | ReadingFlow::FlexFlow);
    if ruled || reading {
        let mut gaps = if ruled { Gaps::flex(&ruled_lines, usize::from(!row), main_size) } else { Gaps::default() };
        gaps.mirror = (style.direction == Direction::Rtl).then_some(content_w);
        if reading {
            // The visual order follows the reversed directions, and it does not follow `direction`, as in Chrome.
            let visual = style.reading_flow == ReadingFlow::FlexVisual;
            let backward = visual && matches!(style.flex_direction, FlexDirection::RowReverse | FlexDirection::ColumnReverse);
            let mut order: Vec<&(usize, usize)> = lines.iter().collect();
            if visual && wrap_reverse {
                order.reverse();
            }
            for &(s, e) in order {
                let line = items[s..e].iter().filter_map(|i| i.b.item_node());
                if backward { gaps.reading.extend(line.rev()) } else { gaps.reading.extend(line) }
            }
        }
        frag.children.extend(gaps.fragment(cx, ox, oy));
    }
    // The static position of a box out of flow is the place that it has as the only item (section 4.1).
    for c in b.children.iter().filter(|c| c.is_out_of_flow()) {
        let flip = |part: f32, reversed: bool| if reversed { 1.0 - part } else { part };
        let backward = matches!(style.flex_direction, FlexDirection::RowReverse | FlexDirection::ColumnReverse);
        use AlignKind as K;
        let main = match style.justify_content.kind {
            K::Center | K::SpaceAround | K::SpaceEvenly => 0.5,
            K::FlowEnd => 1.0,
            K::End => f32::from(u8::from(!backward)),
            K::Start => f32::from(u8::from(backward)),
            K::Left => f32::from(u8::from(if row { reverse } else { backward })),
            K::Right => f32::from(u8::from(if row { !reverse } else { backward })),
            _ => 0.0,
        };
        let cross = match align(c, style) {
            // The side of a baseline does not change with `wrap-reverse`.
            Cross::Baseline => f32::from(u8::from(style.wrap() == FlexWrap::WrapReverse)),
            Cross::LastBaseline => f32::from(u8::from(style.wrap() != FlexWrap::WrapReverse)),
            Cross::Start | Cross::Stretch => 0.0,
            Cross::End => 1.0,
            Cross::Center => 0.5,
        };
        let (main, cross) = (flip(main, reverse), flip(cross, cross_flipped));
        let anchor = if row { (main, cross) } else { (cross, main) };
        cx.push_abs_at(c, Point::new(ox + anchor.0 * content.width, oy + anchor.1 * content.height), anchor);
    }
    // The baseline of the container is the baseline of an item of the line that shows first: the first item with
    // `baseline`, or else the item that shows first (section 8.5). A reversed direction shows its last item first.
    let (s, e) = if style.wrap() == FlexWrap::WrapReverse { lines[lines.len() - 1] } else { lines[0] };
    let shown_first = if matches!(style.flex_direction, FlexDirection::RowReverse | FlexDirection::ColumnReverse) { e.saturating_sub(1) } else { s };
    let leader = (s..e).find(|i| on_baseline(items[*i].b, style, false)).unwrap_or(shown_first);
    let (last_s, last_e) = if style.flex_wrap == FlexWrap::WrapReverse { lines[0] } else { lines[lines.len() - 1] };
    let shown_last = if shown_first == s { last_e.saturating_sub(1) } else { last_s };
    let trailer = (last_s..last_e).rev().find(|i| on_baseline(items[*i].b, style, true)).unwrap_or(if row { last_s } else { shown_last });
    let mut first_baseline = None;
    let mut end_baseline = None;
    for (index, item) in items.into_iter().enumerate() {
        let Some(mut f) = item.frag else { continue };
        let (x, y) = if row { (item.main_pos, item.cross_pos) } else { (item.cross_pos, item.main_pos) };
        if let Some(bf) = f.as_box_mut() {
            // The used values of the `auto` margins.
            let [a, z, c, d] = item.auto_margins;
            let main = if reverse { [z, a] } else { [a, z] };
            let cross = if cross_flipped { [d, c] } else { [c, d] };
            let (across, down) = if row { (main, cross) } else { (cross, main) };
            let m = &mut bf.margin;
            m.left += across[0];
            m.right += across[1];
            m.top += down[0];
            m.bottom += down[1];
        }
        let (rx, ry) = cx.relative(&mut f, &item.b.style, item_cb, rtl);
        f.rect.x = ox + x + rx;
        f.rect.y = oy + y + ry;
        // An item without a baseline has its baseline at its bottom border edge (section 8.5).
        if index == leader {
            first_baseline = Some(f.rect.y + f.as_box().and_then(|bf| bf.first_baseline).unwrap_or(f.rect.height));
        }
        if index == trailer {
            end_baseline = Some(f.rect.y + f.as_box().and_then(|bf| bf.end_baseline.or(bf.last_baseline)).unwrap_or(f.rect.height));
        }
        for mut e in item.abs {
            e.pos.x += f.rect.x;
            e.pos.y += f.rect.y;
            cx.abs.push(e);
        }
        frag.children.push(f);
    }
    if let Some(bf) = frag.as_box_mut() {
        bf.first_baseline = first_baseline;
        bf.last_baseline = first_baseline;
        bf.end_baseline = end_baseline;
    }
    frag
}

/// The content height of a column item: the height of its content box after layout at the content-box width `w`,
/// if its height is `auto`.
fn column_content_height<'a>(item: &mut Item<'a>, cx: &mut LayoutCx<'a>, w: f32, cb: Cb) -> f32 {
    cx.begin_measure();
    let frag = cx.layout_box(item.b, w, Cb { width: cb.width, height: None }, BoxHeight::Content);
    cx.end_measure();
    (frag.rect.height - item.dims.bp_v()).max(0.0)
}
