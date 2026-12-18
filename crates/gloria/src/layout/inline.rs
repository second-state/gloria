//! Inline layout: line boxes, line breaking, and vertical alignment (CSS 2.2 sections 9.4.2 and 10.8).

use super::block::Flow;
use super::float::{FloatCtx, FloatRun};
use super::fragment::{BoxContent, BoxFrag, FragKind, Fragment, Slice, TextFrag};
use super::linebreak::{cluster_start, is_wide, pieces, segments, Finder, SegKind, SegState, SpaceMode, Tailor, FINDER_BYTES_PER_CHAR, TAB};
use super::tree::{BoxKind, Control, LayoutBox, LineText, Replaced};
use super::{layout_unit, AbsPending, Cb, Dims, LayoutCx};
use crate::dom::NodeId;
use crate::geom::{Edges, Point, Rect};
use crate::bidi::{self, Bracket, Class};
use crate::host::{FontId, FontMetrics};
use crate::style::*;
use crate::writing::{Mode, TextFlow};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

mod autospace;
mod emphasis;
mod first;
mod hanging;
mod insets;
pub(super) mod intrinsic;
mod quirk;
mod ruby;

use emphasis::Mark;
use first::{Prepared, Rest};
use ruby::{place_pairs, spread, Extent, Pair};

/// The text of one text box, with the data that all its words share.
struct Run {
    style: Rc<ComputedStyle>,
    node: Option<NodeId>,
    font: FontId,
    metrics: FontMetrics,
    /// The distance from the top of the text to its alphabetic baseline.
    ascent: f32,
    /// The lines of the text can wrap.
    wrap: bool,
    /// A soft hyphen shows a hyphen at the end of a line.
    hyphens: bool,
    /// A long word can break between two characters (`overflow-wrap`).
    break_anywhere: bool,
    /// The min-content width of the text reads the breaks of `break_anywhere` (`overflow-wrap: anywhere`).
    anywhere_min: bool,
    /// The emphasis mark of the characters.
    mark: Option<Box<Mark>>,
    /// For text with marks of `-webkit-text-security` (`LayoutBox::hidden`).
    hidden: Option<Rc<[u32]>>,
}

impl Run {
    /// The range in the text of the node for a range of the text that shows.
    fn source(&self, src: (u32, u32)) -> (u32, u32) {
        let Some(list) = &self.hidden else { return src };
        let mark = self.style.inherited.text.security.mark().map_or(1, char::len_utf8);
        let at = |at: u32| list.get(at as usize / mark).or(list.last()).copied().unwrap_or(0);
        (at(src.0), at(src.1))
    }
}

/// One inline box.
struct IBox<'a> {
    b: &'a LayoutBox,
    /// The style of the box on the line in work (`first`).
    style: &'a Rc<ComputedStyle>,
    dims: Dims,
    metrics: FontMetrics,
    line_height: f32,
    /// The box is the base of a ruby pair.
    pair: Option<usize>,
}

impl IBox<'_> {
    /// The margin, the border, and the padding at the start of the box: at the right in a box from right to left.
    fn start_edge(&self) -> f32 {
        let d = &self.dims;
        if self.b.style.direction == Direction::Rtl {
            d.margin.right + d.border.right + d.padding.right
        } else {
            d.margin.left + d.border.left + d.padding.left
        }
    }

    /// The margin, the border, and the padding at the end of the box.
    fn end_edge(&self) -> f32 {
        let d = &self.dims;
        if self.b.style.direction == Direction::Rtl {
            d.margin.left + d.border.left + d.padding.left
        } else {
            d.margin.right + d.border.right + d.padding.right
        }
    }

    /// The room that the start of the box takes from a line. With `box-decoration-break: clone`, the box has its two
    /// edges on each of its lines: a line that has the box keeps the room for the end edge too.
    fn open_room(&self) -> f32 {
        self.start_edge() + if self.clones() { self.end_edge() } else { 0.0 }
    }

    /// The room that the end of the box takes from a line.
    fn close_room(&self) -> f32 {
        if self.clones() { 0.0 } else { self.end_edge() }
    }

    fn clones(&self) -> bool {
        self.b.style.box_decoration_break == BoxDecorationBreak::Clone
    }
}

/// A part of the inline content. `level` is the embedding level of the Unicode Bidirectional Algorithm
/// (`resolve_bidi`): a word or a space has one level.
enum Unit<'a> {
    /// Text without white space, before `split_words` makes words of it. `first` is the index of its first
    /// character in the finder of the collector.
    Raw { text: String, run: usize, break_before: bool, src: (u32, u32), first: u32 },
    /// Text without a break opportunity inside it. `shy`: the word ends with a soft hyphen, and a hyphen shows
    /// if a line ends after the word.
    Word { text: String, width: f32, run: usize, break_before: bool, level: u8, src: (u32, u32), shy: bool },
    /// White space. `collapsible` space goes away at the two ends of a line. `solid`: the space is one preserved
    /// space of `break-spaces`; it takes room on its line, and a line can break after it. A preserved tab is a
    /// space unit with the text `TAB`: the line that it is on gives it its width (`tab_width`).
    Space { text: String, width: f32, run: usize, collapsible: bool, solid: bool, level: u8, src: (u32, u32) },
    /// A forced line break. A `br` element with `clear` moves the next line below the floats. The second part
    /// is the place of the break in the document: the run of the text or of the `br` element, and the byte
    /// offset in the text. The line gets an empty text fragment for it, so that the place has a rectangle.
    Newline(Clear, Option<(usize, u32)>),
    Open(usize),
    Close(usize),
    Atomic { b: &'a LayoutBox, frag: Option<Fragment>, dims: Dims, break_before: bool, abs: (usize, usize), level: u8 },
    Float(&'a LayoutBox),
    Abs(&'a LayoutBox),
    /// A float that a line placed already.
    Done,
    /// The start and the end of the base of a ruby pair (`ruby`). The level is the level of the text around the
    /// pair, or `None` if the bidirectional algorithm did not run.
    PairOpen(usize, Option<u8>),
    PairClose(usize),
    /// Space that goes away at the two ends of a line: `text-autospace`, and the overhang of an annotation as a negative
    /// width.
    Soft(f32),
    /// Empty space in a ruby base or in an annotation.
    Gap { width: f32, level: u8 },
}

struct Collector<'a, 'c> {
    cx: &'c mut LayoutCx<'a>,
    units: Vec<Unit<'a>>,
    runs: Vec<Run>,
    boxes: Vec<IBox<'a>>,
    pairs: Vec<Pair<'a>>,
    /// Not zero in a ruby base and in an annotation: a forced line break does nothing there.
    one_line: usize,
    /// The baseline of the lines is the center line of the text (`is_central`).
    central: bool,
    state: SegState,
    /// The characters of the content, for the break opportunities.
    finder: Finder,
    cb: Cb,
    /// The width that an atomic inline can have. It is infinite for the max-content width of the container:
    /// an inline-block then has its own max-content width.
    available: f32,
    /// True if the lines of the block container can wrap.
    parent_wraps: bool,
    /// The bytes of `units` that the layout pass counts (`super::meter`).
    bytes: usize,
    /// The inline boxes around the next unit that contain the absolute boxes and the fixed boxes.
    containers: [Option<usize>; 2],
    /// The boxes out of flow whose containing block is an inline box, with the index of that inline box.
    contained: Vec<(*const LayoutBox, usize)>,
    /// The collector makes the units of a first line with a `::first-line` style (`first`).
    on_first_line: bool,
    /// The units of the lines after such a line: the atomic inlines and the floats that the first pass laid out.
    rest: Option<Rest>,
    /// The texts that are different on the first line: the run, the offset of the text box, and the text.
    texts: Vec<(usize, u32, &'a LineText)>,
}

/// The largest number of bytes of a text that `Collector::text` splits into units in one step. A text of a
/// script can have many megabytes, and its units need many times its size: between two steps, the collector
/// reads if the layout pass is above its limit.
const TEXT_PART: usize = 64 * 1024;

/// The width of a tab at the distance `at` from the start edge of the block container: it ends at a tab stop, and
/// it is not narrower than one half of the width of a `0` (CSS Text 3, section 4.2).
fn tab_width(cx: &mut LayoutCx, style: &ComputedStyle, at: f32) -> f32 {
    let size = match style.inherited.text.tab_size {
        TabSize::Number(n) => n * cx.measure(style, " "),
        TabSize::Px(v) => v,
    };
    if size <= 0.0 {
        return 0.0;
    }
    let least = (cx.measure(style, "0") - style.letter_spacing) / 2.0;
    let stop = ((at + least) / size).ceil() * size;
    if stop > at { stop - at } else { size }
}

fn space_mode(style: &ComputedStyle) -> SpaceMode {
    use WhiteSpaceCollapse as C;
    let c = style.white_space_collapse;
    let wrap = style.text_wrap_mode == TextWrapMode::Wrap;
    SpaceMode {
        collapse: matches!(c, C::Collapse | C::PreserveBreaks),
        keep_newlines: matches!(c, C::Preserve | C::PreserveBreaks | C::BreakSpaces),
        wrap,
        break_spaces: c == C::BreakSpaces && wrap,
    }
}

impl<'a> Collector<'a, '_> {
    /// Adds a unit, and counts its bytes in the layout pass.
    fn push(&mut self, unit: Unit<'a>) {
        let text = match &unit {
            Unit::Raw { text, .. } | Unit::Word { text, .. } | Unit::Space { text, .. } => text.capacity().max(super::meter::BLOCK),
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
            let line = c.line.as_deref().filter(|_| self.on_first_line);
            let style = line.map_or(&c.style, |l| &l.style);
            match &c.kind {
                BoxKind::Text(text) => {
                    let other = line.and_then(|l| l.text.as_ref());
                    let runs = self.runs.len();
                    self.text(c, style, other.map_or(text, |t| &t.text));
                    if let Some(other) = other.filter(|_| self.runs.len() > runs) {
                        self.texts.push((runs, c.text_start, other));
                    }
                }
                BoxKind::Br if self.one_line > 0 => {}
                BoxKind::Br => {
                    let mark = c.node.map(|_| {
                        self.runs.push(Run {
                            style: c.style.clone(),
                            node: c.node,
                            font: self.cx.font(&c.style),
                            metrics: self.cx.metrics_on(&c.style, self.central),
                            ascent: self.cx.metrics(&c.style).ascent,
                            wrap: false,
                            hyphens: false,
                            break_anywhere: false,
                            anywhere_min: false,
                            mark: None,
                            hidden: None,
                        });
                        super::meter::add(std::mem::size_of::<Run>());
                        self.bytes += std::mem::size_of::<Run>();
                        (self.runs.len() - 1, 0)
                    });
                    self.push(Unit::Newline(c.style.clear_side(), mark));
                    self.finder.boundary();
                    self.state = SegState { after_space: true, in_word: false, space_wraps: None };
                }
                BoxKind::Marker(_) => {}
                _ if c.is_out_of_flow() => {
                    self.contain(c);
                    self.push(Unit::Abs(c));
                }
                _ if c.is_floating() => {
                    let done = self.rest.as_mut().is_some_and(|r| r.floats.next().unwrap_or(false));
                    self.push(if done { Unit::Done } else { Unit::Float(c) });
                }
                BoxKind::Inline => {
                    let k = self.boxes.len();
                    let mut dims = self.cx.dims(style, self.cb.width);
                    if c.cut != (false, false) && style.box_decoration_break != BoxDecorationBreak::Clone {
                        let (left, right) = if style.direction == Direction::Rtl { (c.cut.1, c.cut.0) } else { c.cut };
                        for e in [&mut dims.margin, &mut dims.border, &mut dims.padding] {
                            e.left = if left { 0.0 } else { e.left };
                            e.right = if right { 0.0 } else { e.right };
                        }
                    }
                    let metrics = self.cx.metrics_on(style, self.central);
                    let line_height = self.cx.line_height(style);
                    self.boxes.push(IBox { b: c, style, dims, metrics, line_height, pair: None });
                    self.push(Unit::Open(k));
                    let around = self.containers;
                    if let Some(fixed) = self.cx.abs_container(c) {
                        self.containers = [Some(k), if fixed { Some(k) } else { around[1] }];
                    }
                    // When the stack is low (`gloria_js::guard`), the inline box is empty.
                    if !crate::guard::stack_low() {
                        self.collect(&c.children);
                    }
                    self.containers = around;
                    self.push(Unit::Close(k));
                }
                BoxKind::RubyPair(sides) => self.pair(c, sides),
                _ => {
                    // An atomic inline: an inline-block, a replaced element, an inline table, an inline flex container.
                    let (frag, dims, abs) = match self.rest.as_mut().and_then(|r| r.atoms.next()) {
                        Some(placed) => placed,
                        None => {
                            let start = self.cx.abs.len();
                            let dims = self.cx.dims(&c.style, self.cb.width);
                            let frag = self.cx.layout_shrink(c, self.cb, self.available);
                            let end = self.cx.abs.len();
                            for i in start..end {
                                self.contain(self.cx.abs[i].b);
                            }
                            (Some(frag), dims, (start, end))
                        }
                    };
                    let wrap = space_mode(&c.style).wrap || self.parent_wraps;
                    self.push(Unit::Atomic { b: c, frag, dims, break_before: wrap, abs, level: 0 });
                    self.finder.atom();
                    self.state = SegState { after_space: false, in_word: false, space_wraps: None };
                }
            }
        }
    }

    /// Records the inline box that is the containing block of a box out of flow.
    fn contain(&mut self, b: &LayoutBox) {
        if let Some(k) = self.containers[usize::from(b.style.position == Position::Fixed)] {
            self.contained.push((b, k));
            super::meter::add(std::mem::size_of::<(usize, usize)>());
            self.bytes += std::mem::size_of::<(usize, usize)>();
        }
    }

    fn text(&mut self, c: &'a LayoutBox, style: &Rc<ComputedStyle>, text: &str) {
        let mode = space_mode(style);
        let tailor = Tailor::new(style, c.cjk);
        let mut run = None;
        let mut rest = text;
        // White space in the content of a line shows as marks too (`tree::shown_text`).
        let marks: String;
        if let Some(mark) = c.style.inherited.text.security.mark().filter(|_| !self.units.is_empty() && text.trim_ascii().is_empty()) {
            marks = std::iter::repeat_n(mark, text.len()).collect();
            rest = &marks;
        }
        // The offset of `rest` in the text of the node.
        let mut base = c.text_start as usize;
        while !rest.is_empty() && !super::meter::over() {
            // A long text goes in parts. A part can end in a word: the two parts of the word are two units
            // with no break between them, so the lines are the same.
            let mut cut = rest.len().min(TEXT_PART);
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            let (part, tail) = rest.split_at(cut);
            rest = tail;
            let part_base = base;
            base += cut;
            let before = self.finder.count();
            let segs = segments(part, mode, &tailor, &mut self.state, &mut self.finder);
            let finder_bytes = (self.finder.count() - before) * FINDER_BYTES_PER_CHAR;
            super::meter::add(finder_bytes);
            self.bytes += finder_bytes;
            if segs.is_empty() {
                continue;
            }
            let run = match run {
                Some(run) => run,
                None => {
                    let mark = emphasis::mark(self.cx, style).map(Box::new);
                    self.runs.push(Run {
                        style: style.clone(),
                        node: c.node,
                        font: self.cx.font(style),
                        metrics: self.cx.metrics_on(style, self.central),
                        ascent: self.cx.metrics(style).ascent,
                        wrap: mode.wrap,
                        hyphens: style.hyphens != Hyphens::None,
                        break_anywhere: mode.wrap
                            && (style.overflow_wrap != OverflowWrap::Normal || style.word_break == WordBreak::BreakWord),
                        anywhere_min: style.overflow_wrap == OverflowWrap::Anywhere || style.word_break == WordBreak::BreakWord,
                        mark,
                        hidden: c.hidden.clone(),
                    });
                    *run.insert(self.runs.len() - 1)
                }
            };
            for seg in segs {
                let src = ((part_base + seg.at.0) as u32, (part_base + seg.at.1) as u32);
                match seg.kind {
                    SegKind::Word => self.push(Unit::Raw { text: seg.text, run, break_before: seg.break_before, src, first: seg.first }),
                    SegKind::Space => {
                        let mut seg = seg;
                        if style.text_transform.full_width && seg.text != TAB {
                            seg.text = seg.text.replace(' ', "\u{3000}");
                        }
                        let width = self.cx.measure(style, &seg.text);
                        self.push(Unit::Space { text: seg.text, width, run, collapsible: mode.collapse, solid: mode.break_spaces, level: 0, src });
                    }
                    SegKind::Newline if self.one_line > 0 => {}
                    SegKind::Newline => self.push(Unit::Newline(Clear::None, Some((run, src.0)))),
                }
            }
        }
    }
}

/// Makes words of the text of the collector: a word ends at each break opportunity of the Unicode Line Breaking
/// Algorithm (`Finder`). An atomic inline learns if a line can break before it. Returns the bytes of the new
/// units (`super::meter`).
fn split_words<'a>(cx: &mut LayoutCx<'a>, units: &mut Vec<Unit<'a>>, runs: &[Run], finder: &mut Finder) -> usize {
    use crate::linebreak::Break;
    finder.finish();
    let (breaks, atoms) = (finder.breaks(), finder.atoms());
    let allowed = |k: usize| breaks.get(k).is_some_and(|b| *b != Break::No);
    let mut atom = 0;
    // The usual word has no break opportunity inside it and no soft hyphen: it stays in its place in the list.
    let mut parts = false;
    for u in units.iter_mut() {
        match u {
            Unit::Raw { text, run, break_before, src, first } => {
                let r = &runs[*run];
                let from = *first as usize;
                let ascii = text.is_ascii();
                let count = if ascii { text.len() } else { text.chars().count() };
                let inside = r.wrap && breaks.get(from + 1..from + count).is_none_or(|b| b.iter().any(|b| *b != Break::No));
                if inside || (!ascii && text.contains('\u{00AD}')) {
                    parts = true;
                    continue;
                }
                let width = cx.measure(&r.style, text);
                let text = std::mem::take(text);
                *u = Unit::Word { text, width, run: *run, break_before: *break_before && allowed(from), level: 0, src: *src, shy: false };
            }
            Unit::Atomic { break_before, .. } => {
                *break_before = *break_before && atoms.get(atom).copied().unwrap_or(true);
                atom += 1;
            }
            _ => {}
        }
    }
    if !parts {
        return 0;
    }
    let mut bytes = 0;
    let mut out: Vec<Unit<'a>> = Vec::with_capacity(units.len());
    for u in std::mem::take(units) {
        let Unit::Raw { text, run, break_before, src, first } = u else {
            out.push(u);
            continue;
        };
        // The pass is above its limit: the page does not use the result.
        if super::meter::over() {
            continue;
        }
        let r = &runs[run];
        let break_before = break_before && allowed(first as usize);
        let mut is_first = true;
        pieces(&text, breaks, first, r.wrap, |p| {
            let width = cx.measure(&r.style, &p.text);
            if !is_first {
                let size = 2 * std::mem::size_of::<Unit>() + p.text.capacity().max(super::meter::BLOCK);
                super::meter::add(size);
                bytes += size;
            }
            out.push(Unit::Word {
                text: p.text,
                width,
                run,
                break_before: if is_first { break_before } else { true },
                level: 0,
                src: (src.0 + p.at.0 as u32, src.0 + p.at.1 as u32),
                shy: p.soft_hyphen && r.hyphens,
            });
            is_first = false;
        });
    }
    *units = out;
    bytes
}

/// The bidi classes of the formatting characters at the start and at the end of an inline box (CSS Writing
/// Modes 3, section 2.4.2).
fn box_controls(style: &ComputedStyle) -> (&'static [Class], &'static [Class]) {
    use Class::*;
    match (style.unicode_bidi, style.direction == Direction::Rtl) {
        (UnicodeBidi::Normal, _) => (&[], &[]),
        (UnicodeBidi::Embed, false) => (&[LRE], &[PDF]),
        (UnicodeBidi::Embed, true) => (&[RLE], &[PDF]),
        (UnicodeBidi::Isolate, false) => (&[LRI], &[PDI]),
        (UnicodeBidi::Isolate, true) => (&[RLI], &[PDI]),
        (UnicodeBidi::BidiOverride, false) => (&[LRO], &[PDF]),
        (UnicodeBidi::BidiOverride, true) => (&[RLO], &[PDF]),
        (UnicodeBidi::IsolateOverride, false) => (&[LRI, LRO], &[PDF, PDI]),
        (UnicodeBidi::IsolateOverride, true) => (&[RLI, RLO], &[PDF, PDI]),
        (UnicodeBidi::Plaintext, _) => (&[FSI], &[PDI]),
    }
}

/// True if the content can have a level with the direction right to left. Else each level is 0, and the
/// algorithm does not run: most text has no character of a script from right to left.
fn needs_bidi(units: &[Unit], boxes: &[IBox], style: &ComputedStyle) -> bool {
    use Class::*;
    if style.direction == Direction::Rtl {
        return true;
    }
    if boxes.iter().any(|ib| ib.b.style.direction == Direction::Rtl && ib.b.style.unicode_bidi != UnicodeBidi::Normal) {
        return true;
    }
    // The characters below U+0590 are not of these classes.
    units.iter().any(|u| match u {
        Unit::Word { text, .. } | Unit::Space { text, .. } => {
            text.chars().any(|c| c as u32 >= 0x0590 && matches!(bidi::class(c), R | AL | RLE | RLO | RLI))
        }
        _ => false,
    })
}

/// The runs of the text of a list marker in visual order, from left to right: the text of each run and true
/// if the run is from right to left. The text is one paragraph with the direction of the marker.
pub(super) fn marker_runs(text: &str, rtl: bool) -> Vec<(String, bool)> {
    if !rtl && !text.chars().any(|c| c as u32 >= 0x0590) {
        return vec![(text.to_string(), false)];
    }
    let classes: Vec<Class> = text.chars().map(bidi::class).collect();
    let resolved = bidi::resolve(&classes, &[], Some(u8::from(rtl)));
    let mut levels = resolved.levels;
    bidi::line_levels(&classes, &mut levels, resolved.level);
    // The byte ranges of the runs of one level, in logical order.
    let mut runs: Vec<(usize, usize, u8)> = Vec::new();
    for ((at, c), level) in text.char_indices().zip(levels) {
        match runs.last_mut() {
            Some(run) if run.2 == level => run.1 = at + c.len_utf8(),
            _ => runs.push((at, at + c.len_utf8(), level)),
        }
    }
    bidi::reorder(&mut runs, |r| r.2);
    runs.into_iter().map(|(s, e, level)| (text[s..e].to_string(), level % 2 == 1)).collect()
}

/// The bytes that the algorithm uses for each character: the classes, the brackets, the levels, and the lists
/// of `bidi::resolve`.
const BIDI_BYTES_PER_CHAR: usize = 48;

/// Runs the Unicode Bidirectional Algorithm on each paragraph of the inline content (CSS Writing Modes 3,
/// section 2.4). A forced line break ends a paragraph; the inline boxes that are open there start again in the
/// next paragraph. Each unit gets its level, and a word with more than one level becomes one unit for each
/// level. Returns the level of each paragraph, and the bytes of the new units (`super::meter`).
fn resolve_bidi<'a>(cx: &mut LayoutCx<'a>, units: &mut Vec<Unit<'a>>, runs: &[Run], boxes: &[IBox<'a>], style: &ComputedStyle) -> (Vec<u8>, usize) {
    let base = match style.unicode_bidi {
        UnicodeBidi::Plaintext => None,
        _ => Some(u8::from(style.direction == Direction::Rtl)),
    };
    if !needs_bidi(units, boxes, style) {
        let paragraphs = 1 + units.iter().filter(|u| matches!(u, Unit::Newline(..))).count();
        return (vec![0; paragraphs], 0);
    }
    // An override on the block container applies to all its inline content.
    let prefix: &[Class] = match (style.unicode_bidi, style.direction == Direction::Rtl) {
        (UnicodeBidi::BidiOverride | UnicodeBidi::IsolateOverride, false) => &[Class::LRO],
        (UnicodeBidi::BidiOverride | UnicodeBidi::IsolateOverride, true) => &[Class::RLO],
        _ => &[],
    };
    let mut levels = Vec::new();
    let mut bytes = 0;
    let mut out: Vec<Unit<'a>> = Vec::with_capacity(units.len());
    let mut open: Vec<usize> = Vec::new();
    let mut paragraph: Vec<Unit<'a>> = Vec::new();
    let mut rest = std::mem::take(units).into_iter();
    loop {
        let next = rest.next();
        match next {
            Some(Unit::Newline(..)) | None => {}
            Some(u) => {
                paragraph.push(u);
                continue;
            }
        }
        let level = resolve_paragraph(cx, &mut paragraph, &mut open, runs, boxes, base, prefix, &mut out, &mut bytes);
        levels.push(level);
        match next {
            Some(newline) => out.push(newline),
            None => break,
        }
    }
    *units = out;
    (levels, bytes)
}

/// `resolve_bidi` for one paragraph. Moves the units of the paragraph to `out`.
#[allow(clippy::too_many_arguments)]
fn resolve_paragraph<'a>(
    cx: &mut LayoutCx<'a>,
    paragraph: &mut Vec<Unit<'a>>,
    open: &mut Vec<usize>,
    runs: &[Run],
    boxes: &[IBox<'a>],
    base: Option<u8>,
    prefix: &[Class],
    out: &mut Vec<Unit<'a>>,
    bytes: &mut usize,
) -> u8 {
    let mut classes: Vec<Class> = prefix.to_vec();
    let mut brackets: Vec<Bracket> = Vec::new();
    let mut has_brackets = false;
    for k in open.iter() {
        classes.extend_from_slice(box_controls(&boxes[*k].b.style).0);
    }
    // The position of the first character of each unit.
    let mut starts: Vec<usize> = Vec::with_capacity(paragraph.len());
    for u in paragraph.iter() {
        starts.push(classes.len());
        match u {
            Unit::Word { text, .. } | Unit::Space { text, .. } => {
                for c in text.chars() {
                    classes.push(bidi::class(c));
                    let b = bidi::bracket(c);
                    if b != Bracket::None && !has_brackets {
                        has_brackets = true;
                        brackets.resize(classes.len() - 1, Bracket::None);
                    }
                    if has_brackets {
                        brackets.push(b);
                    }
                }
            }
            // An atomic inline is U+FFFC.
            Unit::Atomic { .. } => classes.push(Class::ON),
            Unit::Open(k) => {
                classes.extend_from_slice(box_controls(&boxes[*k].b.style).0);
                open.push(*k);
            }
            Unit::Close(k) => {
                classes.extend_from_slice(box_controls(&boxes[*k].b.style).1);
                open.pop();
            }
            _ => {}
        }
    }
    if has_brackets {
        brackets.resize(classes.len(), Bracket::None);
    }
    let work = classes.len() * BIDI_BYTES_PER_CHAR;
    super::meter::add(work);
    if super::meter::over() {
        // The pass is above its limit: the page does not use the result.
        super::meter::sub(work);
        out.append(paragraph);
        return base.unwrap_or(0);
    }
    let resolved = bidi::resolve(&classes, &brackets, base);
    drop(classes);
    drop(brackets);
    let levels = resolved.levels;
    let first_unit = out.len();
    for (u, start) in paragraph.drain(..).zip(starts) {
        match u {
            Unit::Word { text, width, run, break_before, src, shy, .. } => {
                // The parts of the word with one level.
                let mut parts: Vec<(usize, u8)> = Vec::new();
                for (i, (at, _)) in text.char_indices().enumerate() {
                    let level = levels[start + i];
                    if parts.last().is_none_or(|p| p.1 != level) {
                        parts.push((at, level));
                    }
                }
                if parts.len() <= 1 {
                    let level = parts.first().map_or(resolved.level, |p| p.1);
                    out.push(Unit::Word { text, width, run, break_before, level, src, shy });
                    continue;
                }
                for (n, &(at, level)) in parts.iter().enumerate() {
                    let end = parts.get(n + 1).map_or(text.len(), |p| p.0);
                    let part = text[at..end].to_string();
                    let width = cx.measure(&runs[run].style, &part);
                    let size = 2 * std::mem::size_of::<Unit>() + part.capacity().max(super::meter::BLOCK);
                    super::meter::add(size);
                    *bytes += size;
                    let part_src = (src_at(src, text.len(), at), src_at(src, text.len(), end));
                    let shy = shy && n + 1 == parts.len();
                    out.push(Unit::Word { text: part, width, run, break_before: break_before && n == 0, level, src: part_src, shy });
                }
            }
            Unit::Space { text, width, run, collapsible, solid, src, .. } => {
                let mut level = levels.get(start).copied().unwrap_or(resolved.level);
                if text == TAB {
                    // Rule L1: a tab and the spaces before it have the level of the paragraph.
                    level = resolved.level;
                    for unit in out[first_unit..].iter_mut().rev() {
                        match unit {
                            Unit::Space { level, .. } => *level = resolved.level,
                            Unit::Open(_) | Unit::Close(_) => {}
                            _ => break,
                        }
                    }
                }
                out.push(Unit::Space { text, width, run, collapsible, solid, level, src });
            }
            Unit::Atomic { b, frag, dims, break_before, abs, .. } => {
                out.push(Unit::Atomic { b, frag, dims, break_before, abs, level: levels[start] });
            }
            // The next character is the isolate initiator of the base.
            Unit::PairOpen(k, _) => out.push(Unit::PairOpen(k, Some(levels.get(start).copied().unwrap_or(resolved.level)))),
            other => out.push(other),
        }
    }
    super::meter::sub(work);
    resolved.level
}

/// The offset in the text of the node of the byte offset `at` in the text of a unit. `src` is the range of the
/// unit, and `len` is the length of its text. The two lengths are different after `text-transform`, and for a
/// word with a soft hyphen: then the place is near, not exact.
fn src_at(src: (u32, u32), len: usize, at: usize) -> u32 {
    if at >= len {
        src.1
    } else {
        (src.0 + at as u32).min(src.1)
    }
}

/// The ascent and the descent of an inline box with the half-leading (CSS 2.2 section 10.8.1).
fn leaded(style: &ComputedStyle, m: &FontMetrics, line_height: f32) -> (f32, f32) {
    let above = m.ascent + style.leading_above(m, line_height);
    (above, line_height - above)
}

/// True if the baseline of the lines of a block container is the center line of the text (CSS Writing Modes 4, section 4.2):
/// vertical text that is not sideways.
pub(super) fn is_central(style: &ComputedStyle) -> bool {
    matches!(style.space, Mode::Vrl | Mode::Vlr) && style.writing_mode != WritingMode::SidewaysRl && style.text_orientation != TextOrientation::Sideways
}

/// How far `sub` goes below the baseline of the parent, and `super` above it. The numbers are those of Chrome.
fn script_shift(align: &VerticalAlign, style: &ComputedStyle, parent_size: f32) -> f32 {
    let pixel = 1.0 / style.inherited.pixels;
    if *align == VerticalAlign::Sub { -(layout_unit(parent_size / 5.0) + pixel) } else { layout_unit(parent_size / 3.0) + pixel }
}

/// How far the baseline of a box is above the baseline of its parent.
fn baseline_shift(style: &ComputedStyle, own: &FontMetrics, own_lh: f32, parent: &FontMetrics, parent_size: f32) -> f32 {
    match &style.vertical_align {
        VerticalAlign::Baseline | VerticalAlign::Top | VerticalAlign::Bottom => 0.0,
        align @ (VerticalAlign::Sub | VerticalAlign::Super) => script_shift(align, style, parent_size),
        VerticalAlign::Middle => {
            let (a, d) = leaded(style, own, own_lh);
            parent.x_height / 2.0 - (a - d) / 2.0
        }
        VerticalAlign::TextTop => parent.ascent - leaded(style, own, own_lh).0,
        VerticalAlign::TextBottom => leaded(style, own, own_lh).1 - parent.descent,
        VerticalAlign::Length(lp) => lp.resolve(own_lh),
    }
}

/// The fragment of an inline box that is open during the build of a line, in visual order.
struct OpenFrag {
    k: usize,
    /// The left border edge, in line coordinates.
    x: f32,
    shift: f32,
    left_edge: bool,
    right_edge: bool,
    children: Vec<Fragment>,
}

/// An inline box on one line.
#[derive(Clone, Copy)]
struct BoxLine {
    /// The box around it on the line.
    parent: Option<usize>,
    /// The box starts on this line, and it ends on this line.
    starts: bool,
    ends: bool,
    /// The first and the last leaf in the box, in logical order.
    first: usize,
    last: usize,
    /// The shift of its baseline.
    shift: f32,
    /// The box has an open fragment.
    in_frame: bool,
}

/// One part of a line that reordering moves as one piece.
struct Leaf<'a> {
    kind: LeafKind<'a>,
    width: f32,
    level: u8,
    /// The innermost inline box around the leaf.
    node: Option<usize>,
}

enum LeafKind<'a> {
    /// A word or a space: the unit has the text.
    /// `spread`: the space of the justification is after each character.
    Text { unit: usize, run: usize, space: bool, pair: Option<usize>, spread: bool },
    /// Empty space in a ruby base or in an annotation.
    Gap,
    Atom { b: &'a LayoutBox, frag: Fragment, dims: Dims, abs: (usize, usize), v: AtomV },
    /// The place of an absolutely positioned box.
    Abs { b: &'a LayoutBox, block_level: bool, sy: f32 },
    /// An inline box without content on the line.
    Empty,
    /// The place of the forced line break at the end of the line.
    Mark { run: usize, at: u32 },
}

/// The largest number of lines of a paragraph that `text-wrap-style: balance` balances (CSS Text 4, section 5.2,
/// permits `auto` above ten lines).
const BALANCE_LINES: usize = 10;

/// The largest number of widths that `balanced_width` tries.
const BALANCE_TRIES: usize = 24;

/// The content that the balancing of the lines reads. `units` starts with the first unit of the paragraph.
struct Content<'c, 'a> {
    units: &'c [Unit<'a>],
    runs: &'c [Run],
    boxes: &'c [IBox<'a>],
    pairs: &'c [Pair<'a>],
    /// The indent of the first line of the paragraph, and the indent of the other lines.
    indents: (f32, f32),
    /// The paragraph starts with the first line of the block container.
    first: bool,
}

/// The number of lines that the paragraph at the start of `units` has in lines with the width `avail`. It breaks
/// the lines as the loop of `layout_inline` does: change the two together. `None`: more than `most` lines, a float,
/// a part without a break opportunity that is wider than the line, or an inline box whose end is after `full`, the
/// end of the line box.
fn count_lines(cx: &mut LayoutCx, content: &Content, avail: f32, full: f32, most: usize) -> Option<usize> {
    let Content { units, runs, boxes, pairs, indents, first } = *content;
    let hung = if first { hanging::start(cx, units, runs, boxes) } else { 0.0 };
    let (mut lines, mut start, mut j, mut w) = (1, 0, 0, indents.0 - hung);
    let mut last_break: Option<usize> = None;
    let (mut has_content, mut after_solid) = (false, false);
    let mut shy_before: Option<usize> = None;
    // The ruby pair around the unit: the line has the width of the pair already.
    let mut in_pair: Option<usize> = None;
    let mut read = 0;
    let count = loop {
        let Some(unit) = units.get(j) else { break Some(lines) };
        read += 1;
        // The place of a line break before this unit: the inline boxes that open here go to the next line.
        let place = || (start..j).rev().find(|k| !matches!(units[*k], Unit::Open(_))).map_or(start, |k| k + 1);
        // The width of the mark at the end of the unit that hangs.
        let mut hung = 0.0;
        let width = match unit {
            Unit::Newline(..) => break Some(lines),
            Unit::Float(_) => break None,
            Unit::Done | Unit::Raw { .. } | Unit::Abs(_) => 0.0,
            Unit::PairClose(k) => {
                if in_pair == Some(*k) {
                    in_pair = None;
                }
                0.0
            }
            _ if in_pair.is_some() => 0.0,
            Unit::Gap { width, .. } | Unit::Soft(width) => *width,
            Unit::Open(k) => boxes[*k].start_edge(),
            Unit::Close(k) => {
                let edge = boxes[*k].end_edge();
                if edge > 0.0 && w + edge > full + 0.01 {
                    break None;
                }
                edge
            }
            Unit::Space { text, run, solid: true, .. } if text == TAB => {
                if after_solid && has_content {
                    last_break = Some(place());
                }
                (has_content, after_solid, shy_before) = (true, true, None);
                tab_width(cx, &runs[*run].style, w)
            }
            Unit::Space { width, solid: true, .. } => {
                if after_solid && has_content {
                    last_break = Some(place());
                }
                (has_content, after_solid, shy_before) = (true, true, None);
                *width
            }
            Unit::Space { text, run, width, collapsible, .. } => {
                (after_solid, shy_before) = (false, None);
                if text == TAB {
                    tab_width(cx, &runs[*run].style, w)
                } else if has_content || !*collapsible {
                    *width
                } else {
                    0.0
                }
            }
            Unit::Word { .. } | Unit::Atomic { .. } | Unit::PairOpen(..) => {
                let (width, break_before, shy) = match unit {
                    Unit::PairOpen(k, _) => (pairs[*k].width, pairs[*k].break_before, None),
                    Unit::Word { width, break_before, shy, run, .. } => (*width, *break_before, shy.then_some(*run)),
                    Unit::Atomic { frag, dims, break_before, .. } => {
                        (frag.as_ref().map_or(0.0, |f| f.rect.width) + dims.margin.horizontal(), *break_before, None)
                    }
                    _ => unreachable!(),
                };
                let hyphen_fits = match shy_before {
                    Some(run) if last_break.is_some() => w + cx.measure(&runs[run].style, runs[run].style.inherited.text.hyphenate_character.text()) <= avail + 0.01,
                    _ => true,
                };
                if break_before && has_content && hyphen_fits {
                    last_break = Some(place());
                }
                let edges = closing_edges(units, boxes, j);
                if w + width + edges > avail + 0.01 {
                    hung = hanging::end(cx, units, runs, boxes, j, true);
                    if w + width + edges - hung > avail + 0.01 && (!has_content || last_break.is_none()) {
                        break None;
                    }
                }
                (has_content, after_solid, shy_before) = (true, false, shy);
                // The fit below reads the edges, and the units of the edges add them.
                hung -= edges;
                width
            }
        };
        let text = in_pair.is_none() && matches!(unit, Unit::Word { .. } | Unit::Atomic { .. } | Unit::PairOpen(..) | Unit::Space { solid: true, .. });
        match last_break {
            Some(at) if text && w + width - hung > avail + 0.01 => {
                lines += 1;
                if lines > most {
                    break None;
                }
                (start, j, w, last_break) = (at, at, indents.1, None);
                (has_content, after_solid, shy_before) = (false, false, None);
            }
            _ => {
                w += width;
                j += 1;
                if let (Unit::PairOpen(k, _), None) = (unit, in_pair) {
                    in_pair = Some(*k);
                }
            }
        }
    };
    crate::work::items(read);
    count
}

/// The end edges of the inline boxes that close right after the unit `j`: they end on the line of the unit, so they
/// must fit there too.
fn closing_edges(units: &[Unit], boxes: &[IBox], j: usize) -> f32 {
    units[j + 1..].iter().map_while(|u| if let Unit::Close(k) = u { Some(boxes[*k].end_edge()) } else { None }).sum()
}

/// `text-wrap-style: balance`: the smallest width with which the paragraph at the start of `units` has the number
/// of lines that it has in the width `avail`. `None`: the paragraph has the lines of `auto`.
fn balanced_width(cx: &mut LayoutCx, content: &Content, avail: f32) -> Option<f32> {
    if content.boxes.iter().any(IBox::clones) {
        return None;
    }
    let lines = count_lines(cx, content, avail, avail, BALANCE_LINES).filter(|n| *n > 1)?;
    let (mut low, mut high) = (0.0, avail);
    for _ in 0..BALANCE_TRIES {
        if high - low <= 0.5 || super::meter::over() {
            break;
        }
        let middle = (low + high) / 2.0;
        match count_lines(cx, content, middle, avail, BALANCE_LINES) {
            Some(n) if n == lines => high = middle,
            _ => low = middle,
        }
    }
    Some(high)
}

/// The most lines that `text-wrap-style: pretty` changes: the last lines of a paragraph (`kMaxLinesForOptimal` of Chrome).
const PRETTY_LINES: usize = 4;

/// What `text-wrap-style: pretty` does with the lines from the line in work to the end of its paragraph.
enum Pretty {
    /// The paragraph has more than `PRETTY_LINES` lines from here: ask again at the next line.
    Later,
    /// The lines of `auto`.
    Keep,
    /// The widths of the lines, the last line first. A line with such a width ends at the break that `pretty` selected.
    Widths(Vec<f32>),
}

/// `text-wrap-style: pretty` (CSS Text 4, section 5.2), with the rules of Chrome (`ScoreLineBreaker`). If the last line
/// of the paragraph has one word and is shorter than a third of its room, the last lines (at most `PRETTY_LINES`) get the
/// breaks with the lowest score. A line other than the last one scores the square of its free space. Each line costs
/// `4 * width * font size` (0 for justified text), and a break before the last word costs 10000, and four times that
/// for the last line. The result must have the number of lines of `auto`. Content that this does not measure in one
/// line (tabs, soft hyphens, ruby, floats, cloned inline boxes, hanging punctuation, `text-autospace`) keeps its lines.
fn pretty_widths(cx: &mut LayoutCx, content: &Content, avail: f32, style: &ComputedStyle) -> Pretty {
    let lines = match count_lines(cx, content, avail, avail, PRETTY_LINES) {
        None => return Pretty::Later,
        Some(n) if n < 2 => return Pretty::Keep,
        Some(n) => n,
    };
    let Content { units, runs, boxes, indents, .. } = *content;
    if runs.iter().any(|r| r.style.inherited.text.hanging != HangingPunctuation::NONE) {
        return Pretty::Keep;
    }
    // The paragraph in one line. A break has the unit that starts its line, the end of the line before it, the end of
    // the text before it, the place where its line starts, and the place where the text of the line starts. The ends
    // and the starts of the lines have the edges of the inline boxes there, and the score of Chrome reads the text
    // only. The first and the last break are the two ends of the paragraph.
    let mut breaks: Vec<(usize, f32, f32, f32, f32)> = vec![(0, 0.0, 0.0, 0.0, 0.0)];
    let mut before: Vec<f32> = Vec::new();
    let (mut w, mut word_end, mut text_end, mut has_content, mut end) = (0.0f32, 0.0f32, 0.0f32, false, units.len());
    // True after a word and the inline boxes that close after it: their edges are on the line of the word.
    let mut after_word = false;
    for (k, unit) in units.iter().enumerate() {
        before.push(w);
        let width = match unit {
            Unit::Newline(..) => {
                end = k;
                break;
            }
            Unit::Float(_) | Unit::PairOpen(..) | Unit::PairClose(_) | Unit::Gap { .. } | Unit::Soft(_) => return Pretty::Keep,
            Unit::Space { solid: true, .. } | Unit::Word { shy: true, .. } => return Pretty::Keep,
            Unit::Space { text, .. } if text == TAB => return Pretty::Keep,
            Unit::Done | Unit::Raw { .. } | Unit::Abs(_) => 0.0,
            Unit::Open(b) if boxes[*b].clones() => return Pretty::Keep,
            Unit::Open(b) => boxes[*b].start_edge(),
            Unit::Close(b) => {
                if after_word {
                    word_end = w + boxes[*b].end_edge();
                }
                boxes[*b].end_edge()
            }
            Unit::Space { width, collapsible, .. } => {
                after_word = false;
                if has_content || !*collapsible {
                    *width
                } else {
                    0.0
                }
            }
            Unit::Word { .. } | Unit::Atomic { .. } => {
                let (width, break_before) = match unit {
                    Unit::Word { width, break_before, .. } => (*width, *break_before),
                    Unit::Atomic { frag, dims, break_before, .. } => (frag.as_ref().map_or(0.0, |f| f.rect.width) + dims.margin.horizontal(), *break_before),
                    _ => unreachable!(),
                };
                if break_before && has_content {
                    // The inline boxes that open before the word go to the next line.
                    let place = (0..k).rev().find(|i| !matches!(units[*i], Unit::Open(_))).map_or(0, |i| i + 1);
                    breaks.push((place, word_end, text_end, before[place], w));
                }
                (has_content, after_word) = (true, true);
                (word_end, text_end) = (w + width, w + width);
                width
            }
        };
        if matches!(unit, Unit::Open(_)) {
            after_word = false;
        }
        w += width;
    }
    crate::work::items(before.len() as u64);
    breaks.push((end, word_end, text_end, w, w));
    let m = breaks.len() - 1;
    let room = |s: usize| avail - if s == 0 { indents.0 } else { indents.1 };
    let used = |s: usize, e: usize| breaks[e].1 - breaks[s].3;
    // The lines of `auto`: each line ends at the last break before the first word that does not fit.
    let mut greedy = Vec::new();
    let mut s = 0;
    while s < m {
        let mut e = s + 1;
        while e < m && used(s, e + 1) <= room(s) + 0.01 {
            e += 1;
        }
        greedy.push(e);
        s = e;
    }
    let last_start = greedy.len().checked_sub(2).map_or(0, |i| greedy[i]);
    // Three break opportunities at least, a last line of one word, and a last line shorter than a third of its room.
    if greedy.len() != lines || m < 4 || last_start + 1 != m || used(last_start, m) * 3.0 >= room(last_start) {
        return Pretty::Keep;
    }
    // The search of Chrome (`ComputeScores`), with its order and its pruning: equal scores select the same breaks.
    // A score is the lowest sum of the lines up to a break, with the break where its last line starts, and the
    // number of that line.
    let zoom = style.used_zoom().max(f32::MIN_POSITIVE);
    let line_cost = if style.text_align == TextAlign::Justify { 0.0 } else { 4.0 * avail * style.font_size / zoom };
    let mut penalty = vec![0.0f32; m + 1];
    penalty[m - 1] = 10000.0 * zoom;
    // The room of a line, with the epsilon of a layout unit.
    let fit = |line: usize| avail - if line == 0 { indents.0 } else { indents.1 } + 1.0 / 64.0;
    let mut best: Vec<(f32, usize, usize)> = vec![(0.0, 0, 0)];
    let mut active = 0;
    for e in 1..=m {
        let (mut low, mut low_start) = (f32::MAX, 0);
        let mut line = best[active].2;
        let mut room = fit(line);
        let mut start_edge = breaks[e].2 - room;
        let mut hope = 0.0f32;
        // Chrome moves `active` in the loop, and the loop keeps its range.
        let from = active;
        for s in from..e {
            let (score, _, start_line) = best[s];
            if start_line != line {
                line = start_line;
                if fit(line) != room {
                    room = fit(line);
                    start_edge = breaks[e].2 - room;
                    hope = 0.0;
                }
            }
            if score + hope >= low {
                continue;
            }
            let free = breaks[s].4 - start_edge;
            let (width_score, extra) = if free < 0.0 {
                (1e12, 0.0)
            } else if e == m {
                (0.0, 4.0 * penalty[s])
            } else {
                (free * free / zoom, 0.0)
            };
            if free < 0.0 {
                active = s + 1;
            } else {
                hope = width_score;
            }
            if score + width_score + extra <= low {
                (low, low_start) = (score + width_score + extra, s);
            }
        }
        best.push((low + penalty[e] + line_cost, low_start, best[low_start].2 + 1));
    }
    let mut ends = vec![m];
    while let Some(&e) = ends.last().filter(|e| **e > 0) {
        ends.push(best[e].1);
    }
    ends.reverse();
    if ends.len() != lines + 1 || ends[1..] == greedy[..] {
        return Pretty::Keep;
    }
    Pretty::Widths(ends.windows(2).rev().map(|p| avail - room(p[0]) + used(p[0], p[1])).collect())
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
    let abs_mark = cx.abs.len();
    let prepared = first::prepare(cx, b, width, cb, b.line.is_some(), None);
    layout_prepared(cx, b, width, cb_height, floats, origin, (prepared, abs_mark))
}

/// `layout_inline` with the units that `first::prepare` made for `width`, and the length of `LayoutCx::abs` before
/// they were made.
fn layout_prepared<'a>(
    cx: &mut LayoutCx<'a>,
    b: &'a LayoutBox,
    width: f32,
    cb_height: Option<f32>,
    floats: &mut FloatCtx,
    origin: Point,
    (prepared, abs_mark): (Prepared<'a>, usize),
) -> Flow {
    let cb = Cb { width: if width.is_finite() { width } else { 0.0 }, height: cb_height };
    // An annotation of ruby is one line.
    let annotation = b.style.display == Display::RubyText;
    // The style of the first line, if `::first-line` applies to it. The lines after it have other units.
    let mut on_line: Option<&Rc<ComputedStyle>> = b.line.as_deref().map(|l| &l.style);
    let Prepared { mut units, mut runs, mut boxes, mut pairs, bytes: mut unit_bytes, levels: mut para_levels, contained, mut texts } = prepared;
    // The paragraph of the line in work: a forced line break ends a paragraph.
    let mut para = 0usize;

    let style = &b.style;
    let central = is_central(style);
    let mut strut = cx.metrics_on(on_line.unwrap_or(style), central);
    let mut strut_lh = cx.line_height(on_line.unwrap_or(style));
    let trim = cx.trim_of(b);
    // The place of the baseline of the last line, and its bottom.
    let mut last_line: Option<(f32, f32, f32)> = None;
    let measuring = !width.is_finite() || cx.is_sizing();
    // The layout finds the min-content width: only `overflow-wrap: anywhere` breaks a word there.
    let min_content = cx.is_sizing() && width.is_finite();
    let mut flow = Flow::default();
    let mut y = 0.0f32;
    let mut i = 0usize;
    let mut open: Vec<usize> = Vec::new();
    let mut first_line = true;
    let balance = style.text_wrap_style == TextWrapStyle::Balance && !measuring;
    let pretty = style.text_wrap_style == TextWrapStyle::Pretty && !measuring && !annotation;
    // `pretty`: true until the paragraph has its last lines, and the widths of the next lines, the last line first.
    let (mut pretty_open, mut pretty_lines) = (false, Vec::new());
    // The largest width of the lines of the paragraph, and true if the next line starts a paragraph.
    let mut limit = f32::INFINITY;
    let mut new_para = true;
    // True if a forced line break is before the line in work.
    let mut after_forced = false;
    // For the max-content width: the floats next to the line in work.
    let mut beside = FloatRun::default();

    // The loop stops if the pass is above its limit: the page does not use the result.
    while i < units.len() && !super::meter::over() {
        // The space between the floats for this line.
        let band = |floats: &FloatCtx, y: f32| -> (f32, f32) {
            if !width.is_finite() {
                return (0.0, f32::INFINITY);
            }
            let (l, r) = floats.line_band(origin.y + y, strut_lh, origin.x, origin.x + width);
            (l - origin.x, r - origin.x)
        };
        let (mut left, mut right) = band(floats, y);
        // The lines that `text-indent` names. `hanging` puts the indent on all other lines.
        let indent_of = |named: bool| if named != style.inherited.text.indent.hanging && !annotation { style.inherited.text.indent.length.resolve(cb.width) } else { 0.0 };
        let indent = indent_of(first_line || (after_forced && style.inherited.text.indent.each_line));
        if balance && !annotation && on_line.is_none() && std::mem::take(&mut new_para) {
            // The lines next to a float can have different widths: they are not balanced.
            let alone = floats.next_bottom(origin.y + y).is_none();
            let content = Content { units: &units[i..], runs: &runs, boxes: &boxes, pairs: &pairs, indents: (indent, indent_of(false)), first: first_line };
            let width = if alone { balanced_width(cx, &content, right - left) } else { None };
            limit = width.unwrap_or(f32::INFINITY);
        }
        if pretty {
            // A paragraph whose first line has a `::first-line` style keeps the lines of `auto`.
            if std::mem::take(&mut new_para) {
                (pretty_open, pretty_lines) = (on_line.is_none(), Vec::new());
            }
            // The lines next to a float can have different widths.
            if pretty_open && floats.next_bottom(origin.y + y).is_none() {
                let content = Content { units: &units[i..], runs: &runs, boxes: &boxes, pairs: &pairs, indents: (indent, indent_of(false)), first: first_line };
                match pretty_widths(cx, &content, right - left, style) {
                    Pretty::Later => {}
                    Pretty::Keep => pretty_open = false,
                    Pretty::Widths(list) => (pretty_open, pretty_lines) = (false, list),
                }
            }
            limit = pretty_lines.pop().unwrap_or(f32::INFINITY);
        }
        let mut w = indent + open.iter().filter(|k| boxes[**k].clones()).map(|k| boxes[*k].open_room()).sum::<f32>();
        if first_line {
            w -= hanging::start(cx, &units[i..], &runs, &boxes);
        }
        let mut end = units.len();
        let mut last_break: Option<usize> = None;
        let mut has_content = false;
        let mut forced = false;
        let mut line_clear = Clear::None;
        let mut deferred: Vec<&'a LayoutBox> = Vec::new();
        let mut retry_lower = false;
        // The run of the last word, if the word ends with a soft hyphen.
        let mut shy_before: Option<usize> = None;
        // True if the last unit with text was a space of `break-spaces`.
        let mut after_solid = false;
        // The ruby pair around the unit: the line has the width of the pair already.
        let mut in_pair: Option<usize> = None;
        // The tab that has its width.
        let mut tab_at: Option<usize> = None;
        let mut j = i;
        while j < units.len() {
            let avail = if annotation { f32::INFINITY } else { (right - left).min(limit) };
            match &units[j] {
                Unit::Newline(clear, _) => {
                    line_clear = *clear;
                    end = j + 1;
                    // The inline boxes that end at the break end on its line.
                    while let Some(Unit::Close(_)) = units.get(end) {
                        end += 1;
                    }
                    forced = true;
                    break;
                }
                Unit::Float(fb) => {
                    let fb: &'a LayoutBox = fb;
                    if measuring {
                        let (min, max) = cx.outer_intrinsic(fb);
                        if width.is_finite() {
                            flow.max_line_width = flow.max_line_width.max(min);
                        } else {
                            // The floats are next to the content of the line.
                            beside.clear(fb.style.clear_side());
                            beside.add(fb.style.float_side(), max);
                            flow.max_line_width = flow.max_line_width.max(beside.width());
                        }
                    } else {
                        // A float goes on this line if the line is empty or if the float fits next to the content.
                        let fits = !has_content || {
                            cx.begin_measure();
                            let f = cx.layout_shrink(fb, cb, cb.width);
                            cx.end_measure();
                            let fw = f.rect.width + cx.dims(&fb.style, cb.width).margin.horizontal();
                            fb.style.clear_side() == Clear::None && w + fw <= avail + 0.01
                        };
                        if fits {
                            let frag = cx.layout_float(fb, cb, floats, origin, y);
                            flow.fragments.push(frag);
                            if let Some(raise) = fb.style.initial_box.map(|b| b.raise).filter(|r| *r > 0.0) {
                                // The first line is below a part of its initial letter.
                                y += raise;
                                units[j] = Unit::Done;
                                retry_lower = true;
                                break;
                            }
                            (left, right) = band(floats, y);
                        } else {
                            deferred.push(fb);
                        }
                        // The float is handled: a line that starts again at this unit does not place it again.
                        units[j] = Unit::Done;
                    }
                }
                Unit::Done | Unit::Raw { .. } => {}
                Unit::Abs(_) => {}
                Unit::PairClose(k) => {
                    if in_pair == Some(*k) {
                        in_pair = None;
                    }
                }
                _ if in_pair.is_some() => {}
                Unit::Gap { width, .. } | Unit::Soft(width) => w += *width,
                Unit::Open(k) => w += boxes[*k].open_room(),
                Unit::Close(k) => w += boxes[*k].close_room(),
                Unit::Space { text, run, .. } if text == TAB && tab_at != Some(j) => {
                    // The position of the tab in the block container gives its width. Then the tab is a space.
                    let before = if !width.is_finite() {
                        0.0
                    } else if para_levels.get(para).is_some_and(|l| l % 2 == 1) {
                        width - right
                    } else {
                        left
                    };
                    let tab = tab_width(cx, &runs[*run].style, before + w);
                    if let Unit::Space { width, .. } = &mut units[j] {
                        *width = tab;
                    }
                    tab_at = Some(j);
                    continue;
                }
                Unit::Space { width: sw, solid: true, .. } => {
                    // A space of `break-spaces` does not hang at the end of a line: it must fit. The line can
                    // end after each such space, but not between a word and the first space after it.
                    let sw = *sw;
                    if after_solid && has_content {
                        let mut bj = j;
                        while bj > i && matches!(units[bj - 1], Unit::Open(_)) {
                            bj -= 1;
                        }
                        last_break = Some(bj);
                    }
                    if w + sw > avail + 0.01 && has_content {
                        if let Some(bj) = last_break {
                            end = bj;
                            break;
                        }
                    }
                    w += sw;
                    has_content = true;
                    after_solid = true;
                    shy_before = None;
                }
                Unit::Space { width: sw, collapsible, .. } => {
                    if has_content || !*collapsible {
                        w += *sw;
                    }
                    after_solid = false;
                    shy_before = None;
                }
                Unit::Word { .. } | Unit::Atomic { .. } | Unit::PairOpen(..) => {
                    let (uw, break_before, splittable, shy) = match &units[j] {
                        Unit::Word { width, break_before, run, text, shy, .. } => {
                            let r = &runs[*run];
                            let splittable = r.break_anywhere && (r.anywhere_min || !min_content) && text.chars().count() > 1;
                            (*width, *break_before, splittable, shy.then_some(*run))
                        }
                        Unit::Atomic { frag, dims, break_before, .. } => (
                            frag.as_ref().map(|f| f.rect.width).unwrap_or(0.0) + dims.margin.horizontal(),
                            *break_before,
                            false,
                            None,
                        ),
                        Unit::PairOpen(k, _) => (pairs[*k].width, pairs[*k].break_before, false, None),
                        _ => unreachable!(),
                    };
                    // The hyphen of a soft hyphen must fit on the line, if the line has another place to end.
                    let hyphen_fits = match shy_before {
                        Some(run) if last_break.is_some() => w + cx.measure(&runs[run].style, runs[run].style.inherited.text.hyphenate_character.text()) <= avail + 0.01,
                        _ => true,
                    };
                    shy_before = shy;
                    if break_before && has_content && hyphen_fits {
                        // The line can end before this unit. The inline boxes that open here go to the next line.
                        let mut bj = j;
                        while bj > i && matches!(units[bj - 1], Unit::Open(_)) {
                            bj -= 1;
                        }
                        last_break = Some(bj);
                    }
                    let edges = closing_edges(&units, &boxes, j);
                    if w + uw + edges > avail + 0.01 && w + uw + edges - hanging::end(cx, &units, &runs, &boxes, j, true) > avail + 0.01 {
                        if has_content {
                            if let Some(bj) = last_break {
                                end = bj;
                                break;
                            }
                        } else if !floats.is_empty() && (left > 0.0 || right < width) && !measuring {
                            // The first unit does not fit next to the floats: the line goes below a float.
                            if let Some(next) = floats.next_line(origin.y + y, strut_lh, w + uw + edges, origin.x, origin.x + width) {
                                y = next - origin.y;
                                // The sum has a rounding error: a line above the bottom of the float would stay there for ever.
                                if origin.y + y < next {
                                    y += next.next_up() - next;
                                }
                                retry_lower = true;
                                break;
                            }
                        }
                        if splittable && (!has_content || last_break.is_none()) && w + uw > avail + 0.01 {
                            // A long word breaks between two characters.
                            let Unit::Word { text, run, break_before, level, src, shy, .. } = &units[j] else { unreachable!() };
                            let (run, break_before, level, src, shy) = (*run, *break_before, *level, *src, *shy);
                            let text = text.clone();
                            let st = runs[run].style.clone();
                            let room = avail - w;
                            // The word breaks between two typographic character units. The first unit stays
                            // on a line without content.
                            let mut cut = 0;
                            let mut chars = text.char_indices().peekable();
                            while let Some((idx, ch)) = chars.next() {
                                let e = idx + ch.len_utf8();
                                if chars.peek().is_some_and(|next| !cluster_start(ch, next.1)) {
                                    continue;
                                }
                                if cx.measure(&st, &text[..e]) <= room + 0.01 || (cut == 0 && !has_content) {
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
                                let middle = src_at(src, text.len(), cut);
                                units[j] = Unit::Word { text: head, width: hw, run, break_before, level, src: (src.0, middle), shy: false };
                                units.insert(j + 1, Unit::Word { text: tail, width: tw, run, break_before: true, level, src: (middle, src.1), shy });
                                end = j + 1;
                                break;
                            }
                        }
                    }
                    w += uw;
                    has_content = true;
                    after_solid = false;
                    if let Unit::PairOpen(k, _) = &units[j] {
                        in_pair = Some(*k);
                    }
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
        let para_level = para_levels.get(para).copied().unwrap_or(0);
        // `text-indent` is at the start of the line: at the right in a paragraph from right to left.
        let (line_left, line_right) = if para_level % 2 == 1 { (left, right - indent) } else { (left + indent, right) };
        let line = build_line(
            cx,
            LineInput {
                b,
                on_line,
                units: &mut units,
                runs: &runs,
                boxes: &boxes,
                pairs: &mut pairs,
                range: (i, end),
                open: &mut open,
                strut: &strut,
                strut_lh,
                left: line_left,
                right: line_right,
                y,
                first_line,
                forced,
                para_level,
                is_last,
                container_width: width,
                cb,
                empties: (!measuring).then_some(&mut flow.fragments),
                empty_sides: if para_level % 2 == 1 { (0.0, width - indent) } else { (indent, width) },
            },
        );
        i = end;
        after_forced = forced;
        if forced {
            para += 1;
            new_para = true;
        }
        if let Some(line) = line {
            flow.max_line_width = flow.max_line_width.max(line.content_width + indent + beside.width());
            // After a forced line break, the next line can be below the floats.
            beside = FloatRun::default();
            let height = line.fragment.rect.height;
            // The distance from the block start of the line.
            let from_start = if style.space == Mode::Vlr { height - line.baseline } else { line.baseline };
            if flow.first_baseline.is_none() {
                flow.first_baseline = Some(y + from_start);
            }
            flow.last_baseline = Some(y + from_start);
            flow.fragments.push(line.fragment);
            if trim.any() {
                let (over, under) = cx.text_edges_on(on_line.unwrap_or(style), central);
                if trim.start && first_line {
                    // The line, its floats, and its positioned boxes move up. The floats keep their place for the lines.
                    let up = over - line.baseline;
                    flow.fragments.iter_mut().for_each(|f| f.rect.y += up);
                    cx.shift_abs(abs_mark, 0.0, up);
                    y += up;
                    (flow.first_baseline, flow.last_baseline) = (Some(y + from_start), Some(y + from_start));
                }
                last_line = Some((y + line.baseline, y + height, under));
            }
            y += height;
            first_line = false;
            if on_line.take().is_some() && i < units.len() {
                // The other lines have the usual styles: the rest of the content gets new units.
                let old = Prepared { units, runs, boxes, pairs, bytes: unit_bytes, levels: para_levels, contained: Vec::new(), texts };
                let next = first::resume(cx, b, width, cb, old, i);
                i = next.1;
                Prepared { units, runs, boxes, pairs, bytes: unit_bytes, levels: para_levels, texts, .. } = next.0;
                strut = cx.metrics_on(style, central);
                strut_lh = cx.line_height(style);
            }
        }
        for fb in deferred {
            let frag = cx.layout_float(fb, cb, floats, origin, y);
            flow.fragments.push(frag);
        }
        if line_clear != Clear::None && width.is_finite() {
            y = y.max(floats.clear_y(line_clear) - origin.y);
        }
    }
    if !measuring && flow.fragments.len() > 1 {
        slice_backgrounds(&mut flow, &boxes);
    }
    if !measuring {
        insets::place(&mut flow, b, &boxes);
    }
    if !contained.is_empty() && !super::meter::over() {
        place_contained(cx, &mut flow, abs_mark, &boxes, contained, cb, style.direction == Direction::Rtl);
    }
    if let Some((baseline, bottom, under)) = last_line.filter(|_| trim.end) {
        y += baseline + under - bottom;
    }
    flow.trims_end = trim.end;
    flow.height = y;
    // The units go away with this function.
    super::meter::sub(unit_bytes);
    flow
}

/// Gives each fragment of an inline box with a background image its place in the full box (`Slice`).
fn slice_backgrounds(flow: &mut Flow, boxes: &[IBox]) {
    // For each such box: the width of its fragments, the number of its fragments, and the width that is used.
    let mut full: HashMap<u32, (&IBox, f32, usize, f32)> = boxes
        .iter()
        .filter(|ib| {
            let s = &ib.b.style;
            s.background_image.0.iter().chain(s.mask_image.0.iter()).chain([&s.border_image_source, &s.mask_box.source]).any(|i| !matches!(i, BgImage::None))
        })
        .map(|ib| (ib.b.order, (ib, 0.0, 0, 0.0)))
        .collect();
    if full.is_empty() {
        return;
    }
    let in_flow = |f: &Fragment| matches!(&f.kind, FragKind::Line) || f.as_box().is_some_and(|b| b.inline);
    let mut work: Vec<&Fragment> = flow.fragments.iter().filter(|f| in_flow(f)).collect();
    while let Some(f) = work.pop().filter(|_| !super::meter::over()) {
        if let Some((_, width, count, _)) = f.as_box().and_then(|b| full.get_mut(&b.order)) {
            *width += f.rect.width;
            *count += 1;
        }
        work.extend(f.children.iter().filter(|c| in_flow(c)));
    }
    let mut work: Vec<&mut Fragment> = flow.fragments.iter_mut().rev().filter(|f| in_flow(f)).collect();
    while let Some(f) = work.pop() {
        let width = f.rect.width;
        if let Some(b) = f.as_box_mut() {
            if let Some((ib, total, _, used)) = full.get_mut(&b.order).filter(|e| e.2 > 1) {
                let (before, after) = (*used, *total - *used - width);
                *used += width;
                let (left, right) = if ib.b.style.direction == Direction::Rtl { (after, before) } else { (before, after) };
                b.slice = Some(Box::new(Slice { outside: Edges::new(0.0, right, 0.0, left), border: ib.dims.border, padding: ib.dims.padding }));
            }
        }
        work.extend(f.children.iter_mut().rev().filter(|c| in_flow(c)));
    }
}

/// Lays out the boxes out of flow whose containing block is an inline box of this formatting context. They are
/// in `cx.abs` from `mark` on. The containing block goes from the start of the first fragment of the inline box
/// to the end of its last fragment (CSS 2.2, section 10.1), and the boxes become children of the first fragment.
fn place_contained<'a>(
    cx: &mut LayoutCx<'a>,
    flow: &mut Flow,
    mark: usize,
    boxes: &[IBox<'a>],
    contained: Vec<(*const LayoutBox, usize)>,
    cb: Cb,
    rtl: bool,
) {
    let owner: HashMap<*const LayoutBox, usize> = contained.into_iter().collect();
    let mut groups: BTreeMap<usize, Vec<AbsPending<'a>>> = BTreeMap::new();
    for entry in cx.abs.split_off(mark) {
        match owner.get(&(entry.b as *const LayoutBox)) {
            Some(k) => groups.entry(*k).or_default().push(entry),
            None => cx.abs.push(entry),
        }
    }
    if groups.is_empty() {
        return;
    }
    // The fragments of the inline boxes with such a box. `seen` has the place of each fragment in the tree: the
    // number of its parent in `seen`, and its index there.
    struct Found {
        at: usize,
        origin: Point,
        first: Rect,
        last: Rect,
    }
    let wanted: HashMap<u32, usize> = groups.keys().map(|k| (boxes[*k].b.order, *k)).collect();
    let mut found: HashMap<usize, Found> = HashMap::new();
    let mut seen: Vec<(usize, usize)> = Vec::new();
    let mut work: Vec<(&Fragment, usize, usize, Point)> = Vec::new();
    work.extend(flow.fragments.iter().enumerate().rev().map(|(i, f)| (f, usize::MAX, i, Point::default())));
    while let Some((f, parent, index, off)) = work.pop() {
        let at = seen.len();
        let origin = Point::new(off.x + f.rect.x, off.y + f.rect.y);
        match &f.kind {
            FragKind::Line => {}
            FragKind::Box(b) if b.inline => {
                if let Some(k) = wanted.get(&b.order) {
                    let pad = f.padding_box().translate(origin.x, origin.y);
                    found.entry(*k).and_modify(|e| e.last = pad).or_insert(Found { at, origin, first: pad, last: pad });
                }
            }
            _ => continue,
        }
        seen.push((parent, index));
        work.extend(f.children.iter().enumerate().rev().map(|(i, c)| (c, at, i, origin)));
    }
    for (k, mut group) in groups {
        let ib = &boxes[k];
        // The static position moves with the inline box.
        let (rx, ry) = cx.relative_offset(&ib.b.style, cb, rtl);
        for e in &mut group {
            e.pos = Point::new(e.pos.x + rx, e.pos.y + ry);
        }
        // A line without content makes no fragments: the inline box is then an empty box at the static position.
        let found = found.remove(&k).unwrap_or_else(|| {
            let at = flow.fragments.len();
            let rect = Rect::new(group[0].pos.x, group[0].pos.y, 0.0, 0.0);
            flow.fragments.push(Fragment::new_box(rect, inline_box(ib.b, Edges::default(), Edges::default())));
            seen.push((usize::MAX, at));
            Found { at: seen.len() - 1, origin: Point::new(rect.x, rect.y), first: rect, last: rect }
        });
        let mut path = Vec::new();
        let mut at = found.at;
        while at != usize::MAX {
            path.push(seen[at].1);
            at = seen[at].0;
        }
        let (first, last, origin) = (found.first, found.last, found.origin);
        let height = (last.bottom() - first.y).max(0.0);
        let area = if ib.b.style.direction == Direction::Rtl {
            let width = (first.right() - last.x).max(0.0);
            Rect::new(first.right() - width, first.y, width, height)
        } else {
            Rect::new(first.x, first.y, (last.right() - first.x).max(0.0), height)
        };
        let mut list = &mut flow.fragments;
        for i in path.drain(1..).rev() {
            list = &mut list[i].children;
        }
        let frag = &mut list[path[0]];
        let start = cx.abs.len();
        cx.abs.extend(group);
        cx.shift_abs(start, -origin.x, -origin.y);
        cx.resolve_abs(start, frag, area.translate(-origin.x, -origin.y), cx.abs_container(ib.b) == Some(true));
        // The fixed boxes that another box contains.
        cx.shift_abs(start, origin.x, origin.y);
    }
}

/// The data of a fragment of an inline box.
fn inline_box(b: &LayoutBox, border: Edges, padding: Edges) -> BoxFrag {
    BoxFrag {
        style: b.style.clone(),
        node: b.node,
        border,
        padding,
        margin: Edges::default(),
        inset: Edges::default(),
        content: BoxContent::None,
        inline: true,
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
        role: "inline",
    }
}

struct LineInput<'a, 'u> {
    b: &'a LayoutBox,
    /// The style of the line from `::first-line`.
    on_line: Option<&'a Rc<ComputedStyle>>,
    units: &'u mut Vec<Unit<'a>>,
    runs: &'u [Run],
    boxes: &'u [IBox<'a>],
    pairs: &'u mut [Pair<'a>],
    range: (usize, usize),
    /// The inline boxes that are open at the start of the line. The function updates the list for the next line.
    open: &'u mut Vec<usize>,
    strut: &'u FontMetrics,
    strut_lh: f32,
    left: f32,
    right: f32,
    y: f32,
    /// The line is the first one of the block container.
    first_line: bool,
    forced: bool,
    /// The level of the paragraph of the line: even from left to right, odd from right to left.
    para_level: u8,
    is_last: bool,
    container_width: f32,
    cb: Cb,
    /// The fragments of the inline boxes of a last line without content. It is `None` while the layout only measures.
    empties: Option<&'u mut Vec<Fragment>>,
    /// The sides of a line without content.
    empty_sides: (f32, f32),
}

struct Line {
    fragment: Fragment,
    baseline: f32,
    content_width: f32,
}

/// The vertical data of one atomic inline on a line.
struct AtomV {
    /// The emphasis mark of a cell with horizontal text in a vertical line, and the content below the mark.
    mark: Option<Box<(Mark, Extent, Option<usize>)>>,
    /// The distance from the baseline of the line up to the top of the margin box. `None` for `top` and `bottom`.
    above: Option<f32>,
    height: f32,
    align: VerticalAlign,
    /// The number of the subtree around it (`Subtree`), or 0.
    subtree: usize,
}

/// An inline box with `vertical-align: top`, `bottom`, `text-top`, or `text-bottom`, and its content: one thing that goes to
/// an edge of the line, or of the text of the parent (the "aligned subtree" of CSS 2.2, section 10.8.1). A subtree in a
/// subtree goes to an edge of that one, as in Chrome.
struct Subtree {
    align: VerticalAlign,
    /// The number of the subtree around it, or 0.
    parent: usize,
    /// The extent from the baseline of the box.
    a: f32,
    d: f32,
    /// How far the baseline of the box is above the baseline of the line. In the first pass over a line: above the baseline
    /// of the subtree around it.
    shift: f32,
}

fn to_edge(style: &ComputedStyle) -> bool {
    use VerticalAlign::{Bottom, TextBottom, TextTop, Top};
    matches!(style.vertical_align, Top | Bottom | TextTop | TextBottom)
}

/// The subtrees of a line while the first pass runs.
#[derive(Default)]
struct Subtrees {
    list: Vec<Subtree>,
    /// The index of the subtree of each box.
    of: HashMap<usize, usize>,
    /// The open subtrees, with the extent of the content before them.
    open: Vec<(usize, f32, f32)>,
}

impl Subtrees {
    /// The number of the innermost open subtree, or 0.
    fn current(&self) -> usize {
        self.open.last().map_or(0, |t| t.0 + 1)
    }

    /// Puts the atoms and the subtrees with `top` and `bottom` of the subtree `number` (0: of the line) to the edges of its
    /// extent. The highest one can make the extent larger, as in Chrome.
    fn align_edges(&mut self, number: usize, atoms: &mut [AtomV], a: &mut f32, d: &mut f32) {
        let atom = |v: &AtomV| v.subtree == number && v.above.is_none();
        let tree = |t: &Subtree| t.parent == number && matches!(t.align, VerticalAlign::Top | VerticalAlign::Bottom);
        let own = atoms.iter().filter(|v| atom(v)).map(|v| (v.height, &v.align));
        let mut highest = (*a + *d, None);
        for (height, align) in own.chain(self.list.iter().filter(|t| tree(t)).map(|t| (t.a + t.d, &t.align))) {
            if height > highest.0 {
                highest = (height, Some(align));
            }
        }
        match highest {
            (height, Some(VerticalAlign::Bottom)) => *a = height - *d,
            (height, Some(_)) => *d = height - *a,
            _ => {}
        }
        for v in atoms.iter_mut().filter(|v| atom(v)) {
            v.above = Some(if v.align == VerticalAlign::Bottom { v.height - *d } else { *a });
        }
        for t in self.list.iter_mut().filter(|t| tree(t)) {
            t.shift = if t.align == VerticalAlign::Bottom { t.d - *d } else { *a - t.a };
        }
    }
}

fn build_line<'a>(cx: &mut LayoutCx<'a>, input: LineInput<'a, '_>) -> Option<Line> {
    crate::work::line();
    let LineInput { b, on_line, units, runs, boxes, pairs, range, open, strut, strut_lh, mut left, mut right, y, first_line, forced, para_level, is_last, container_width, cb, mut empties, empty_sides } =
        input;
    let style = &b.style;
    let font_size = on_line.unwrap_or(style).font_size;
    let central = is_central(style);
    // In a line of `vertical-lr`, the block start is the side under the text, not the side over it.
    let mirrored = style.space == Mode::Vlr;
    let over_side = |e: &Edges| if mirrored { e.bottom } else { e.top };
    let relative = |cx: &mut LayoutCx, frag: &mut Fragment, own: &ComputedStyle| {
        let (x, y) = cx.relative(frag, own, cb, style.direction == Direction::Rtl);
        (x, if mirrored { -y } else { y })
    };
    let (start, end) = range;

    // The line ends after a soft hyphen: the word shows a hyphen (CSS Text 3, section 6.1).
    if !forced && !is_last {
        for u in units[start..end].iter_mut().rev() {
            match u {
                Unit::Open(_) | Unit::Close(_) | Unit::Abs(_) | Unit::Float(_) | Unit::Done => {}
                Unit::Word { text, width, run, shy, .. } if *shy => {
                    let style = &runs[*run].style;
                    let hyphen = style.inherited.text.hyphenate_character.text();
                    text.push_str(hyphen);
                    *width += cx.measure(style, hyphen);
                    *shy = false;
                    break;
                }
                _ => break,
            }
        }
    }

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
            Unit::PairClose(_) => {
                last_content = Some(start + idx);
                first_content.get_or_insert(start + idx);
            }
            Unit::Open(k) | Unit::Close(k) => {
                let edge = if matches!(u, Unit::Open(_)) { boxes[*k].start_edge() } else { boxes[*k].end_edge() };
                if edge != 0.0 {
                    has_edges = true;
                }
            }
            _ => {}
        }
    }
    let empty = last_content.is_none() && !has_edges && !forced;

    // The preserved spaces at the end of the line hang (CSS Text 4, section 4.3.2, phase II): the index of the
    // first one. A border or a padding between a space and the end of the line stops them.
    let mut hang_from = usize::MAX;
    for (idx, u) in units[start..end].iter().enumerate().rev() {
        match u {
            Unit::Space { collapsible: true, .. } | Unit::Abs(_) | Unit::Float(_) | Unit::Done | Unit::Raw { .. } | Unit::Newline(..) => {}
            Unit::Space { solid: false, run, .. } if runs[*run].wrap => hang_from = start + idx,
            Unit::Open(k) | Unit::Close(k) if boxes[*k].dims.bp_h() == 0.0 => {}
            _ => break,
        }
    }

    // Pass 1: the height of the line. Positions are distances above the baseline of the line.
    let (strut_a, strut_d) = leaded(on_line.unwrap_or(style), strut, strut_lh);
    // In quirks mode and in limited quirks mode, only some boxes count. The line of a list item always has its strut.
    let counted = cx.has_line_quirk().then(|| {
        let content = first_content.zip(last_content).map(|(a, z)| (a - start, z - start));
        quirk::counted(&units[start..end], boxes, open, content)
    });
    let has_strut = counted.as_ref().is_none_or(|c| c.strut || style.display == Display::ListItem);
    let (mut max_a, mut max_d) = if has_strut { (strut_a, strut_d) } else { (f32::MIN, f32::MIN) };
    // The stack of open inline boxes: the box, and the shift of its baseline.
    let mut stack: Vec<(usize, f32)> = Vec::new();
    let parent_of = |stack: &Vec<(usize, f32)>| -> (FontMetrics, f32, f32) {
        match stack.last() {
            Some((k, shift)) => (boxes[*k].metrics, boxes[*k].style.font_size, *shift),
            None => (*strut, font_size, 0.0),
        }
    };
    // `max_a` and `max_d` are the extent of the innermost open subtree, or of the line.
    let mut trees = Subtrees::default();
    let enter = |k: usize, stack: &mut Vec<(usize, f32)>, max_a: &mut f32, max_d: &mut f32, trees: &mut Subtrees| {
        let (pm, psize, pshift) = parent_of(stack);
        let ib = &boxes[k];
        let mut shift = pshift + baseline_shift(ib.style, &ib.metrics, ib.line_height, &pm, psize);
        if to_edge(ib.style) {
            shift = 0.0;
            let (index, parent) = (trees.list.len(), trees.current());
            trees.of.insert(k, index);
            trees.open.push((index, *max_a, *max_d));
            trees.list.push(Subtree { align: ib.style.vertical_align.clone(), parent, a: 0.0, d: 0.0, shift: 0.0 });
            (*max_a, *max_d) = (f32::MIN, f32::MIN);
        }
        let (a, d) = leaded(ib.style, &ib.metrics, ib.line_height);
        if counted.as_ref().is_none_or(|c| c.boxes.contains(&k)) {
            *max_a = max_a.max(shift + a);
            *max_d = max_d.max(d - shift);
        }
        stack.push((k, shift));
    };
    // `stack` has no longer the box of the subtree.
    let leave = |stack: &Vec<(usize, f32)>, trees: &mut Subtrees, atoms: &mut [AtomV], max_a: &mut f32, max_d: &mut f32| {
        let Some((i, a, d)) = trees.open.pop() else { return };
        let (mut own_a, mut own_d) = (std::mem::replace(max_a, a), std::mem::replace(max_d, d));
        // Quirks mode: no box of the subtree counts for the line.
        if own_a + own_d == f32::NEG_INFINITY {
            (own_a, own_d) = (0.0, 0.0);
        }
        trees.align_edges(i + 1, atoms, &mut own_a, &mut own_d);
        let (pm, _, pshift) = parent_of(stack);
        let t = &mut trees.list[i];
        (t.a, t.d) = (own_a, own_d);
        t.shift = match t.align {
            VerticalAlign::TextTop => pshift + pm.ascent - own_a,
            VerticalAlign::TextBottom => pshift - pm.descent + own_d,
            _ => return,
        };
        *max_a = max_a.max(own_a + t.shift);
        *max_d = max_d.max(own_d - t.shift);
    };
    for k in open.iter() {
        enter(*k, &mut stack, &mut max_a, &mut max_d, &mut trees);
    }
    // The outermost ruby pairs in a subtree.
    let mut moved_pairs: Vec<(usize, usize)> = Vec::new();
    let mut atoms: Vec<AtomV> = Vec::new();
    // The ruby pairs that are open, with the content that they have: the base and its annotations.
    let mut open_pairs: Vec<Extent> = Vec::new();
    // The extents of the outermost pairs of the line, and the heights of the emphasis marks in the pair in work.
    let mut extents: HashMap<usize, Extent> = HashMap::new();
    let mut pair_marks = (0.0f32, 0.0f32);
    let mut outer_pair: Option<usize> = None;
    // The room that `line-height` gives to the innermost inline box.
    let room_of = |stack: &Vec<(usize, f32)>| -> (f32, f32) {
        match stack.last() {
            Some((k, shift)) => {
                let (a, d) = leaded(boxes[*k].style, &boxes[*k].metrics, boxes[*k].line_height);
                (a + shift, d - shift)
            }
            None => (strut_a, strut_d),
        }
    };
    for u in units[start..end].iter() {
        match u {
            Unit::PairOpen(k, _) => {
                outer_pair.get_or_insert(*k);
                open_pairs.push(Extent::EMPTY);
            }
            Unit::PairClose(k) => {
                let Some(mut extent) = open_pairs.pop() else { continue };
                pairs[*k].stack(&mut extent);
                if let Some(outer) = open_pairs.last_mut() {
                    outer.add(extent);
                    continue;
                }
                outer_pair = None;
                extents.insert(*k, extent);
                moved_pairs.push((*k, trees.current()));
                let (over, under) = std::mem::take(&mut pair_marks);
                let (a, d) = room_of(&stack);
                let (a, d) = Extent { top: extent.top + over, bottom: extent.bottom + under }.room(a, d);
                max_a = max_a.max(a);
                max_d = max_d.max(d);
            }
            Unit::Word { run, .. } => {
                let Some(mark) = &runs[*run].mark else { continue };
                let (over, under) = if mark.under { (0.0, mark.height()) } else { (mark.height(), 0.0) };
                if !open_pairs.is_empty() {
                    pair_marks = (pair_marks.0.max(over), pair_marks.1.max(under));
                    continue;
                }
                let shift = stack.last().map_or(0.0, |s| s.1);
                let m = &runs[*run].metrics;
                let (a, d) = room_of(&stack);
                let (a, d) = Extent { top: m.ascent + shift + over, bottom: m.descent - shift + under }.room(a, d);
                max_a = max_a.max(a);
                max_d = max_d.max(d);
            }
            Unit::Open(k) => {
                enter(*k, &mut stack, &mut max_a, &mut max_d, &mut trees);
                if let (Some(pair), Some((_, shift))) = (open_pairs.last_mut(), stack.last()) {
                    let (m, d) = (&boxes[*k].metrics, &boxes[*k].dims);
                    pair.add(Extent { top: m.ascent + shift + over_side(&d.padding) + over_side(&d.border), bottom: m.descent - shift + d.bp_v() - over_side(&d.padding) - over_side(&d.border) });
                }
            }
            Unit::Close(_) => {
                if stack.pop().is_some_and(|(k, _)| to_edge(boxes[k].style)) {
                    leave(&stack, &mut trees, &mut atoms, &mut max_a, &mut max_d);
                }
            }
            Unit::Atomic { b: ab, frag: Some(frag), dims, .. } => {
                let (pm, psize, pshift) = parent_of(&stack);
                let h = frag.rect.height + dims.margin.vertical();
                // The baseline of an inline-block is its last line, unless it is a scroll container or has no line. A box
                // with `overflow: clip` is not a scroll container.
                let source = ab.style.baseline_source;
                let own_baseline = frag
                    .as_box()
                    .filter(|bf| source != BaselineSource::Auto || !bf.style.scrolls() || matches!(ab.control, Some(Control::TextInput { .. })))
                    .and_then(|bf| match source {
                        BaselineSource::Auto => bf.last_baseline,
                        BaselineSource::First => bf.first_baseline,
                        BaselineSource::Last => bf.end_baseline.or(bf.last_baseline),
                    })
                    .map(|v| if mirrored { frag.rect.height - v } else { v } + over_side(&dims.margin))
                    .unwrap_or_else(|| match &ab.kind {
                        // The baseline of a check mark and of a slider comes from the border box, not from the margin box.
                        BoxKind::Replaced(Replaced::Check { .. } | Replaced::Slider) => over_side(&dims.margin) + if central { frag.rect.height / 2.0 } else { frag.rect.height },
                        _ if central => h / 2.0,
                        // A button without a line has its baseline at the bottom of its content box.
                        _ if matches!(ab.control, Some(Control::Button)) => h - dims.margin.bottom - dims.border.bottom - dims.padding.bottom,
                        _ => h,
                    });
                let align = &ab.style.vertical_align;
                let above = match align {
                    VerticalAlign::Baseline => Some(pshift + own_baseline),
                    VerticalAlign::Sub | VerticalAlign::Super => Some(pshift + script_shift(align, style, psize) + own_baseline),
                    VerticalAlign::Length(lp) => Some(pshift + lp.resolve(cx.line_height(&ab.style)) + own_baseline),
                    VerticalAlign::Middle => Some(pshift + pm.x_height / 2.0 + h / 2.0),
                    VerticalAlign::TextTop => Some(pshift + pm.ascent),
                    VerticalAlign::TextBottom => Some(pshift - pm.descent + h),
                    VerticalAlign::Top | VerticalAlign::Bottom => None,
                };
                if let Some(a) = above {
                    max_a = max_a.max(a);
                    max_d = max_d.max(h - a);
                    if let Some(pair) = open_pairs.last_mut() {
                        pair.add(Extent { top: a, bottom: h - a });
                    }
                }
                let mark = emphasis::cell_mark(cx, ab).map(|mark| {
                    let (over, under) = if mark.under { (0.0, mark.height()) } else { (mark.height(), 0.0) };
                    if !open_pairs.is_empty() {
                        pair_marks = (pair_marks.0.max(over), pair_marks.1.max(under));
                    } else {
                        let (a, d) = room_of(&stack);
                        let (a, d) = Extent { top: pm.ascent + pshift + over, bottom: pm.descent - pshift + under }.room(a, d);
                        max_a = max_a.max(a);
                        max_d = max_d.max(d);
                    }
                    Box::new((mark, Extent { top: pm.ascent + pshift, bottom: pm.descent - pshift }, outer_pair))
                });
                atoms.push(AtomV { mark, above, height: h, align: align.clone(), subtree: trees.current() });
            }
            _ => {}
        }
    }
    while let Some((k, _)) = stack.pop() {
        if to_edge(boxes[k].style) {
            leave(&stack, &mut trees, &mut atoms, &mut max_a, &mut max_d);
        }
    }
    if max_a + max_d == f32::NEG_INFINITY {
        (max_a, max_d) = (0.0, 0.0);
    }
    trees.align_edges(0, &mut atoms, &mut max_a, &mut max_d);
    // A subtree is in the list after the subtree around it.
    for i in 0..trees.list.len() {
        if let Some(parent) = trees.list[i].parent.checked_sub(1) {
            trees.list[i].shift += trees.list[parent].shift;
        }
    }
    let shift_of = |number: usize| number.checked_sub(1).map_or(0.0, |i| trees.list[i].shift);
    for a in atoms.iter_mut().filter(|a| a.subtree > 0) {
        let shift = shift_of(a.subtree);
        a.above = a.above.map(|v| v + shift);
        if let Some(mark) = &mut a.mark {
            mark.1.shift(shift);
        }
    }
    for (k, number) in moved_pairs {
        pairs[k].annotations.iter_mut().for_each(|a| a.above += shift_of(number));
        if let Some(extent) = extents.get_mut(&k) {
            extent.shift(shift_of(number));
        }
    }
    let line_height = max_a + max_d;
    let baseline = max_a;

    if empty {
        // A line without content has no height. The open inline boxes stay open; boxes out of flow are recorded. An inline
        // box that has no other line gets an empty fragment, so that a script can read its place.
        // The place ignores the floats.
        let (near, far) = empty_sides;
        let x = match (style.text_align, para_level % 2 == 1) {
            (TextAlign::Center, _) => (near + far) / 2.0,
            (TextAlign::Right, _) | (TextAlign::End, false) | (TextAlign::Start | TextAlign::Justify, true) => far,
            _ => near,
        };
        for u in units[start..end].iter() {
            match u {
                Unit::Open(k) => {
                    let ib = &boxes[*k];
                    // The space between two blocks in an inline box is not a part of the box.
                    let between = ib.b.cut == (true, true);
                    if let Some(list) = empties.as_mut().filter(|_| is_last && !between) {
                        let mut frag = Fragment::new_box(Rect::new(x, y, 0.0, 0.0), BoxFrag { margin: ib.style.margin(cb.width), ..inline_box(ib.b, Edges::default(), Edges::default()) });
                        let (rx, ry) = relative(cx, &mut frag, &ib.b.style);
                        frag.rect = frag.rect.translate(rx, ry);
                        list.push(frag);
                    }
                    open.push(*k);
                }
                Unit::Close(_) => {
                    open.pop();
                }
                Unit::Abs(ab) => {
                    let rtl = style.direction == Direction::Rtl;
                    cx.push_abs(ab, Point::new(if rtl { right } else { left }, y), rtl);
                }
                _ => {}
            }
        }
        return None;
    }

    // Pass 2: the widths, for the alignment.
    // The boxes that the line continues have their edges again with `box-decoration-break: clone`.
    let mut content_width = open.iter().filter(|k| boxes[**k].clones()).map(|k| boxes[*k].open_room()).sum::<f32>();
    let mut hang_width = 0.0f32;
    // The alignment of the last line, and of a line before a forced line break, is `text-align-last`.
    let align = match style.inherited.text.text_align_last {
        _ if !is_last && !forced => style.text_align,
        TextAlignLast::Auto if style.text_align == TextAlign::Justify => TextAlign::Start,
        TextAlignLast::Auto => style.text_align,
        TextAlignLast::Start => TextAlign::Start,
        TextAlignLast::End => TextAlign::End,
        TextAlignLast::Left => TextAlign::Left,
        TextAlignLast::Right => TextAlign::Right,
        TextAlignLast::Center => TextAlign::Center,
        TextAlignLast::Justify => TextAlign::Justify,
    };
    // `text-align: justify` gives each opportunity of the line the same space. An opportunity is after a space, and
    // after a character that `stretches` accepts. The content before a tab keeps its width.
    let text_justify = style.inherited.text.text_justify;
    let stretches = |text: &str| match text_justify {
        TextJustify::Auto => text.chars().all(is_wide),
        TextJustify::InterCharacter => true,
        TextJustify::None | TextJustify::InterWord => false,
    };
    let mut spaces = 0usize;
    let mut stretch_from = start;
    {
        let mut seen = false;
        let mut depth = 0usize;
        for (idx, u) in units[start..end].iter().enumerate() {
            let idx = start + idx;
            match u {
                Unit::Word { width, text, .. } => {
                    content_width += width;
                    seen = true;
                    if align == TextAlign::Justify && depth == 0 && stretches(text) {
                        // No space is after the last character of the line.
                        spaces += text.chars().count().saturating_sub(usize::from(last_content == Some(idx)));
                    }
                }
                Unit::Atomic { frag: Some(frag), dims, .. } => {
                    content_width += frag.rect.width + dims.margin.horizontal();
                    seen = true;
                }
                Unit::Space { width, collapsible, text, .. } => {
                    let inside = seen && last_content.is_some_and(|l| idx < l);
                    if idx >= hang_from {
                        if !*collapsible || inside {
                            hang_width += width;
                        }
                    } else if !*collapsible || inside {
                        content_width += width;
                        // The justification does not change a ruby pair.
                        if text == TAB {
                            (spaces, stretch_from) = (0, idx + 1);
                        } else if inside && depth == 0 {
                            spaces += text.chars().count();
                        }
                    }
                }
                Unit::Open(k) => content_width += boxes[*k].open_room(),
                Unit::Close(k) => content_width += boxes[*k].close_room(),
                Unit::PairOpen(..) => {
                    depth += 1;
                    seen = true;
                }
                Unit::PairClose(_) => depth -= 1,
                Unit::Gap { width, .. } => content_width += width,
                Unit::Soft(width) if seen && last_content.is_some_and(|l| idx < l) => content_width += *width,
                _ => {}
            }
        }
    }
    let rtl = para_level % 2 == 1;
    // The marks that hang: the line starts and ends with them, outside of its box.
    let before = if first_line { hanging::start(cx, &units[start..end], runs, boxes) } else { 0.0 };
    // The unit that has the start of the line and one character only does not hang at the end too.
    let alone = before > 0.0 && first_content == last_content && content_width <= before + 0.01;
    let after = match last_content {
        Some(at) if !alone => hanging::end(cx, units, runs, boxes, at, content_width - before > right - left + 0.01),
        _ => 0.0,
    };
    let edges = (left, right);
    if before + after > 0.0 {
        (left, right) = if rtl { (left - after, right + before) } else { (left - before, right + after) };
    }
    let avail = right - left;
    // Before a forced line break and at the end of the block, the spaces hang only if they do not fit.
    let kept = if forced || is_last { hang_width.min((avail - content_width).max(0.0)) } else { 0.0 };
    content_width += kept;
    let free = if container_width.is_finite() { (avail - content_width).max(0.0) } else { 0.0 };
    let mut justify = 0.0;
    // `start` and `end` follow the direction of the paragraph.
    let start_offset = if rtl { free } else { 0.0 };
    // Content that is too long for the line is at the start of the line, and it overflows at the end (CSS
    // Text 3, section 6.1): to the left in a paragraph from right to left.
    let over = if rtl && container_width.is_finite() { (avail - content_width).min(0.0) } else { 0.0 };
    let offset = over + match align {
        TextAlign::Right | TextAlign::WebkitRight => free,
        TextAlign::Left | TextAlign::WebkitLeft => 0.0,
        TextAlign::Start => start_offset,
        TextAlign::End => free - start_offset,
        TextAlign::Center | TextAlign::WebkitCenter => free / 2.0,
        TextAlign::Justify => {
            if spaces > 0 && text_justify != TextJustify::None {
                justify = free / spaces as f32;
                0.0
            } else {
                start_offset
            }
        }
    };

    // The hanging spaces take the room up to the end of the line, and no more: they are not overflow, and the
    // caret stays in the line.
    let room = if !container_width.is_finite() || justify != 0.0 {
        0.0
    } else if rtl {
        offset.max(0.0)
    } else {
        (avail - offset - content_width).max(0.0)
    };
    let shown = hang_width.min(kept + room);
    // A fragment of their own has the spaces that are narrower than their text, or that are not justified.
    let apart = shown + 0.01 < hang_width || justify != 0.0;
    let mut hang_left = shown;

    // Pass 3: the leaves of the line in logical order: text, atomic inlines, the places of positioned boxes, and
    // the inline boxes without content on the line. The line breaks on the logical order; then rule L2 of the
    // Unicode Bidirectional Algorithm gives the visual order (CSS Writing Modes 3, section 2.4).
    let mut leaves: Vec<Leaf<'a>> = Vec::new();
    let mut lines: HashMap<usize, BoxLine> = HashMap::new();
    let mut stack: Vec<usize> = Vec::new();
    // The boxes in `stack[pending..]` have no leaf yet.
    let mut pending_first = 0usize;
    let enter = |k: usize, starts: bool, stack: &mut Vec<usize>, lines: &mut HashMap<usize, BoxLine>| {
        let parent = stack.last().copied();
        let (pm, psize, pshift) = match parent {
            Some(pk) => (boxes[pk].metrics, boxes[pk].style.font_size, lines[&pk].shift),
            None => (*strut, font_size, 0.0),
        };
        let ib = &boxes[k];
        let shift = match trees.of.get(&k) {
            Some(i) => trees.list[*i].shift,
            None => pshift + baseline_shift(ib.style, &ib.metrics, ib.line_height, &pm, psize),
        };
        lines.insert(k, BoxLine { parent, starts, ends: false, first: usize::MAX, last: 0, shift, in_frame: false });
        stack.push(k);
    };
    let add = |leaf: Leaf<'a>, leaves: &mut Vec<Leaf<'a>>, stack: &[usize], lines: &mut HashMap<usize, BoxLine>, pending: &mut usize| {
        for k in &stack[*pending..] {
            if let Some(l) = lines.get_mut(k) {
                l.first = leaves.len();
            }
        }
        *pending = stack.len();
        leaves.push(leaf);
    };
    for k in open.iter() {
        enter(*k, false, &mut stack, &mut lines);
    }
    let mut seen = false;
    let mut atoms = atoms.into_iter();
    let mut prev_level = para_level;
    // The outermost ruby pair around the unit.
    let mut in_pair: Option<usize> = None;
    #[allow(clippy::needless_range_loop)] // The body reads and replaces units by index.
    for idx in start..end {
        let node = stack.last().copied();
        match &mut units[idx] {
            Unit::Word { text, width, run, level, .. } => {
                seen = true;
                prev_level = *level;
                let spread = justify != 0.0 && idx >= stretch_from && in_pair.is_none() && stretches(text);
                let stretched = if spread { justify * text.chars().count().saturating_sub(usize::from(last_content == Some(idx))) as f32 } else { 0.0 };
                let leaf = Leaf { kind: LeafKind::Text { unit: idx, run: *run, space: false, pair: in_pair, spread }, width: *width + stretched, level: *level, node };
                add(leaf, &mut leaves, &stack, &mut lines, &mut pending_first);
            }
            Unit::Space { text, width, run, collapsible, level, .. } => {
                let inside = seen && last_content.is_some_and(|l| idx < l);
                if !*collapsible || inside {
                    let w = if idx >= hang_from {
                        let w = width.min(hang_left);
                        hang_left -= w;
                        w
                    } else {
                        *width + if inside && in_pair.is_none() && idx >= stretch_from { justify * text.chars().count() as f32 } else { 0.0 }
                    };
                    prev_level = *level;
                    let spread = justify != 0.0 && idx >= stretch_from && in_pair.is_none() && text_justify == TextJustify::InterCharacter;
                    let leaf = Leaf { kind: LeafKind::Text { unit: idx, run: *run, space: true, pair: in_pair, spread }, width: w, level: *level, node };
                    add(leaf, &mut leaves, &stack, &mut lines, &mut pending_first);
                    if !*collapsible {
                        seen = true;
                    }
                }
            }
            Unit::Open(k) => {
                let k = *k;
                enter(k, true, &mut stack, &mut lines);
                open.push(k);
            }
            Unit::Close(k) => {
                let k = *k;
                if lines.get(&k).is_some_and(|l| l.first == usize::MAX) {
                    // An inline box without content on the line still has a fragment.
                    let leaf = Leaf { kind: LeafKind::Empty, width: 0.0, level: prev_level, node: Some(k) };
                    add(leaf, &mut leaves, &stack, &mut lines, &mut pending_first);
                }
                if let Some(l) = lines.get_mut(&k) {
                    l.ends = true;
                    l.last = leaves.len() - 1;
                }
                stack.pop();
                pending_first = pending_first.min(stack.len());
                open.pop();
            }
            Unit::Atomic { b: ab, frag, dims, abs, level, .. } => {
                seen = true;
                let Some(frag) = frag.take() else { continue };
                let Some(v) = atoms.next() else { continue };
                prev_level = *level;
                let width = frag.rect.width + dims.margin.horizontal();
                let leaf = Leaf { kind: LeafKind::Atom { b: ab, frag, dims: *dims, abs: *abs, v }, width, level: *level, node };
                add(leaf, &mut leaves, &stack, &mut lines, &mut pending_first);
            }
            Unit::Abs(ab) => {
                let ab: &'a LayoutBox = ab;
                // A box that was block-level has its static position at the start of the line. If the line has
                // content before the box, the position is below the line: the box would start a new line there
                // (CSS 2.2, section 10.6.4: the position that the box has with `position: static`).
                let block_level = !ab.style.was_inline;
                let sy = if block_level && seen { y + line_height } else { y };
                let leaf = Leaf { kind: LeafKind::Abs { b: ab, block_level, sy }, width: 0.0, level: prev_level, node };
                add(leaf, &mut leaves, &stack, &mut lines, &mut pending_first);
            }
            Unit::Newline(_, mark) => {
                if let Some((run, at)) = *mark {
                    let leaf = Leaf { kind: LeafKind::Mark { run, at }, width: 0.0, level: para_level, node };
                    add(leaf, &mut leaves, &stack, &mut lines, &mut pending_first);
                }
            }
            Unit::PairOpen(k, level) => {
                seen = true;
                in_pair.get_or_insert(*k);
                if let Some(level) = *level {
                    // The text between two isolates: the reordering moves each pair alone.
                    let leaf = Leaf { kind: LeafKind::Gap, width: 0.0, level, node };
                    add(leaf, &mut leaves, &stack, &mut lines, &mut pending_first);
                }
            }
            Unit::PairClose(k) => {
                if in_pair == Some(*k) {
                    in_pair = None;
                }
            }
            Unit::Gap { width, level } => {
                prev_level = *level;
                let leaf = Leaf { kind: LeafKind::Gap, width: *width, level: *level, node };
                add(leaf, &mut leaves, &stack, &mut lines, &mut pending_first);
            }
            Unit::Soft(width) => {
                if seen && last_content.is_some_and(|l| idx < l) {
                    let mut width = *width;
                    match leaves.last_mut() {
                        // The space is a part of the character before it, as in Chrome.
                        Some(leaf) if width > 0.0 && leaf.level % 2 == 0 && matches!(leaf.kind, LeafKind::Text { .. }) => leaf.width += std::mem::take(&mut width),
                        _ => {}
                    }
                    // The text after the space is another fragment.
                    let leaf = Leaf { kind: LeafKind::Gap, width, level: prev_level, node };
                    add(leaf, &mut leaves, &stack, &mut lines, &mut pending_first);
                }
            }
            Unit::Float(_) | Unit::Done | Unit::Raw { .. } => {}
        }
    }
    // The inline boxes that are still open continue on the next line. One without content has an empty leaf.
    if let Some(&k) = stack.last() {
        if lines.get(&k).is_some_and(|l| l.first == usize::MAX) {
            let leaf = Leaf { kind: LeafKind::Empty, width: 0.0, level: prev_level, node: Some(k) };
            add(leaf, &mut leaves, &stack, &mut lines, &mut pending_first);
        }
    }
    for k in &stack {
        if let Some(l) = lines.get_mut(k) {
            l.last = leaves.len() - 1;
        }
    }
    // Rule L1: the white space at the end of the line has the level of the paragraph.
    for leaf in leaves.iter_mut().rev() {
        match leaf.kind {
            LeafKind::Text { space: true, .. } | LeafKind::Empty | LeafKind::Abs { .. } | LeafKind::Mark { .. } => leaf.level = para_level,
            _ => break,
        }
    }
    let leaf_bytes = leaves.capacity() * std::mem::size_of::<Leaf>() + lines.capacity() * std::mem::size_of::<(usize, BoxLine)>();
    super::meter::add(leaf_bytes);
    // Rule L2: the visual order.
    let mut order: Vec<usize> = (0..leaves.len()).collect();
    bidi::reorder(&mut order, |i| leaves[i].level);

    // Pass 4: the fragments in visual order. Coordinates are relative to the line box.
    let mut x = left + offset - if rtl { shown - kept } else { 0.0 };
    let mut line_children: Vec<Fragment> = Vec::new();
    let mut frames: Vec<OpenFrag> = Vec::new();
    // The text that is in work: consecutive leaves of one run with one level make one text fragment.
    struct Pending {
        run: usize,
        level: u8,
        x: f32,
        text: String,
        width: f32,
        src: (u32, u32),
        /// Hanging spaces in a fragment of their own.
        hang: bool,
        /// The form of the text, or `None` for a word of vertical text with characters of two forms.
        flow: Option<TextFlow>,
        /// The outermost ruby pair around the text.
        pair: Option<usize>,
        /// The space of the justification after each space, and after each character.
        justify: (f32, f32),
    }
    // The form of a text with the style of a run.
    let flow_of = |run: usize, text: &str| -> Option<TextFlow> {
        let style = &runs[run].style;
        if !style.space.is_vertical() {
            return Some(TextFlow::Horizontal);
        }
        let parts = crate::writing::flow_runs(style, text);
        match parts.len() {
            0 => Some(crate::writing::text_flow(style, ' ')),
            1 => Some(parts[0].2),
            _ => None,
        }
    };
    let mut pending: Option<Pending> = None;
    let flush = |pending: &mut Option<Pending>, frames: &mut Vec<OpenFrag>, line_children: &mut Vec<Fragment>, cx: &mut LayoutCx| {
        let Some(p) = pending.take() else { return };
        let run = &runs[p.run];
        let shift = frames.last().map_or(0.0, |f| f.shift);
        let rtl = p.level % 2 == 1;
        let top = shift + run.metrics.ascent;
        let make = |cx: &mut LayoutCx, text: String, x: f32, width: f32, src: (u32, u32), flow: TextFlow| {
            let marks = match &run.mark {
                Some(mark) => {
                    // The marks are outside of the annotations of the pair.
                    let own = Extent { top, bottom: run.metrics.descent - shift };
                    let extent = p.pair.and_then(|k| extents.get(&k)).copied().unwrap_or(own);
                    mark.fragments(cx, &run.style, &text, width, p.justify, rtl, extent, top)
                }
                None => Vec::new(),
            };
            Fragment::new(
                Rect::new(x, baseline - shift - run.metrics.ascent, width, run.metrics.ascent + run.metrics.descent),
                FragKind::Text(Box::new(TextFrag {
                    text,
                    style: run.style.clone(),
                    node: run.node,
                    font: run.font,
                    ascent: run.ascent,
                    justify: p.justify.0,
                    spread: p.justify.1,
                    rtl,
                    flow,
                    src: run.source(src),
                    insets: None,
                })),
                marks,
            )
        };
        let mut frags = Vec::new();
        match p.flow {
            Some(flow) => frags.push(make(cx, p.text.clone(), p.x, p.width, p.src, flow)),
            None => {
                // One word of vertical text with upright characters and with sideways characters: each part
                // with one form is a fragment.
                let parts = crate::writing::flow_runs(&run.style, &p.text);
                let len = p.src.1 - p.src.0;
                let exact = p.text.len() as u32 == len;
                let count = parts.len();
                let mut used = 0.0;
                for (i, (from, to, flow)) in parts.into_iter().enumerate() {
                    let part = &p.text[from..to];
                    let last = i + 1 == count;
                    let w = if last { (p.width - used).max(0.0) } else { cx.measure(&run.style, part) };
                    // The text is in logical order: its start is at the right end in a run from right to left.
                    let x = if rtl { p.x + p.width - used - w } else { p.x + used };
                    used += w;
                    // The text can be another text than the text of the node (`text-transform`): then the
                    // ranges are not exact.
                    let src = if exact {
                        (p.src.0 + from as u32, p.src.0 + to as u32)
                    } else {
                        (p.src.0 + (from as u32).min(len), if last { p.src.1 } else { p.src.0 + (to as u32).min(len) })
                    };
                    frags.push(make(cx, part.to_string(), x, w, src, flow));
                }
                // The children of a line are in visual order.
                if rtl {
                    frags.reverse();
                }
            }
        }
        match frames.last_mut() {
            Some(f) => f.children.extend(frags),
            None => line_children.extend(frags),
        }
    };
    let mut close_frame = |x: &mut f32, frames: &mut Vec<OpenFrag>, line_children: &mut Vec<Fragment>, cx: &mut LayoutCx| {
        let Some(frame) = frames.pop() else { return };
        let ib = &boxes[frame.k];
        let d = &ib.dims;
        if frame.right_edge {
            *x += d.padding.right + d.border.right;
        }
        // `text-box-trim` of an inline box changes its content area, not the line.
        let (mut above, mut below) = (ib.metrics.ascent, ib.metrics.descent);
        let trim = ib.style.text_box_trim;
        if trim != TextBoxTrim::None {
            let (over, under) = cx.text_edges_on(ib.style, central);
            above = if trim.start() { over } else { above };
            below = if trim.end() { under } else { below };
        }
        let top = baseline - frame.shift - above - over_side(&d.padding) - over_side(&d.border);
        let height = above + below + d.bp_v();
        let rect = Rect::new(frame.x, top, *x - frame.x, height);
        // A script reads the margins of the box from its first fragment.
        let margin = if ib.b.cut == (false, false) { d.margin } else { ib.style.margin(cb.width) };
        let mut border = d.border;
        let mut padding = d.padding;
        if !frame.left_edge {
            border.left = 0.0;
            padding.left = 0.0;
        }
        if !frame.right_edge {
            border.right = 0.0;
            padding.right = 0.0;
        }
        let mut frag = Fragment::new_box(rect, BoxFrag { margin, style: ib.style.clone(), ..inline_box(ib.b, border, padding) });
        let (rx, ry) = relative(cx, &mut frag, &ib.b.style);
        frag.rect = rect.translate(rx, ry);
        for mut c in frame.children {
            c.rect.x -= rect.x;
            c.rect.y -= rect.y;
            frag.children.push(c);
        }
        if frame.right_edge {
            *x += d.margin.right;
        }
        let children = match frames.last_mut() {
            Some(f) => &mut f.children,
            None => line_children,
        };
        children.push(frag);
        // The annotations of the base.
        let Some(pair) = ib.pair else { return };
        let left = frame.x - if frame.left_edge { d.margin.left } else { 0.0 };
        for a in &mut pairs[pair].annotations {
            let Some(mut frag) = a.frag.take() else { continue };
            frag.rect.x = left + a.x + a.dims.margin.left;
            frag.rect.y = baseline - a.above + over_side(&a.dims.margin);
            let (s, e) = a.abs;
            let e = e.min(cx.abs.len());
            for entry in &mut cx.abs[s.min(e)..e] {
                entry.pos.x += frag.rect.x;
                entry.pos.y += frag.rect.y + y;
            }
            children.push(frag);
        }
    };

    // The boxes of a leaf that have no frame yet, from the innermost box.
    let mut path: Vec<usize> = Vec::new();
    for vi in 0..order.len() {
        let li = order[vi];
        path.clear();
        let mut common = leaves[li].node;
        while let Some(k) = common {
            let Some(l) = lines.get(&k) else { break };
            if l.in_frame {
                break;
            }
            path.push(k);
            common = l.parent;
        }
        // The frames of the boxes that do not contain the leaf end here.
        while frames.last().is_some_and(|f| Some(f.k) != common) {
            flush(&mut pending, &mut frames, &mut line_children, cx);
            if let Some(f) = frames.last() {
                if let Some(l) = lines.get_mut(&f.k) {
                    l.in_frame = false;
                }
            }
            close_frame(&mut x, &mut frames, &mut line_children, cx);
        }
        for &k in path.iter().rev() {
            flush(&mut pending, &mut frames, &mut line_children, cx);
            let Some(l) = lines.get_mut(&k) else { continue };
            l.in_frame = true;
            // The frame has the leaves that follow in visual order and that are in the box. Its leaves on this
            // line are consecutive in logical order. The start edge goes on the fragment with the first leaf in
            // logical order, and the end edge on the fragment with the last (CSS Writing Modes 3, section 2.4.2).
            let (first, last) = (l.first, l.last);
            let (mut has_first, mut has_last) = (false, false);
            let mut w = vi;
            while w < order.len() && (first..=last).contains(&order[w]) {
                has_first |= order[w] == first;
                has_last |= order[w] == last;
                w += 1;
            }
            let ib = &boxes[k];
            let start_edge = (l.starts || ib.clones()) && has_first;
            let end_edge = (l.ends || ib.clones()) && has_last;
            let (left_edge, right_edge) =
                if ib.b.style.direction == Direction::Rtl { (end_edge, start_edge) } else { (start_edge, end_edge) };
            if left_edge {
                x += ib.dims.margin.left;
            }
            frames.push(OpenFrag { k, x, shift: l.shift, left_edge, right_edge, children: Vec::new() });
            if left_edge {
                x += ib.dims.border.left + ib.dims.padding.left;
            }
        }
        let leaf = &mut leaves[li];
        match &mut leaf.kind {
            LeafKind::Gap => {
                flush(&mut pending, &mut frames, &mut line_children, cx);
                x += leaf.width;
            }
            LeafKind::Text { unit, run, pair, spread, .. } => {
                let (Unit::Word { text, src, .. } | Unit::Space { text, src, .. }) = &units[*unit] else { unreachable!() };
                let src = *src;
                let flow = flow_of(*run, text);
                let hang = apart && *unit >= hang_from;
                let justify = match (*spread, hang || pair.is_some() || *unit < stretch_from) {
                    (_, true) => (0.0, 0.0),
                    (true, _) => (0.0, justify),
                    (false, _) => (justify, 0.0),
                };
                // The host draws a fragment with its own widths, and it does not know the width of a tab.
                let tab = text == TAB;
                match &mut pending {
                    Some(p) if p.run == *run && p.level == leaf.level && p.hang == hang && flow.is_some() && p.flow == flow && p.justify == justify && !tab && p.text != TAB => {
                        // In a run from right to left, the visual order is the reverse of the logical order.
                        if leaf.level % 2 == 1 {
                            p.text.insert_str(0, text);
                        } else {
                            p.text.push_str(text);
                        }
                        p.width += leaf.width;
                        p.src = (p.src.0.min(src.0), p.src.1.max(src.1));
                    }
                    _ => {
                        flush(&mut pending, &mut frames, &mut line_children, cx);
                        pending = Some(Pending { run: *run, level: leaf.level, x, text: text.clone(), width: leaf.width, src, hang, flow, pair: *pair, justify });
                    }
                }
                x += leaf.width;
            }
            LeafKind::Atom { b: ab, frag, dims, abs, v } => {
                flush(&mut pending, &mut frames, &mut line_children, cx);
                let mut frag = std::mem::replace(frag, Fragment::new(Rect::default(), FragKind::Line, Vec::new()));
                let top = baseline - v.above.unwrap_or(0.0);
                let (rx, ry) = relative(cx, &mut frag, &ab.style);
                frag.rect.x = x + dims.margin.left + rx;
                frag.rect.y = top + over_side(&dims.margin) + ry;
                let mark = v.mark.take().map(|mark| {
                    let (mark, own, pair) = *mark;
                    let extent = pair.and_then(|k| extents.get(&k)).copied().unwrap_or(own);
                    mark.fragment(x + (frag.rect.width + dims.margin.horizontal()) / 2.0, mark.y(extent, baseline))
                });
                x += frag.rect.width + dims.margin.horizontal();
                // The positioned boxes inside the atomic inline: their static positions move with it.
                let (s, e) = *abs;
                let e = e.min(cx.abs.len());
                for entry in &mut cx.abs[s.min(e)..e] {
                    entry.pos.x += frag.rect.x;
                    entry.pos.y += frag.rect.y + y;
                }
                match frames.last_mut() {
                    Some(f) => f.children.extend([Some(frag), mark].into_iter().flatten()),
                    None => line_children.extend([Some(frag), mark].into_iter().flatten()),
                }
            }
            LeafKind::Abs { b: ab, block_level, sy } => {
                // In a block from right to left the static position is a right edge: the box grows to the left
                // from the place that it has in the line.
                let rtl = style.direction == Direction::Rtl;
                let sx = match (*block_level, rtl) {
                    (true, false) => edges.0,
                    (true, true) => edges.1,
                    (false, _) => x,
                };
                cx.push_abs(ab, Point::new(sx, *sy), rtl);
            }
            LeafKind::Mark { run, at } => {
                flush(&mut pending, &mut frames, &mut line_children, cx);
                pending = Some(Pending { run: *run, level: leaf.level, x, text: String::new(), width: 0.0, src: (*at, *at), hang: false, flow: flow_of(*run, ""), pair: None, justify: (0.0, 0.0) });
                flush(&mut pending, &mut frames, &mut line_children, cx);
            }
            LeafKind::Empty => {}
        }
    }
    flush(&mut pending, &mut frames, &mut line_children, cx);
    while !frames.is_empty() {
        close_frame(&mut x, &mut frames, &mut line_children, cx);
    }
    if let Some(on_line) = on_line {
        // The box of `::first-line` is around the content of the line, without the hanging spaces.
        let hang = if rtl { 0.0 } else { shown - kept };
        let rect = Rect::new(left + offset, baseline - strut.ascent, (x - hang - left - offset).max(0.0), strut.ascent + strut.descent);
        for c in &mut line_children {
            c.rect.x -= rect.x;
            c.rect.y -= rect.y;
        }
        let frag = BoxFrag { style: on_line.clone(), node: None, role: "first-line", ..inline_box(b, Edges::default(), Edges::default()) };
        let mut frag = Fragment::new_box(rect, frag);
        frag.children = line_children;
        line_children = vec![frag];
    }
    drop(leaves);
    super::meter::sub(leaf_bytes);

    let overflows = if rtl { left + offset < left - 0.01 } else { x > right + 0.01 };
    if style.text_overflow != TextOverflow::Clip
        && style.used_overflow().0 != Overflow::Visible
        && container_width.is_finite()
        && !cx.is_measuring()
        && overflows
    {
        // The content of the line is wider than the line: an ellipsis or the string of `text-overflow` replaces the end
        // of the content. The end is at the left in a paragraph from right to left.
        ellipsize(cx, &b.style, style.text_overflow.text(), &mut line_children, (left, right), baseline, rtl);
    }

    let line_width = if container_width.is_finite() { container_width } else { content_width };
    let fragment =
        Fragment::new(Rect::new(0.0, y, line_width, line_height), FragKind::Line, line_children);
    Some(Line { fragment, baseline, content_width: content_width - before - after })
}

/// Puts an ellipsis after the content of a line that ends a clamped block container, and returns the baseline of the
/// line. `style` is the style of the block container of the line.
pub(super) fn put_ellipsis(cx: &mut LayoutCx, style: &Rc<ComputedStyle>, line: &mut Fragment) -> f32 {
    // The text gives the baseline. The boxes of a line without text do not need an exact one.
    let mut found = None;
    let mut work: Vec<(&Fragment, f32)> = line.children.iter().rev().map(|c| (c, 0.0)).collect();
    while let Some((f, y)) = work.pop() {
        match &f.kind {
            FragKind::Text(t) => {
                found = Some(y + f.rect.y + t.ascent);
                break;
            }
            FragKind::Box(b) if b.inline => work.extend(f.children.iter().rev().map(|c| (c, y + f.rect.y))),
            _ => {}
        }
    }
    let style = &first_line_style(&line.children).unwrap_or_else(|| style.clone());
    let m = cx.metrics(style);
    let baseline = found.unwrap_or(style.leading_above(&m, line.rect.height) + m.ascent);
    let rtl = style.direction == Direction::Rtl;
    let width = cx.measure(style, ELLIPSIS);
    // Content that is not at the start of the line moves, if the ellipsis needs the room.
    let (start, end) = line.children.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), c| (a.min(c.rect.x), b.max(c.rect.right())));
    let full = line.rect.width;
    let (room, need) = if rtl { (full - end, width - start) } else { (start, end + width - full) };
    if start.is_finite() && need > 0.0 && room > 0.0 {
        let shift = need.min(room) * if rtl { 1.0 } else { -1.0 };
        line.children.iter_mut().for_each(|c| c.rect.x += shift);
    }
    ellipsize(cx, style, ELLIPSIS, &mut line.children, (0.0, full), baseline, rtl);
    baseline
}

const ELLIPSIS: &str = "\u{2026}";

/// The style of the box of `::first-line`, if the line has one.
fn first_line_style(children: &[Fragment]) -> Option<Rc<ComputedStyle>> {
    match children {
        [Fragment { kind: FragKind::Box(b), .. }] if b.role == "first-line" => Some(b.style.clone()),
        _ => None,
    }
}

/// Puts an ellipsis or another text at the end of the content of a line between the two edges. Content that has no room goes away.
#[allow(clippy::too_many_arguments)]
fn ellipsize(cx: &mut LayoutCx, style: &Rc<ComputedStyle>, text: &str, children: &mut Vec<Fragment>, (left, right): (f32, f32), baseline: f32, rtl: bool) {
    if let Some(style) = first_line_style(children) {
        // The ellipsis is a part of the first line. The box keeps its width.
        let Rect { x, y, .. } = children[0].rect;
        return ellipsize(cx, &style, text, &mut children[0].children, (left - x, right - x), baseline - y, rtl);
    }
    let width = cx.measure(style, text);
    let m = cx.metrics(style);
    let mut first = true;
    let limit = if rtl { left + width } else { right - width };
    let end = cut_line(cx, children, limit, rtl, &mut first)
        .or_else(|| children.iter().map(|c| if rtl { c.rect.x } else { c.rect.right() }).reduce(|a, b| if rtl { a.min(b) } else { a.max(b) }))
        .unwrap_or(if rtl { right } else { left });
    let dots = Fragment::new(
        Rect::new(if rtl { end - width } else { end }, baseline - m.ascent, width, m.ascent + m.descent),
        FragKind::Text(Box::new(TextFrag {
            text: text.to_string(),
            style: style.clone(),
            node: None,
            font: cx.font(style),
            ascent: m.ascent,
            justify: 0.0,
            spread: 0.0,
            rtl: crate::direction::first_strong(text) == Some(Direction::Rtl),
            flow: crate::writing::text_flow(style, text.chars().next().unwrap_or(' ')),
            src: (0, 0),
            insets: None,
        })),
        Vec::new(),
    );
    // The children of a line are in visual order.
    if rtl {
        children.insert(0, dots);
    } else {
        children.push(dots);
    }
}

/// Removes the content of a line beyond `limit` (`text-overflow: ellipsis`): the content at the right of the
/// limit, or the content at the left of it if `left` is true. The children are in visual order.
/// The fragment that crosses the limit becomes shorter: a text fragment keeps the characters that fit, and an
/// atomic inline goes away. The first character or atomic inline of the line always stays (in a line that
/// loses its left part, that is the one at the right). `first` is true until one stays.
/// Returns the place where the content ends now, or `None` if all the content is before the limit.
fn cut_line(cx: &mut LayoutCx, children: &mut Vec<Fragment>, limit: f32, left: bool, first: &mut bool) -> Option<f32> {
    if crate::guard::stack_low() {
        return None;
    }
    let count = children.len();
    for step in 0..count {
        let i = if left { count - 1 - step } else { step };
        let c = &mut children[i];
        let inside = if left { c.rect.x >= limit - 0.01 } else { c.rect.right() <= limit + 0.01 };
        if inside {
            *first = false;
            continue;
        }
        let (x, far) = (c.rect.x, c.rect.right());
        // The width that the part that stays can have.
        let room = if left { far - limit } else { limit - x };
        let (keep, end) = match &mut c.kind {
            FragKind::Text(t) => {
                let st = t.style.clone();
                // The part that stays is at the visual start of the line. A fragment from right to left has
                // its logical start at the right.
                let prefix = left == t.rtl;
                let (mut from, mut to, mut width) = if prefix { (0, 0, 0.0) } else { (t.text.len(), t.text.len(), 0.0) };
                let mut chars: Vec<(usize, char)> = t.text.char_indices().collect();
                if !prefix {
                    chars.reverse();
                }
                for (n, (idx, ch)) in chars.into_iter().enumerate() {
                    let (s, e) = if prefix { (0, idx + ch.len_utf8()) } else { (idx, t.text.len()) };
                    let w = cx.measure(&st, &t.text[s..e]);
                    if w <= room + 0.01 || (*first && n == 0) {
                        (from, to, width) = (s, e, w);
                    } else {
                        break;
                    }
                }
                // The range of the text node follows the text if one byte of the node is one byte of the text.
                if (t.src.1 - t.src.0) as usize == t.text.len() {
                    t.src = (t.src.0 + from as u32, t.src.0 + to as u32);
                }
                t.text = t.text[from..to].to_string();
                // The emphasis marks of the characters that go away.
                let start = if left { far - x - width } else { 0.0 };
                c.children.retain_mut(|mark| {
                    mark.rect.x -= start;
                    let center = mark.rect.x + mark.rect.width / 2.0;
                    (0.0..=width).contains(&center)
                });
                c.rect.width = width;
                if left {
                    c.rect.x = far - width;
                }
                (to > from, if left { far - width } else { x + width })
            }
            FragKind::Box(bf) if bf.inline => {
                if left {
                    let start = cut_line(cx, &mut c.children, limit - x, true, first).unwrap_or((limit - x).min(far - x));
                    for inner in &mut c.children {
                        inner.rect.x -= start;
                    }
                    c.rect.x = x + start;
                    c.rect.width = far - x - start;
                    (true, x + start)
                } else {
                    let end = cut_line(cx, &mut c.children, limit - x, false, first).unwrap_or((limit - x).max(0.0));
                    c.rect.width = end;
                    (true, x + end)
                }
            }
            // An atomic inline, or a line.
            _ if *first => {
                *first = false;
                continue;
            }
            _ => (false, if left { far } else { x }),
        };
        if left {
            children.drain(..if keep { i } else { i + 1 });
        } else {
            children.truncate(if keep { i + 1 } else { i });
        }
        return Some(end);
    }
    None
}
