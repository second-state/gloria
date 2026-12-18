//! The line breaker: the decisions of the line breaks that the three loops over the units share. The loops are the loop
//! of `layout_inline`, `count_lines` (for `text-wrap-style: balance` and `pretty`), and `intrinsic::lines` (the
//! min-content and max-content widths). `Breaker::step` reads one unit of the line in work: it adds the room of the unit
//! to the line, it records the last place where the line can end, and it says if the line ends before the unit. A new
//! rule for a break opportunity or for the room of a unit goes here, so that the three loops have it.
//!
//! The rules here: the edges of the inline boxes (`closing_edges`), the tabs (`tab_width`), the spaces of
//! `break-spaces`, the hyphen of a soft hyphen, the marks of `hanging-punctuation` at the start and at the end of a
//! line, the space of `text-autospace`, the ruby pairs, and `text-indent` with `hanging` and `each-line`.
//!
//! The callers keep what only they do. A forced line break and a float go to the caller before `step`. The loop of
//! `layout_inline` places the floats (their room comes from `FloatCtx::line_band`), moves a line below a float, and
//! cuts a word for `overflow-wrap`; it gets these cases as `Step::Over`. `count_lines` stops at a float and at an
//! edge after the end of the line box. The `::first-line` units are not a case here: the loop of `layout_inline` makes
//! the units of the other lines after the first line, `count_lines` does not run on a first line with that style, and
//! `intrinsic` lays out such content.

use super::*;

/// The units of an inline formatting context that the line breaker reads.
pub(super) struct Items<'c, 'a> {
    pub(super) units: &'c [Unit<'a>],
    pub(super) runs: &'c [Run],
    pub(super) boxes: &'c [IBox<'a>],
    pub(super) pairs: &'c [Pair<'a>],
    /// The width of the margin box of the atomic inline at an index of `units`, if it is not the width of its
    /// fragment (the max-content width of `intrinsic`).
    pub(super) atom_width: Option<&'c dyn Fn(usize) -> f32>,
}

/// What the line does with a unit.
pub(super) enum Step {
    /// The unit is on the line.
    On,
    /// The unit is a tab on the line, and this is its width. The loop of `layout_inline` writes it into the unit,
    /// because `build_line` reads it there.
    Tab(f32),
    /// The line ends before the unit: the next line starts at the unit with this index.
    End(usize),
    /// The unit (a word, an atomic inline, or a ruby pair) does not fit, and the line has no place to end before it.
    /// `width` is the width of the unit, and `edges` is the width of the end edges of the inline boxes that close
    /// after it. The caller decides, and `Breaker::put` puts the unit on the line.
    Over { width: f32, edges: f32 },
}

/// The state of the line in work.
pub(super) struct Breaker {
    /// The first unit of the line.
    start: usize,
    /// The room that the units of the line take, from the start edge of the line.
    pub(super) w: f32,
    /// The last place where the line can end: the index of the first unit of the next line.
    pub(super) last_break: Option<usize>,
    /// The line has text or an atomic inline.
    pub(super) has_content: bool,
    /// The last unit with text was a space of `break-spaces`.
    after_solid: bool,
    /// The run of the last word, if the word ends with a soft hyphen.
    shy_before: Option<usize>,
    /// The ruby pair around the unit: the line has the width of the pair already.
    in_pair: Option<usize>,
}

/// The width of a tab at the distance `at` from the start edge of the block container: it ends at a tab stop, and
/// it is not narrower than one half of the width of a `0` (CSS Text 3, section 4.2).
pub(super) fn tab_width(cx: &mut LayoutCx, style: &ComputedStyle, at: f32) -> f32 {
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

/// The end edges of the inline boxes that close right after the unit `j`: they end on the line of the unit, so they
/// must fit there too.
fn closing_edges(units: &[Unit], boxes: &[IBox], j: usize) -> f32 {
    units[j + 1..].iter().map_while(|u| if let Unit::Close(k) = u { Some(boxes[*k].end_edge()) } else { None }).sum()
}

/// The place of a line break before the unit `j` of a line that starts at `start`: the inline boxes that open right
/// before the unit go to the next line.
pub(super) fn break_place(units: &[Unit], start: usize, j: usize) -> usize {
    let mut at = j;
    while at > start && matches!(units[at - 1], Unit::Open(_)) {
        at -= 1;
    }
    at
}

/// The end of a line with the forced line break `j`: the inline boxes that end at the break end on its line.
pub(super) fn forced_end(units: &[Unit], j: usize) -> usize {
    let mut end = j + 1;
    while let Some(Unit::Close(_)) = units.get(end) {
        end += 1;
    }
    end
}

/// The indent of `text-indent` of a line. The property names the first line, and with `each-line` the lines after a
/// forced line break too. `hanging` puts the indent on all other lines. `cb_width` is the base of a percentage.
pub(super) fn text_indent(style: &ComputedStyle, cb_width: f32, first_line: bool, after_forced: bool) -> f32 {
    let indent = &style.inherited.text.indent;
    let named = first_line || (after_forced && indent.each_line);
    if named != indent.hanging { indent.length.resolve(cb_width) } else { 0.0 }
}

impl Breaker {
    /// A line that starts at the unit `start` with the indent `indent`. `open` has the inline boxes that are open at
    /// the start of the line: a box with `box-decoration-break: clone` has its start edge again on each line. An
    /// opening mark at the start of the first line of the block container hangs.
    pub(super) fn new(cx: &mut LayoutCx, items: &Items, start: usize, indent: f32, first_line: bool, open: &[usize]) -> Breaker {
        let boxes = items.boxes;
        let mut w = indent + open.iter().filter(|k| boxes[**k].clones()).map(|k| boxes[*k].start_edge()).sum::<f32>();
        if first_line {
            w -= hanging::start(cx, &items.units[start..], items.runs, boxes);
        }
        Breaker { start, w, last_break: None, has_content: false, after_solid: false, shy_before: None, in_pair: None }
    }

    /// True if the unit in work is in a ruby pair whose width the line has.
    pub(super) fn in_pair(&self) -> bool {
        self.in_pair.is_some()
    }

    /// Reads the unit `j` of the line, with the room `avail`. `tab_origin` is the distance from the start edge of the
    /// block container to the start edge of the line: the tab stops start at the block container. A forced line break
    /// and a float are for the caller: the line does nothing with them.
    pub(super) fn step(&mut self, cx: &mut LayoutCx, items: &Items, j: usize, avail: f32, tab_origin: f32) -> Step {
        let Items { units, runs, boxes, pairs, atom_width } = *items;
        let unit = &units[j];
        match unit {
            Unit::Newline(..) | Unit::Float(_) | Unit::Done | Unit::Raw { .. } | Unit::Abs(_) => {}
            Unit::PairClose(k) => {
                if self.in_pair == Some(*k) {
                    self.in_pair = None;
                }
            }
            _ if self.in_pair.is_some() => {}
            Unit::Gap { width, .. } | Unit::Soft(width) => self.w += *width,
            // The end edge of a cloned box takes room only where the box closes, as in Chrome: the end edge of a part
            // of the box before a line break does not have to fit.
            Unit::Open(k) => self.w += boxes[*k].start_edge(),
            Unit::Close(k) => self.w += boxes[*k].end_edge(),
            Unit::Space { text, run, width, collapsible, solid, .. } => {
                // The position of a tab in the block container gives its width. Then the tab is a space.
                let tab = text == TAB;
                let sw = if tab { tab_width(cx, &runs[*run].style, tab_origin + self.w) } else { *width };
                if *solid {
                    // A space of `break-spaces` does not hang at the end of a line: it must fit. The line can end
                    // after each such space, but not between a word and the first space after it.
                    if self.after_solid && self.has_content {
                        self.last_break = Some(break_place(units, self.start, j));
                    }
                    if self.w + sw > avail + 0.01 && self.has_content {
                        if let Some(at) = self.last_break {
                            return Step::End(at);
                        }
                    }
                    self.w += sw;
                    self.has_content = true;
                    self.after_solid = true;
                } else {
                    if self.has_content || !*collapsible {
                        self.w += sw;
                    }
                    self.after_solid = false;
                }
                self.shy_before = None;
                if tab {
                    return Step::Tab(sw);
                }
            }
            Unit::Word { .. } | Unit::Atomic { .. } | Unit::PairOpen(..) => {
                let (uw, break_before, shy) = match unit {
                    Unit::Word { width, break_before, run, shy, .. } => (*width, *break_before, shy.then_some(*run)),
                    Unit::Atomic { frag, dims, break_before, .. } => {
                        let width = match atom_width {
                            Some(of) => of(j),
                            None => frag.as_ref().map_or(0.0, |f| f.rect.width) + dims.margin.horizontal(),
                        };
                        (width, *break_before, None)
                    }
                    Unit::PairOpen(k, _) => (pairs[*k].width, pairs[*k].break_before, None),
                    _ => unreachable!(),
                };
                // The hyphen of a soft hyphen must fit on the line, if the line has another place to end.
                let hyphen_fits = match self.shy_before {
                    Some(run) if self.last_break.is_some() => {
                        let style = &runs[run].style;
                        self.w + cx.measure(style, style.inherited.text.hyphenate_character.text()) <= avail + 0.01
                    }
                    _ => true,
                };
                self.shy_before = shy;
                if break_before && self.has_content && hyphen_fits {
                    // The line can end before this unit.
                    self.last_break = Some(break_place(units, self.start, j));
                }
                let edges = closing_edges(units, boxes, j);
                // A mark at the end of the unit can hang.
                let w = self.w + uw + edges;
                if w > avail + 0.01 && w - hanging::end(cx, units, runs, boxes, j, true) > avail + 0.01 {
                    if self.has_content {
                        if let Some(at) = self.last_break {
                            return Step::End(at);
                        }
                    }
                    return Step::Over { width: uw, edges };
                }
                self.put(unit, uw);
            }
        }
        Step::On
    }

    /// Puts the unit (a word, an atomic inline, or a ruby pair) with the width `width` on the line.
    pub(super) fn put(&mut self, unit: &Unit, width: f32) {
        self.w += width;
        self.has_content = true;
        self.after_solid = false;
        if let Unit::PairOpen(k, _) = unit {
            self.in_pair = Some(*k);
        }
    }
}
