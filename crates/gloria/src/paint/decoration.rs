//! The text decorations (CSS Text Decoration 4): the place, the thickness, and the style of the lines, and the gaps at
//! the descenders of the text (`text-decoration-skip-ink`).

use super::text_clip::Contours;
use super::{BorderStyle, DisplayItem};
use crate::geom::{Color, Point, Radii, Rect};
use crate::host::FontId;
use crate::layout::fragment::TextFrag;
use crate::layout::linebreak::is_wide;
use crate::style::{DecorLines, DecorStyle, Decoration, SkipInk, TextUnderlinePosition, WritingMode};
use crate::writing::TextFlow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The parts of a text that a line does not cross: the distances from the start of the text.
pub(crate) type Gaps = Rc<[(f32, f32)]>;

/// The gaps of the texts that the page painted.
#[derive(Default)]
pub(crate) struct InkCache(HashMap<InkKey, Gaps>);

#[derive(PartialEq, Eq, Hash)]
struct InkKey {
    font: FontId,
    text: String,
    rtl: bool,
    flow: TextFlow,
    /// The size, the two spacings, and the two edges of the line, as bits.
    numbers: [u32; 5],
}

/// The largest number of texts in the cache, and the longest text that gets gaps, in bytes.
const MAX_TEXTS: usize = 1024;
const MAX_TEXT: usize = 2048;

/// True if a character of the text can reach below the baseline. Most words of Latin text have none of them.
fn reaches_below(text: &str) -> bool {
    text.bytes().any(|b| !b.is_ascii() || matches!(b, b'g' | b'j' | b'p' | b'q' | b'y' | b'Q' | b',' | b';' | b'(' | b')' | b'[' | b']' | b'{' | b'}' | b'|' | b'/' | b'\\' | b'@' | b'$' | b'_'))
}

/// The gaps of a text item for a line between two distances from the baseline (from the middle of upright text).
/// `outline` gives the contours of an item.
pub(crate) fn gaps(cache: &RefCell<InkCache>, outline: &dyn Fn(&DisplayItem, &mut usize) -> Option<Contours>, item: &DisplayItem, band: (f32, f32)) -> Gaps {
    let DisplayItem::Text { text, font, size, letter_spacing, word_spacing, rtl, flow, .. } = item else { return Rc::from([]) };
    if text.len() > MAX_TEXT || !reaches_below(text) {
        return Rc::from([]);
    }
    let numbers = [*size, *letter_spacing, *word_spacing, band.0, band.1].map(f32::to_bits);
    let key = InkKey { font: *font, text: text.clone(), rtl: *rtl, flow: *flow, numbers };
    if let Some(gaps) = cache.borrow().0.get(&key) {
        return gaps.clone();
    }
    let mut at_zero = item.clone();
    if let DisplayItem::Text { origin, .. } = &mut at_zero {
        *origin = Point::default();
    }
    let contours = outline(&at_zero, &mut (1 << 16)).unwrap_or_default();
    let pad = (band.1 - band.0).clamp(1.0, 13.0);
    let mut found: Vec<(f32, f32)> = contours.iter().filter_map(|c| crossing(c, band, flow.is_vertical())).map(|(a, b)| (a - pad, b + pad)).collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.dedup_by(|next, last| {
        let joins = next.0 <= last.1;
        if joins {
            last.1 = last.1.max(next.1);
        }
        joins
    });
    let gaps: Gaps = found.into();
    let mut cache = cache.borrow_mut();
    if cache.0.len() >= MAX_TEXTS {
        cache.0.clear();
    }
    cache.0.insert(key, gaps.clone());
    gaps
}

/// The part of a contour in a band, along the line.
fn crossing(contour: &[Point], (from, to): (f32, f32), vertical: bool) -> Option<(f32, f32)> {
    // The coordinates along the line and across it.
    let axes = |p: &Point| if vertical { (p.y, p.x) } else { (p.x, p.y) };
    let mut out: Option<(f32, f32)> = None;
    for (p, q) in contour.iter().zip(contour.iter().cycle().skip(1)) {
        let ((pa, pc), (qa, qc)) = (axes(p), axes(q));
        if pc.max(qc) <= from || pc.min(qc) >= to {
            continue;
        }
        for edge in [pc.clamp(from, to), qc.clamp(from, to)] {
            let t = if pc == qc { 0.0 } else { (edge - pc) / (qc - pc) };
            let along = pa + t * (qa - pa);
            let (a, b) = out.unwrap_or((along, along));
            out = Some((a.min(along), b.max(along)));
        }
        if pc == qc {
            out = out.map(|(a, b)| (a.min(qa), b.max(qa)));
        }
    }
    out
}

/// The items of the decorations of a text fragment: the items below the text, and the items above it.
#[derive(Default)]
pub(super) struct Items {
    pub below: Vec<DisplayItem>,
    pub above: Vec<DisplayItem>,
}

/// Makes the items. `rect` is the rectangle of the fragment, and `baseline` is the place of the baseline across the
/// line of text. `gaps` gives the gaps for a line between two distances from the baseline.
pub(super) fn items(t: &TextFrag, rect: Rect, baseline: f32, shadow: Option<Color>, gaps: &dyn Fn((f32, f32)) -> Gaps) -> Items {
    let mut out = Items::default();
    for (i, d) in t.style.decorations.iter().enumerate() {
        let inset = t.insets.as_ref().and_then(|l| l.get(i)).copied().unwrap_or([0.0; 2]);
        let mut place = Place { t, rect, color: shadow.unwrap_or(d.color), d, inset, items: Vec::new() };
        if d.lines.0 & DecorLines::UNDERLINE != 0 {
            place.under(baseline, gaps);
        }
        if d.lines.0 & DecorLines::OVERLINE != 0 {
            place.over(baseline);
        }
        out.below.append(&mut place.items);
        if d.lines.0 & DecorLines::LINE_THROUGH != 0 {
            place.through(baseline);
        }
        out.above.append(&mut place.items);
    }
    out
}

struct Place<'a> {
    t: &'a TextFrag,
    rect: Rect,
    color: Color,
    d: &'a Decoration,
    /// The parts at the two ends of the fragment that the lines do not have.
    inset: [f32; 2],
    items: Vec<DisplayItem>,
}

impl Place<'_> {
    /// The direction from the baseline to the side under the text: to the left for vertical text.
    fn down(&self) -> f32 {
        match self.t.flow {
            TextFlow::Horizontal | TextFlow::SidewaysLeft => 1.0,
            TextFlow::Sideways | TextFlow::Upright => -1.0,
        }
    }

    /// The distances from the baseline to the two sides of the text, for text with the font size of the box.
    fn sides(&self) -> (f32, f32) {
        let scale = self.d.size / self.t.style.font_size.max(0.01);
        match self.t.flow {
            TextFlow::Upright => (self.d.size / 2.0, self.d.size / 2.0),
            _ => {
                let height = if self.t.flow.is_vertical() { self.rect.width } else { self.rect.height };
                (self.t.ascent * scale, (height - self.t.ascent) * scale)
            }
        }
    }

    fn under(&mut self, baseline: f32, gaps: &dyn Fn((f32, f32)) -> Gaps) {
        use TextUnderlinePosition as U;
        let (d, style, thickness) = (self.d, &self.t.style, self.d.thickness);
        let position = style.text_underline_position;
        let offset = d.offset.unwrap_or(0.0);
        let vertical_text = matches!(style.writing_mode, WritingMode::VerticalRl | WritingMode::VerticalLr) && self.t.flow.is_vertical();
        if vertical_text && (position != U::Auto || self.t.flow == TextFlow::Upright) {
            // A side of the characters of vertical text.
            let right = matches!(position, U::Right | U::UnderRight);
            let out = if right { 1.0 } else { -1.0 };
            let middle = self.rect.x + self.rect.width / 2.0;
            let edge = (middle + out * (d.size / 2.0)).round() - out * thickness;
            return self.line(edge + out * offset, out, None);
        }
        let below = matches!(position, U::Under | U::UnderLeft | U::UnderRight);
        let distance = match d.offset {
            _ if below => self.sides().1 + offset,
            Some(offset) => offset,
            None => (thickness / 2.0).ceil().max(1.0),
        };
        let down = self.down();
        let edge = (baseline + down * distance).round();
        let skips = match style.inherited.text.skip_ink {
            SkipInk::None => false,
            SkipInk::All => true,
            // The line does not skip the ideographs, as in Chrome.
            SkipInk::Auto => !self.t.text.chars().any(is_wide),
        };
        let (a, b) = (edge - baseline, edge - baseline + down * thickness);
        let gaps = (skips && self.t.flow != TextFlow::Upright).then(|| gaps((a.min(b), a.max(b))));
        self.line(edge, down, gaps);
    }

    fn over(&mut self, baseline: f32) {
        use TextUnderlinePosition as U;
        let style = &self.t.style;
        let vertical = matches!(style.writing_mode, WritingMode::VerticalRl | WritingMode::VerticalLr) && self.t.flow.is_vertical();
        // An underline at the right side of vertical text moves this line to the left side.
        if vertical && matches!(style.text_underline_position, U::Right | U::UnderRight) {
            let middle = self.rect.x + self.rect.width / 2.0;
            return self.line((middle - self.d.size / 2.0).round(), -1.0, None);
        }
        let up = -self.down();
        self.line((baseline + up * self.sides().0).round(), up, None);
    }

    fn through(&mut self, baseline: f32) {
        let up = -self.down();
        let thickness = self.d.thickness;
        // Double lines and a wave have their middle where one line has it.
        let whole = match self.d.style {
            DecorStyle::Double => 2.0 * thickness + 1.0,
            DecorStyle::Wavy => 2.0 * thickness + 2.0,
            _ => thickness,
        };
        let middle = if self.t.flow == TextFlow::Upright { baseline } else { baseline + up * self.sides().0 / 3.0 };
        self.line((middle - whole / 2.0).round(), 1.0, None);
    }

    /// Adds a line. One of its edges is at `edge`, and the line goes from there in the direction `out`.
    fn line(&mut self, edge: f32, out: f32, gaps: Option<Gaps>) {
        let t = self.d.thickness;
        let length = if self.t.flow.is_vertical() { self.rect.height } else { self.rect.width } - self.inset[1];
        let mut from = self.inset[0];
        let gaps = gaps.unwrap_or_else(|| Rc::from([]));
        for &(a, b) in gaps.iter().chain(&[(length, length)]) {
            let to = a.min(length);
            // A very short part between two gaps does not show.
            if to - from > if gaps.is_empty() { 0.0 } else { t / 2.0 } {
                match self.d.style {
                    DecorStyle::Solid => self.straight(from, to, edge + out * t / 2.0, BorderStyle::Solid),
                    DecorStyle::Dotted => self.straight(from, to, edge + out * t / 2.0, BorderStyle::Dotted),
                    DecorStyle::Dashed => self.straight(from, to, edge + out * t / 2.0, BorderStyle::Dashed),
                    DecorStyle::Double => {
                        self.straight(from, to, edge + out * t / 2.0, BorderStyle::Solid);
                        self.straight(from, to, edge + out * (1.5 * t + 1.0), BorderStyle::Solid);
                    }
                    DecorStyle::Wavy => self.wave(from, to, edge + out * (t + 1.0)),
                }
            }
            from = from.max(b);
        }
    }

    /// The point at a distance from the start of the fragment, and at a place across the line of text.
    fn point(&self, along: f32, across: f32) -> Point {
        if self.t.flow.is_vertical() {
            Point::new(across, self.rect.y + along)
        } else {
            Point::new(self.rect.x + along, across)
        }
    }

    fn straight(&mut self, from: f32, to: f32, across: f32, style: BorderStyle) {
        let (from, to) = (self.point(from, across), self.point(to, across));
        self.items.push(DisplayItem::Line { from, to, width: self.d.thickness, color: self.color, style });
    }

    /// A wave is a rectangle with the clip of its shape. The sizes are the ones of Chrome: a thickness of 2 pixels gives
    /// a wave that is 10 pixels long and 7 pixels high.
    fn wave(&mut self, from: f32, to: f32, middle: f32) {
        const STEPS_PER_WAVE: f32 = 12.0;
        const MAX_STEPS: f32 = 4096.0;
        let t = self.d.thickness;
        let (wave, height) = (4.0 * t.max(2.0) + 2.0, t / 2.0 + 1.5);
        let steps = ((to - from) / wave * STEPS_PER_WAVE).ceil().max(1.0);
        if steps > MAX_STEPS {
            return self.straight(from, to, middle, BorderStyle::Solid);
        }
        let at = |i: f32, side: f32| {
            let along = from + (to - from) * i / steps;
            let phase = along / wave * std::f32::consts::TAU;
            // The edge of a line with the thickness: the distance across grows where the line is not level.
            let slope = height * std::f32::consts::TAU / wave * phase.cos();
            self.point(along, middle - height * phase.sin() + side * t / 2.0 * slope.hypot(1.0))
        };
        let count = steps as usize;
        let points: Vec<Point> = (0..=count).map(|i| at(i as f32, -1.0)).chain((0..=count).rev().map(|i| at(i as f32, 1.0))).collect();
        let (a, b) = (self.point(from, middle - height - 2.0 * t), self.point(to, middle + height + 2.0 * t));
        let rect = Rect::new(a.x, a.y, b.x - a.x, b.y - a.y);
        self.items.push(DisplayItem::PushClipPolygon { points, even_odd: false });
        self.items.push(DisplayItem::Rect { rect, color: self.color, radii: Radii::ZERO });
        self.items.push(DisplayItem::PopClip);
    }
}
