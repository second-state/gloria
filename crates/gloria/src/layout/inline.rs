//! Inline layout: line boxes, line breaking, and vertical alignment (CSS 2.2 sections 9.4.2 and 10.8).

use super::block::Flow;
use super::float::FloatCtx;
use super::fragment::{BoxContent, BoxFrag, FragKind, Fragment, TextFrag};
use super::linebreak::{segments, SegKind, SegState, SpaceMode};
use super::tree::{BoxKind, LayoutBox};
use super::{Cb, Dims, LayoutCx};
use crate::dom::NodeId;
use crate::geom::{Point, Rect};
use crate::host::{FontId, FontMetrics};
use crate::style::*;
use std::rc::Rc;

/// The text of one text box, with the data that all its words share.
struct Run {
    style: Rc<ComputedStyle>,
    node: Option<NodeId>,
    font: FontId,
    metrics: FontMetrics,
    /// A long word can break between two characters.
    break_anywhere: bool,
}

/// One inline box.
struct IBox<'a> {
    b: &'a LayoutBox,
    dims: Dims,
    metrics: FontMetrics,
    line_height: f32,
}

enum Unit<'a> {
    Word { text: String, width: f32, run: usize, break_before: bool },
    /// White space. `collapsible` space goes away at the two ends of a line.
    Space { text: String, width: f32, run: usize, collapsible: bool },
    /// A forced line break. A `br` element with `clear` moves the next line below the floats.
    Newline(Clear),
    Open(usize),
    Close(usize),
    Atomic { b: &'a LayoutBox, frag: Option<Fragment>, dims: Dims, break_before: bool, abs: (usize, usize) },
    Float(&'a LayoutBox),
    Abs(&'a LayoutBox),
    /// A float that a line placed already.
    Done,
}

struct Collector<'a, 'c> {
    cx: &'c mut LayoutCx<'a>,
    units: Vec<Unit<'a>>,
    runs: Vec<Run>,
    boxes: Vec<IBox<'a>>,
    state: SegState,
    cb: Cb,
    /// The width that an atomic inline can have. It is infinite for the max-content width of the container:
    /// an inline-block then has its own max-content width.
    available: f32,
    /// True if the lines of the block container can wrap.
    parent_wraps: bool,
    /// The bytes of `units` that the layout pass counts (`super::meter`).
    bytes: usize,
}

/// The largest number of bytes of a text that `Collector::text` splits into units in one step. A text of a
/// script can have many megabytes, and its units need many times its size: between two steps, the collector
/// reads if the layout pass is above its limit.
const TEXT_PART: usize = 64 * 1024;

fn space_mode(ws: WhiteSpace) -> SpaceMode {
    match ws {
        WhiteSpace::Normal => SpaceMode { collapse: true, keep_newlines: false, wrap: true },
        WhiteSpace::Nowrap => SpaceMode { collapse: true, keep_newlines: false, wrap: false },
        WhiteSpace::Pre => SpaceMode { collapse: false, keep_newlines: true, wrap: false },
        WhiteSpace::PreWrap => SpaceMode { collapse: false, keep_newlines: true, wrap: true },
        WhiteSpace::PreLine => SpaceMode { collapse: true, keep_newlines: true, wrap: true },
    }
}

impl<'a> Collector<'a, '_> {
    /// Adds a unit, and counts its bytes in the layout pass.
    fn push(&mut self, unit: Unit<'a>) {
        let text = match &unit {
            Unit::Word { text, .. } | Unit::Space { text, .. } => text.capacity().max(super::meter::BLOCK),
            _ => 0,
        };
        // The list has room for two times its units after it grows, and it has its old place and its new
        // place in memory while it grows.
        let bytes = 2 * std::mem::size_of::<Unit>() + text;
        super::meter::add(bytes);
        self.bytes += bytes;
        self.units.push(unit);
    }

    fn collect(&mut self, children: &'a [LayoutBox]) {
        for c in children {
            // The pass is above its limit: the page does not use the result.
            if super::meter::over() {
                return;
            }
            match &c.kind {
                BoxKind::Text(text) => self.text(c, text),
                BoxKind::Br => {
                    self.push(Unit::Newline(c.style.clear));
                    self.state = SegState { after_space: true, last_char: None, space_wraps: None };
                }
                BoxKind::Marker(_) => {}
                _ if c.is_out_of_flow() => self.push(Unit::Abs(c)),
                _ if c.is_floating() => self.push(Unit::Float(c)),
                BoxKind::Inline => {
                    let k = self.boxes.len();
                    let dims = self.cx.dims(&c.style, self.cb.width);
                    let metrics = self.cx.metrics(&c.style);
                    let line_height = self.cx.line_height(&c.style);
                    self.boxes.push(IBox { b: c, dims, metrics, line_height });
                    self.push(Unit::Open(k));
                    // When the stack is low (`gloria_js::guard`), the inline box is empty.
                    if !crate::guard::stack_low() {
                        self.collect(&c.children);
                    }
                    self.push(Unit::Close(k));
                }
                _ => {
                    // An atomic inline: an inline-block, a replaced element, an inline table, an inline flex container.
                    let start = self.cx.abs.len();
                    let dims = self.cx.dims(&c.style, self.cb.width);
                    let frag = self.cx.layout_shrink(c, self.cb, self.available);
                    let end = self.cx.abs.len();
                    let wrap = space_mode(c.style.white_space).wrap || self.parent_wraps;
                    self.push(Unit::Atomic { b: c, frag: Some(frag), dims, break_before: wrap, abs: (start, end) });
                    self.state = SegState { after_space: false, last_char: None, space_wraps: None };
                }
            }
        }
    }

    fn text(&mut self, c: &'a LayoutBox, text: &str) {
        let style = &c.style;
        let mode = space_mode(style.white_space);
        let break_all = style.word_break == WordBreak::BreakAll;
        let mut run = None;
        let mut rest = text;
        while !rest.is_empty() && !super::meter::over() {
            // A long text goes in parts. A part can end in a word: the two parts of the word are two units
            // with no break between them, so the lines are the same.
            let mut cut = rest.len().min(TEXT_PART);
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            let (part, tail) = rest.split_at(cut);
            rest = tail;
            let segs = segments(part, mode, break_all, &mut self.state);
            if segs.is_empty() {
                continue;
            }
            let run = match run {
                Some(run) => run,
                None => {
                    self.runs.push(Run {
                        style: style.clone(),
                        node: c.node,
                        font: self.cx.font(style),
                        metrics: self.cx.metrics(style),
                        break_anywhere: mode.wrap
                            && (style.overflow_wrap == OverflowWrap::Anywhere || style.word_break != WordBreak::Normal),
                    });
                    *run.insert(self.runs.len() - 1)
                }
            };
            for seg in segs {
                match seg.kind {
                    SegKind::Word => {
                        let width = self.cx.measure(style, &seg.text);
                        self.push(Unit::Word { text: seg.text, width, run, break_before: seg.break_before });
                    }
                    SegKind::Space => {
                        let width = self.cx.measure(style, &seg.text);
                        self.push(Unit::Space { text: seg.text, width, run, collapsible: mode.collapse });
                    }
                    SegKind::Newline => self.push(Unit::Newline(Clear::None)),
                }
            }
        }
    }
}

/// The ascent and the descent of an inline box with the half-leading (CSS 2.2 section 10.8.1).
fn leaded(m: &FontMetrics, line_height: f32) -> (f32, f32) {
    let half = (line_height - (m.ascent + m.descent)) / 2.0;
    (m.ascent + half, m.descent + half)
}

/// How far the baseline of a box is above the baseline of its parent.
fn baseline_shift(style: &ComputedStyle, own: &FontMetrics, own_lh: f32, parent: &FontMetrics, parent_size: f32) -> f32 {
    match style.vertical_align {
        VerticalAlign::Baseline | VerticalAlign::Top | VerticalAlign::Bottom => 0.0,
        VerticalAlign::Sub => -0.2 * parent_size,
        VerticalAlign::Super => 0.34 * parent_size,
        VerticalAlign::Middle => parent.x_height / 2.0 - (own.ascent - own.descent) / 2.0,
        VerticalAlign::TextTop => parent.ascent - leaded(own, own_lh).0,
        VerticalAlign::TextBottom => leaded(own, own_lh).1 - parent.descent,
        VerticalAlign::Length(lp) => lp.px + lp.percent * own_lh,
    }
}

/// The inline box that is open during the build of a line.
struct OpenFrag {
    k: usize,
    /// The left border edge, in line coordinates.
    x: f32,
    shift: f32,
    left_edge: bool,
    children: Vec<Fragment>,
}

/// Lays out the inline-level children of a block container in lines.
pub fn layout_inline<'a>(
    cx: &mut LayoutCx<'a>,
    b: &'a LayoutBox,
    width: f32,
    cb_height: Option<f32>,
    floats: &mut FloatCtx,
    origin: Point,
) -> Flow {
    let cb = Cb { width: if width.is_finite() { width } else { 0.0 }, height: cb_height };
    let parent_wraps = space_mode(b.style.white_space).wrap;
    let (mut units, runs, boxes, unit_bytes) = {
        let mut col = Collector {
            cx,
            units: Vec::new(),
            runs: Vec::new(),
            boxes: Vec::new(),
            state: SegState { after_space: true, last_char: None, space_wraps: None },
            cb,
            available: width,
            parent_wraps,
            bytes: 0,
        };
        col.collect(&b.children);
        (col.units, col.runs, col.boxes, col.bytes)
    };

    let style = &b.style;
    let strut = cx.metrics(style);
    let strut_lh = cx.line_height(style);
    let measuring = !width.is_finite() || cx.is_sizing();
    let mut flow = Flow::default();
    let mut y = 0.0f32;
    let mut i = 0usize;
    let mut open: Vec<usize> = Vec::new();
    let mut first_line = true;

    // The loop stops if the pass is above its limit: the page does not use the result.
    while i < units.len() && !super::meter::over() {
        // The space between the floats for this line.
        let band = |floats: &FloatCtx, y: f32| -> (f32, f32) {
            if !width.is_finite() {
                return (0.0, f32::INFINITY);
            }
            let (l, r) = floats.band(origin.y + y, strut_lh, origin.x, origin.x + width);
            (l - origin.x, r - origin.x)
        };
        let (mut left, mut right) = band(floats, y);
        let indent = if first_line { style.text_indent.resolve(cb.width) } else { 0.0 };
        let mut w = indent;
        let mut end = units.len();
        let mut last_break: Option<usize> = None;
        let mut has_content = false;
        let mut forced = false;
        let mut line_clear = Clear::None;
        let mut deferred: Vec<&'a LayoutBox> = Vec::new();
        let mut retry_lower = false;
        let mut j = i;
        while j < units.len() {
            let avail = right - left;
            match &units[j] {
                Unit::Newline(clear) => {
                    line_clear = *clear;
                    end = j + 1;
                    forced = true;
                    break;
                }
                Unit::Float(fb) => {
                    let fb: &'a LayoutBox = fb;
                    if measuring {
                        let (min, max) = cx.outer_intrinsic(fb);
                        flow.max_line_width = flow.max_line_width.max(if width.is_finite() { min } else { max });
                    } else {
                        // A float goes on this line if the line is empty or if the float fits next to the content.
                        let fits = !has_content || {
                            cx.begin_measure();
                            let f = cx.layout_shrink(fb, cb, cb.width);
                            cx.end_measure();
                            let fw = f.rect.width + cx.dims(&fb.style, cb.width).margin.horizontal();
                            fb.style.clear == Clear::None && w + fw <= avail + 0.01
                        };
                        if fits {
                            let frag = cx.layout_float(fb, cb, floats, origin, y);
                            flow.fragments.push(frag);
                            (left, right) = band(floats, y);
                        } else {
                            deferred.push(fb);
                        }
                        // The float is handled: a line that starts again at this unit does not place it again.
                        units[j] = Unit::Done;
                    }
                }
                Unit::Done => {}
                Unit::Abs(_) => {}
                Unit::Open(k) => {
                    let d = &boxes[*k].dims;
                    w += d.margin.left + d.border.left + d.padding.left;
                }
                Unit::Close(k) => {
                    let d = &boxes[*k].dims;
                    w += d.margin.right + d.border.right + d.padding.right;
                }
                Unit::Space { width: sw, collapsible, .. } => {
                    if has_content || !*collapsible {
                        w += *sw;
                    }
                }
                Unit::Word { .. } | Unit::Atomic { .. } => {
                    let (uw, break_before, splittable) = match &units[j] {
                        Unit::Word { width, break_before, run, text } => {
                            (*width, *break_before, runs[*run].break_anywhere && text.chars().count() > 1)
                        }
                        Unit::Atomic { frag, dims, break_before, .. } => (
                            frag.as_ref().map(|f| f.rect.width).unwrap_or(0.0) + dims.margin.horizontal(),
                            *break_before,
                            false,
                        ),
                        _ => unreachable!(),
                    };
                    if break_before && has_content {
                        // The line can end before this unit. The inline boxes that open here go to the next line.
                        let mut bj = j;
                        while bj > i && matches!(units[bj - 1], Unit::Open(_)) {
                            bj -= 1;
                        }
                        last_break = Some(bj);
                    }
                    if w + uw > avail + 0.01 {
                        if has_content {
                            if let Some(bj) = last_break {
                                end = bj;
                                break;
                            }
                        } else if !floats.is_empty() && (left > 0.0 || right < width) && !measuring {
                            // The first unit does not fit next to the floats: the line goes below a float.
                            if let Some(next) = floats.next_bottom(origin.y + y) {
                                y = next - origin.y;
                                retry_lower = true;
                                break;
                            }
                        }
                        if splittable && (!has_content || last_break.is_none()) {
                            // A long word breaks between two characters.
                            let Unit::Word { text, run, break_before, .. } = &units[j] else { unreachable!() };
                            let (run, break_before) = (*run, *break_before);
                            let text = text.clone();
                            let st = runs[run].style.clone();
                            let room = avail - w;
                            let mut cut = text.chars().next().map(char::len_utf8).unwrap_or(0);
                            if has_content {
                                cut = 0;
                            }
                            for (idx, ch) in text.char_indices() {
                                let e = idx + ch.len_utf8();
                                if cx.measure(&st, &text[..e]) <= room + 0.01 {
                                    cut = e;
                                } else {
                                    break;
                                }
                            }
                            if cut == 0 {
                                // Nothing fits after the content of this line: the word starts the next line.
                                end = j;
                                break;
                            }
                            if cut < text.len() {
                                let head = text[..cut].to_string();
                                let tail = text[cut..].to_string();
                                let hw = cx.measure(&st, &head);
                                let tw = cx.measure(&st, &tail);
                                units[j] = Unit::Word { text: head, width: hw, run, break_before };
                                units.insert(j + 1, Unit::Word { text: tail, width: tw, run, break_before: true });
                                end = j + 1;
                                break;
                            }
                        }
                    }
                    w += uw;
                    has_content = true;
                }
            }
            j += 1;
        }
        if retry_lower {
            continue;
        }
        if end <= i {
            // The line must use one unit or more, or the loop does not end.
            end = i + 1;
        }
        let is_last = end >= units.len();
        let line = build_line(
            cx,
            LineInput {
                b,
                units: &mut units,
                runs: &runs,
                boxes: &boxes,
                range: (i, end),
                open: &mut open,
                strut: &strut,
                strut_lh,
                left: left + indent,
                right,
                y,
                forced,
                is_last,
                container_width: width,
                cb,
            },
        );
        i = end;
        if let Some(line) = line {
            flow.max_line_width = flow.max_line_width.max(line.content_width + indent);
            if flow.first_baseline.is_none() {
                flow.first_baseline = Some(y + line.baseline);
            }
            flow.last_baseline = Some(y + line.baseline);
            y += line.fragment.rect.height;
            flow.fragments.push(line.fragment);
            first_line = false;
        }
        for fb in deferred {
            let frag = cx.layout_float(fb, cb, floats, origin, y);
            flow.fragments.push(frag);
        }
        if line_clear != Clear::None && width.is_finite() {
            y = y.max(floats.clear_y(line_clear) - origin.y);
        }
    }
    flow.height = y;
    // The units go away with this function.
    super::meter::sub(unit_bytes);
    flow
}

struct LineInput<'a, 'u> {
    b: &'a LayoutBox,
    units: &'u mut Vec<Unit<'a>>,
    runs: &'u [Run],
    boxes: &'u [IBox<'a>],
    range: (usize, usize),
    /// The inline boxes that are open at the start of the line. The function updates the list for the next line.
    open: &'u mut Vec<usize>,
    strut: &'u FontMetrics,
    strut_lh: f32,
    left: f32,
    right: f32,
    y: f32,
    forced: bool,
    is_last: bool,
    container_width: f32,
    cb: Cb,
}

struct Line {
    fragment: Fragment,
    baseline: f32,
    content_width: f32,
}

/// The vertical data of one atomic inline on a line.
#[derive(Clone, Copy)]
struct AtomV {
    /// The distance from the baseline of the line up to the top of the margin box. `None` for `top` and `bottom`.
    above: Option<f32>,
    height: f32,
    align: VerticalAlign,
}

fn build_line<'a>(cx: &mut LayoutCx<'a>, input: LineInput<'a, '_>) -> Option<Line> {
    let LineInput { b, units, runs, boxes, range, open, strut, strut_lh, left, right, y, forced, is_last, container_width, cb } =
        input;
    let style = &b.style;
    let (start, end) = range;

    // Find the last unit with content: collapsible spaces after it go away.
    let mut last_content = None;
    let mut first_content = None;
    let mut has_edges = false;
    for (idx, u) in units[start..end].iter().enumerate() {
        match u {
            Unit::Word { .. } | Unit::Atomic { .. } => {
                last_content = Some(start + idx);
                first_content.get_or_insert(start + idx);
            }
            Unit::Space { collapsible: false, .. } => {
                last_content = Some(start + idx);
                first_content.get_or_insert(start + idx);
            }
            Unit::Open(k) | Unit::Close(k) => {
                let d = &boxes[*k].dims;
                let (l, r) = match u {
                    Unit::Open(_) => (d.margin.left, d.border.left + d.padding.left),
                    _ => (d.margin.right, d.border.right + d.padding.right),
                };
                if l != 0.0 || r != 0.0 {
                    has_edges = true;
                }
            }
            _ => {}
        }
    }
    let empty = last_content.is_none() && !has_edges && !forced;

    // Pass 1: the height of the line. Positions are distances above the baseline of the line.
    let (strut_a, strut_d) = leaded(strut, strut_lh);
    let mut max_a = strut_a;
    let mut max_d = strut_d;
    // The stack of open inline boxes: the box, and the shift of its baseline.
    let mut stack: Vec<(usize, f32)> = Vec::new();
    let parent_of = |stack: &Vec<(usize, f32)>| -> (FontMetrics, f32, f32) {
        match stack.last() {
            Some((k, shift)) => (boxes[*k].metrics, boxes[*k].b.style.font_size, *shift),
            None => (*strut, style.font_size, 0.0),
        }
    };
    let enter = |k: usize, stack: &mut Vec<(usize, f32)>, max_a: &mut f32, max_d: &mut f32| {
        let (pm, psize, pshift) = parent_of(stack);
        let ib = &boxes[k];
        let shift = pshift + baseline_shift(&ib.b.style, &ib.metrics, ib.line_height, &pm, psize);
        let (a, d) = leaded(&ib.metrics, ib.line_height);
        *max_a = max_a.max(shift + a);
        *max_d = max_d.max(d - shift);
        stack.push((k, shift));
    };
    for k in open.iter() {
        enter(*k, &mut stack, &mut max_a, &mut max_d);
    }
    let mut atoms: Vec<AtomV> = Vec::new();
    for u in units[start..end].iter() {
        match u {
            Unit::Open(k) => enter(*k, &mut stack, &mut max_a, &mut max_d),
            Unit::Close(_) => {
                stack.pop();
            }
            Unit::Atomic { b: ab, frag: Some(frag), dims, .. } => {
                let (pm, psize, pshift) = parent_of(&stack);
                let h = frag.rect.height + dims.margin.vertical();
                // The baseline of an inline-block is its last line, unless it clips or has no line.
                let own_baseline = frag
                    .as_box()
                    .filter(|bf| !bf.style.clips_overflow() && !matches!(ab.kind, BoxKind::Replaced(_)))
                    .and_then(|bf| bf.last_baseline)
                    .map(|v| v + dims.margin.top)
                    .unwrap_or(h);
                let align = ab.style.vertical_align;
                let above = match align {
                    VerticalAlign::Baseline => Some(pshift + own_baseline),
                    VerticalAlign::Sub => Some(pshift - 0.2 * psize + own_baseline),
                    VerticalAlign::Super => Some(pshift + 0.34 * psize + own_baseline),
                    VerticalAlign::Length(lp) => Some(pshift + lp.px + lp.percent * cx.line_height(&ab.style) + own_baseline),
                    VerticalAlign::Middle => Some(pshift + pm.x_height / 2.0 + h / 2.0),
                    VerticalAlign::TextTop => Some(pshift + pm.ascent),
                    VerticalAlign::TextBottom => Some(pshift - pm.descent + h),
                    VerticalAlign::Top | VerticalAlign::Bottom => None,
                };
                if let Some(a) = above {
                    max_a = max_a.max(a);
                    max_d = max_d.max(h - a);
                }
                atoms.push(AtomV { above, height: h, align });
            }
            _ => {}
        }
    }
    for a in &atoms {
        if a.above.is_none() && a.height > max_a + max_d {
            if a.align == VerticalAlign::Bottom {
                max_a = a.height - max_d;
            } else {
                max_d = a.height - max_a;
            }
        }
    }
    let line_height = max_a + max_d;
    let baseline = max_a;

    if empty {
        // A line without content has no height. The open inline boxes stay open; boxes out of flow are recorded.
        for u in units[start..end].iter() {
            match u {
                Unit::Open(k) => open.push(*k),
                Unit::Close(_) => {
                    open.pop();
                }
                Unit::Abs(ab) => cx.push_abs(ab, Point::new(left, y)),
                _ => {}
            }
        }
        return None;
    }

    // Pass 2: the widths, for the alignment.
    let mut content_width = 0.0f32;
    let mut spaces = 0usize;
    {
        let mut seen = false;
        for (idx, u) in units[start..end].iter().enumerate() {
            let idx = start + idx;
            match u {
                Unit::Word { width, .. } => {
                    content_width += width;
                    seen = true;
                }
                Unit::Atomic { frag: Some(frag), dims, .. } => {
                    content_width += frag.rect.width + dims.margin.horizontal();
                    seen = true;
                }
                Unit::Space { width, collapsible, text, .. } => {
                    let inside = seen && last_content.is_some_and(|l| idx < l);
                    if !*collapsible || inside {
                        content_width += width;
                        if inside {
                            spaces += text.len();
                        }
                    }
                }
                Unit::Open(k) => {
                    let d = &boxes[*k].dims;
                    content_width += d.margin.left + d.border.left + d.padding.left;
                }
                Unit::Close(k) => {
                    let d = &boxes[*k].dims;
                    content_width += d.margin.right + d.border.right + d.padding.right;
                }
                _ => {}
            }
        }
    }
    let avail = right - left;
    let free = if container_width.is_finite() { (avail - content_width).max(0.0) } else { 0.0 };
    let mut justify = 0.0;
    let offset = match style.text_align {
        TextAlign::Right | TextAlign::End => free,
        TextAlign::Center | TextAlign::WebkitCenter => free / 2.0,
        TextAlign::Justify => {
            if !is_last && !forced && spaces > 0 {
                justify = free / spaces as f32;
            }
            0.0
        }
        TextAlign::Left | TextAlign::Start => 0.0,
    };

    // Pass 3: the fragments. Coordinates are relative to the line box.
    let mut x = left + offset;
    let mut line_children: Vec<Fragment> = Vec::new();
    let mut frames: Vec<OpenFrag> = Vec::new();
    let mut shifts: Vec<(usize, f32)> = Vec::new();
    let open_frame = |k: usize, x: &mut f32, left_edge: bool, frames: &mut Vec<OpenFrag>, shifts: &mut Vec<(usize, f32)>| {
        let (pm, psize, pshift) = match shifts.last() {
            Some((pk, shift)) => (boxes[*pk].metrics, boxes[*pk].b.style.font_size, *shift),
            None => (*strut, style.font_size, 0.0),
        };
        let ib = &boxes[k];
        let shift = pshift + baseline_shift(&ib.b.style, &ib.metrics, ib.line_height, &pm, psize);
        if left_edge {
            *x += ib.dims.margin.left;
        }
        frames.push(OpenFrag { k, x: *x, shift, left_edge, children: Vec::new() });
        shifts.push((k, shift));
        if left_edge {
            *x += ib.dims.border.left + ib.dims.padding.left;
        }
    };
    for k in open.iter() {
        open_frame(*k, &mut x, false, &mut frames, &mut shifts);
    }
    // The text that is in work: consecutive words and spaces of one run make one text fragment.
    struct Pending {
        run: usize,
        x: f32,
        text: String,
        width: f32,
    }
    let mut pending: Option<Pending> = None;
    let flush = |pending: &mut Option<Pending>, frames: &mut Vec<OpenFrag>, line_children: &mut Vec<Fragment>, shift: f32| {
        if let Some(p) = pending.take() {
            let run = &runs[p.run];
            let frag = Fragment::new(
                Rect::new(p.x, baseline - shift - run.metrics.ascent, p.width, run.metrics.ascent + run.metrics.descent),
                FragKind::Text(Box::new(TextFrag {
                    text: p.text,
                    style: run.style.clone(),
                    node: run.node,
                    font: run.font,
                    ascent: run.metrics.ascent,
                    justify,
                })),
                Vec::new(),
            );
            match frames.last_mut() {
                Some(f) => f.children.push(frag),
                None => line_children.push(frag),
            }
        }
    };
    let close_frame = |x: &mut f32, right_edge: bool, frames: &mut Vec<OpenFrag>, line_children: &mut Vec<Fragment>, cx: &LayoutCx| {
        let Some(frame) = frames.pop() else { return };
        let ib = &boxes[frame.k];
        let d = &ib.dims;
        if right_edge {
            *x += d.padding.right + d.border.right;
        }
        let top = baseline - frame.shift - ib.metrics.ascent - d.padding.top - d.border.top;
        let height = ib.metrics.ascent + ib.metrics.descent + d.bp_v();
        let (rx, ry) = cx.relative_offset(&ib.b.style, cb);
        let rect = Rect::new(frame.x, top, *x - frame.x, height);
        let mut border = d.border;
        let mut padding = d.padding;
        if !frame.left_edge {
            border.left = 0.0;
            padding.left = 0.0;
        }
        if !right_edge {
            border.right = 0.0;
            padding.right = 0.0;
        }
        let mut frag = Fragment::new_box(
            Rect::new(rect.x + rx, rect.y + ry, rect.width, rect.height),
            BoxFrag {
                style: ib.b.style.clone(),
                node: ib.b.node,
                border,
                padding,
                content: BoxContent::None,
                inline: true,
                first_baseline: None,
                last_baseline: None,
                overflow: Rect::default(),
                sticky: Default::default(),
                role: "inline",
            },
        );
        for mut c in frame.children {
            c.rect.x -= rect.x;
            c.rect.y -= rect.y;
            frag.children.push(c);
        }
        if right_edge {
            *x += d.margin.right;
        }
        match frames.last_mut() {
            Some(f) => f.children.push(frag),
            None => line_children.push(frag),
        }
    };

    let mut seen = false;
    let mut atom_index = 0;
    #[allow(clippy::needless_range_loop)] // The body reads and replaces units by index.
    for idx in start..end {
        let cur_shift = shifts.last().map(|s| s.1).unwrap_or(0.0);
        match &mut units[idx] {
            Unit::Word { text, width, run, .. } => {
                seen = true;
                match &mut pending {
                    Some(p) if p.run == *run => {
                        p.text.push_str(text);
                        p.width += *width;
                    }
                    _ => {
                        flush(&mut pending, &mut frames, &mut line_children, cur_shift);
                        pending = Some(Pending { run: *run, x, text: text.clone(), width: *width });
                    }
                }
                x += *width;
            }
            Unit::Space { text, width, run, collapsible } => {
                let inside = seen && last_content.is_some_and(|l| idx < l);
                if !*collapsible || inside {
                    let w = *width + if inside { justify * text.len() as f32 } else { 0.0 };
                    match &mut pending {
                        Some(p) if p.run == *run => {
                            p.text.push_str(text);
                            p.width += w;
                        }
                        _ => {
                            flush(&mut pending, &mut frames, &mut line_children, cur_shift);
                            pending = Some(Pending { run: *run, x, text: text.clone(), width: w });
                        }
                    }
                    x += w;
                    if !*collapsible {
                        seen = true;
                    }
                }
            }
            Unit::Open(k) => {
                flush(&mut pending, &mut frames, &mut line_children, cur_shift);
                let k = *k;
                open_frame(k, &mut x, true, &mut frames, &mut shifts);
                open.push(k);
            }
            Unit::Close(_) => {
                flush(&mut pending, &mut frames, &mut line_children, cur_shift);
                close_frame(&mut x, true, &mut frames, &mut line_children, cx);
                shifts.pop();
                open.pop();
            }
            Unit::Atomic { b: ab, frag, dims, abs, .. } => {
                flush(&mut pending, &mut frames, &mut line_children, cur_shift);
                seen = true;
                let Some(mut frag) = frag.take() else { continue };
                let v = atoms[atom_index];
                atom_index += 1;
                let top = match v.above {
                    Some(a) => baseline - a,
                    None if v.align == VerticalAlign::Bottom => line_height - v.height,
                    None => 0.0,
                };
                let (rx, ry) = cx.relative_offset(&ab.style, cb);
                frag.rect.x = x + dims.margin.left + rx;
                frag.rect.y = top + dims.margin.top + ry;
                x += frag.rect.width + dims.margin.horizontal();
                // The positioned boxes inside the atomic inline: their static positions move with it.
                let (s, e) = *abs;
                let e = e.min(cx.abs.len());
                for entry in &mut cx.abs[s.min(e)..e] {
                    entry.pos.x += frag.rect.x;
                    entry.pos.y += frag.rect.y + y;
                }
                match frames.last_mut() {
                    Some(f) => f.children.push(frag),
                    None => line_children.push(frag),
                }
            }
            Unit::Abs(ab) => {
                let ab: &'a LayoutBox = ab;
                // A box that was block-level has its static position at the start of the line. If the line has
                // content before the box, the position is below the line: the box would start a new line there
                // (CSS 2.2, section 10.6.4: the position that the box has with `position: static`).
                let block_level = !ab.style.was_inline;
                let sx = if block_level { left } else { x };
                let sy = if block_level && seen { y + line_height } else { y };
                cx.push_abs(ab, Point::new(sx, sy));
            }
            Unit::Newline(_) | Unit::Float(_) | Unit::Done => {}
        }
    }
    let cur_shift = shifts.last().map(|s| s.1).unwrap_or(0.0);
    flush(&mut pending, &mut frames, &mut line_children, cur_shift);
    // The inline boxes that are still open continue on the next line: their fragments have no right edge.
    while !frames.is_empty() {
        close_frame(&mut x, false, &mut frames, &mut line_children, cx);
    }

    if style.text_overflow == TextOverflow::Ellipsis
        && style.overflow_x != Overflow::Visible
        && container_width.is_finite()
        && !cx.is_measuring()
        && x > right + 0.01
    {
        // The content of the line is wider than the line: an ellipsis replaces the end of the content.
        const ELLIPSIS: &str = "\u{2026}";
        let width = cx.measure(style, ELLIPSIS);
        let mut first = true;
        if let Some(end) = cut_line(cx, &mut line_children, right - width, &mut first) {
            line_children.push(Fragment::new(
                Rect::new(end, baseline - strut.ascent, width, strut.ascent + strut.descent),
                FragKind::Text(Box::new(TextFrag {
                    text: ELLIPSIS.to_string(),
                    style: b.style.clone(),
                    node: None,
                    font: cx.font(style),
                    ascent: strut.ascent,
                    justify: 0.0,
                })),
                Vec::new(),
            ));
        }
    }

    let line_width = if container_width.is_finite() { container_width } else { content_width };
    let fragment =
        Fragment::new(Rect::new(0.0, y, line_width, line_height), FragKind::Line, line_children);
    Some(Line { fragment, baseline, content_width })
}

/// Removes the content of a line after `limit` (`text-overflow: ellipsis`). The fragment that crosses the limit
/// becomes shorter: a text fragment keeps the characters that fit, and an atomic inline goes away.
/// The first character or atomic inline of the line always stays. `first` is true until one stays.
/// Returns the place where the content ends now, or `None` if all the content is before the limit.
fn cut_line(cx: &mut LayoutCx, children: &mut Vec<Fragment>, limit: f32, first: &mut bool) -> Option<f32> {
    if crate::guard::stack_low() {
        return None;
    }
    for i in 0..children.len() {
        let c = &mut children[i];
        if c.rect.right() <= limit + 0.01 {
            *first = false;
            continue;
        }
        let x = c.rect.x;
        let (keep, end) = match &mut c.kind {
            FragKind::Text(t) => {
                let st = t.style.clone();
                let mut cut = 0;
                let mut width = 0.0;
                for (idx, ch) in t.text.char_indices() {
                    let e = idx + ch.len_utf8();
                    let w = cx.measure(&st, &t.text[..e]);
                    if w <= limit - x + 0.01 || (*first && idx == 0) {
                        cut = e;
                        width = w;
                    } else {
                        break;
                    }
                }
                t.text.truncate(cut);
                c.rect.width = width;
                (cut > 0, x + width)
            }
            FragKind::Box(bf) if bf.inline => {
                let end = cut_line(cx, &mut c.children, limit - x, first).unwrap_or((limit - x).max(0.0));
                c.rect.width = end;
                (true, x + end)
            }
            // An atomic inline, or a line.
            _ if *first => {
                *first = false;
                continue;
            }
            _ => (false, x),
        };
        children.truncate(if keep { i + 1 } else { i });
        return Some(end);
    }
    None
}
