//! The text of a text control: its lines, the place of the caret, the hit test, and its display items.
//!
//! The page lays out and paints the text of an `input` and of a `textarea` here, not in the inline layout.
//! Thus a byte offset in the value has an exact place, and the control can scroll its text.
//! The layout tree keeps a text child for the control: it gives only the baseline of the box.

use super::edit;
use gloria_js::unicode;
use crate::geom::{Color, Point, Radii, Rect};
use crate::font::font_of;
use crate::host::{FontId, TextHost};
use crate::layout::linebreak::{plain_breaks, Tailor};
use crate::linebreak::Break;
use crate::paint::build::ScrollRange;
use crate::paint::{BorderStyle, DisplayItem, Gradient, GradientShape};
use crate::style::{CaretShape, ComputedStyle, Direction, OverflowWrap, TextAlign, TextWrapMode, UnicodeBidi, WordBreak};

/// The character that a password field shows for each character of its value.
const BULLET: char = '\u{2022}';
/// The bytes of text that `paint_marks` measures for one control.
const MAX_MARK_WORK: usize = 1 << 20;

/// The color of the selection in a control with the focus, and in a control without it.
pub(crate) const SELECTION: Color = Color { r: 0xb3, g: 0xd4, b: 0xfc, a: 0xff };
pub(crate) const SELECTION_INACTIVE: Color = Color { r: 0xdc, g: 0xdc, b: 0xdc, a: 0xff };
pub(crate) const PLACEHOLDER: Color = Color { r: 117, g: 117, b: 117, a: 255 };

/// What a text control shows.
pub struct TextSource<'a> {
    pub value: &'a str,
    /// A password field: each character shows as a bullet.
    pub mask: bool,
    pub multiline: bool,
    /// The text of the composition and the byte offset in the value where it shows.
    pub preedit: Option<(usize, &'a str)>,
}

/// One line of the text. `start` and `end` are byte offsets in the shown text. `end` does not include the line break.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub start: usize,
    pub end: usize,
    /// The top of the line, relative to the top of the content box without the scroll offset.
    pub y: f32,
}

/// A part of a line of text with one direction. A line has its parts in visual order, from left to right.
/// `start` and `end` are byte offsets in the shown text. `x` is the place of the left end in the line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualRun {
    pub start: usize,
    pub end: usize,
    pub rtl: bool,
    pub x: f32,
    pub width: f32,
}

impl VisualRun {
    /// The horizontal place of an offset in the run. Spaces that hang at the end of a line can have a run that is
    /// narrower than their text: the places stay in the run.
    fn place(&self, host: &mut dyn TextHost, font: FontId, size: f32, text: &str, offset: usize) -> f32 {
        let before = if offset > self.start { host.measure(font, size, &text[self.start..offset]).min(self.width) } else { 0.0 };
        if self.rtl {
            self.x + self.width - before
        } else {
            self.x + before
        }
    }
}

/// The parts of one line of text with one direction, in visual order (the Unicode Bidirectional Algorithm, rules
/// P2 to L2, for one line). `base` is the paragraph level, or `None` for the level of the first strong
/// character. The offsets are `offset` plus byte offsets in `text`, and the places start at 0. Returns the parts
/// and the paragraph level.
pub fn visual_runs(host: &mut dyn TextHost, font: FontId, size: f32, text: &str, offset: usize, base: Option<u8>) -> (Vec<VisualRun>, u8) {
    use crate::bidi::{self, Class};
    let simple = base != Some(1)
        && !text.chars().any(|c| c as u32 >= 0x0590 && matches!(bidi::class(c), Class::R | Class::AL | Class::RLE | Class::RLO | Class::RLI));
    if simple {
        let width = if text.is_empty() { 0.0 } else { host.measure(font, size, text) };
        return (vec![VisualRun { start: offset, end: offset + text.len(), rtl: false, x: 0.0, width }], 0);
    }
    let classes: Vec<Class> = text.chars().map(bidi::class).collect();
    let brackets: Vec<bidi::Bracket> = text.chars().map(bidi::bracket).collect();
    let resolved = bidi::resolve(&classes, &brackets, base);
    let mut levels = resolved.levels;
    bidi::line_levels(&classes, &mut levels, resolved.level);
    // The parts with one level, in logical order.
    let mut parts: Vec<(usize, usize, u8)> = Vec::new();
    for ((at, _), level) in text.char_indices().zip(levels) {
        match parts.last_mut() {
            Some(p) if p.2 == level => {}
            _ => {
                if let Some(p) = parts.last_mut() {
                    p.1 = at;
                }
                parts.push((at, text.len(), level));
            }
        }
    }
    if parts.is_empty() {
        parts.push((0, 0, resolved.level));
    }
    bidi::reorder(&mut parts, |p| p.2);
    let mut x = 0.0;
    let runs = parts
        .into_iter()
        .map(|(start, end, level)| {
            let width = if start < end { host.measure(font, size, &text[start..end]) } else { 0.0 };
            let run = VisualRun { start: offset + start, end: offset + end, rtl: level % 2 == 1, x, width };
            x += width;
            run
        })
        .collect();
    (runs, resolved.level)
}

/// Adds the display items of one line of text: one item for each part with one direction. `origin` is the left
/// end of the baseline of the line.
pub(crate) fn push_line(out: &mut Vec<DisplayItem>, host: &mut dyn TextHost, font: FontId, size: f32, text: &str, origin: Point, color: Color) {
    for run in visual_runs(host, font, size, text, 0, None).0 {
        if run.start == run.end {
            continue;
        }
        out.push(DisplayItem::Text {
            origin: Point::new(origin.x + run.x, origin.y),
            text: text[run.start..run.end].to_string(),
            font,
            size,
            color,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            width: run.width,
            rtl: run.rtl,
            flow: Default::default(),
        });
    }
}

/// The lines of the text of one control.
pub struct TextLayout {
    /// The shown text: the value, with bullets for a password and with the composition in it.
    pub display: String,
    /// The offset in the shown text and the offset in the value of each character boundary, in order.
    bounds: Vec<(usize, usize)>,
    pub lines: Vec<Line>,
    /// The parts of each line with one direction, in visual order. The places include the alignment of the line.
    pub runs: Vec<Vec<VisualRun>>,
    /// The base direction of the text is right to left.
    pub rtl: bool,
    pub font: FontId,
    pub size: f32,
    pub ascent: f32,
    pub descent: f32,
    pub line_height: f32,
    /// The space above the text of a line (`ComputedStyle::leading_above`).
    leading: f32,
    /// The range of the composition in the shown text.
    pub preedit: Option<(usize, usize)>,
    multiline: bool,
}

impl TextLayout {
    /// Lays out the text for a content box of the given size.
    pub fn new(host: &mut dyn TextHost, style: &ComputedStyle, source: &TextSource, width: f32, height: f32) -> TextLayout {
        let font = font_of(host, style);
        let size = style.font_size;
        let m = style.line_metrics(host.metrics(font, size));
        let normal = m.ascent + m.descent + m.line_gap;
        // A `line-height` that is less than the normal one has no effect in an `input` (`LayoutCx::field_line`).
        let line_height = style.line_height_px(normal).max(if source.multiline { 1.0 } else { normal.max(1.0) });

        let mut display = String::with_capacity(source.value.len());
        let mut bounds = Vec::with_capacity(source.value.len() + 1);
        let mut preedit = None;
        let mut put_preedit = |at: usize, display: &mut String, bounds: &mut Vec<(usize, usize)>| {
            if let Some((_, text)) = source.preedit.filter(|(offset, text)| *offset == at && !text.is_empty()) {
                bounds.push((display.len(), at));
                let start = display.len();
                display.push_str(text);
                preedit = Some((start, display.len()));
            }
        };
        for (i, c) in source.value.char_indices() {
            put_preedit(i, &mut display, &mut bounds);
            bounds.push((display.len(), i));
            display.push(match c {
                _ if source.mask => style.inherited.text.security.mark().unwrap_or(BULLET),
                '\n' | '\r' if !source.multiline => ' ',
                c => c,
            });
        }
        put_preedit(source.value.len(), &mut display, &mut bounds);
        bounds.push((display.len(), source.value.len()));

        let mut lines = Vec::new();
        if source.multiline {
            let how = Wrap {
                tailor: Tailor::new(style, false),
                width: if style.text_wrap_mode == TextWrapMode::Nowrap { f32::INFINITY } else { width },
                anywhere: style.overflow_wrap != OverflowWrap::Normal || style.word_break == WordBreak::BreakWord,
            };
            let mut start = 0;
            for part in display.split('\n') {
                wrap(host, font, size, part, start, &how, &mut lines);
                start += part.len() + 1;
            }
            for (i, line) in lines.iter_mut().enumerate() {
                line.y = i as f32 * line_height;
            }
        } else {
            lines.push(Line { start: 0, end: display.len(), y: (height - line_height) / 2.0 });
        }
        // The direction of the control: `unicode-bidi: plaintext` (`dir=auto`) takes it from each line.
        let base = match style.unicode_bidi {
            UnicodeBidi::Plaintext => None,
            _ => Some(u8::from(style.direction == Direction::Rtl)),
        };
        let mut runs = Vec::with_capacity(lines.len());
        for line in &lines {
            // The spaces at the end of a line hang, as in the inline layout (`layout::inline::build_line`). Before
            // a forced line break they hang only if they do not fit.
            let text = &display[line.start..line.end];
            let text = if source.multiline { text.trim_end_matches(hangs) } else { text };
            let tail = line.start + text.len();
            let (mut parts, level) = visual_runs(host, font, size, text, line.start, base);
            let content: f32 = parts.iter().map(|r| r.width).sum();
            let hang = if tail < line.end { host.measure(font, size, &display[tail..line.end]) } else { 0.0 };
            let soft = display[line.end..].chars().next().is_some_and(|c| c != '\n');
            let kept = if soft { 0.0 } else { hang.min((width - content).max(0.0)) };
            let line_width = content + kept;
            // In a control from right to left, a line that is wider than the box overflows at the left side.
            let free = (width - line_width).max(if base == Some(1) { f32::NEG_INFINITY } else { 0.0 });
            let start = if level % 2 == 1 { free } else { 0.0 };
            let shift = match style.text_align {
                _ if free < 0.0 => free,
                TextAlign::Left | TextAlign::WebkitLeft => 0.0,
                TextAlign::Right | TextAlign::WebkitRight => free,
                TextAlign::Center | TextAlign::WebkitCenter => free / 2.0,
                TextAlign::Start | TextAlign::Justify => start,
                TextAlign::End => free - start,
            };
            let rtl = level % 2 == 1;
            let text_x = shift + if rtl { kept } else { 0.0 };
            for r in &mut parts {
                r.x += text_x;
            }
            if tail < line.end {
                // The spaces take the room up to the end of the line, and no more.
                let shown = hang.min(if rtl { text_x.max(0.0) } else { (width - text_x - content).max(0.0) });
                let run = VisualRun { start: tail, end: line.end, rtl, x: if rtl { text_x - shown } else { text_x + content }, width: shown };
                let at = if rtl { 0 } else { parts.len() };
                match parts.get_mut(if rtl { 0 } else { at - 1 }) {
                    Some(last) if shown + 0.01 > hang && last.rtl == rtl && last.end == tail => {
                        last.end = run.end;
                        last.width += shown;
                        last.x = last.x.min(run.x);
                    }
                    _ => parts.insert(at, run),
                }
            }
            runs.push(parts);
        }
        let rtl = base == Some(1);
        TextLayout { display, bounds, lines, runs, rtl, font, size, ascent: m.ascent, descent: m.descent, line_height, leading: style.leading_above(&m, line_height), preedit, multiline: source.multiline }
    }

    /// The part of line `index` that has an offset of the shown text: the part that starts at the offset or has
    /// it inside, or else the part that ends at it.
    fn run_at(&self, index: usize, display: usize) -> VisualRun {
        let runs = &self.runs[index];
        runs.iter()
            .find(|r| r.start <= display && display < r.end)
            .or_else(|| runs.iter().find(|r| r.end == display))
            .or(runs.first())
            .copied()
            .unwrap_or(VisualRun { start: display, end: display, rtl: false, x: 0.0, width: 0.0 })
    }

    /// The horizontal place of an offset of the shown text in line `index`.
    fn x_of(&self, host: &mut dyn TextHost, index: usize, display: usize) -> f32 {
        let line = self.lines[index];
        let display = display.clamp(line.start, line.end);
        self.run_at(index, display).place(host, self.font, self.size, &self.display, display)
    }

    /// The offset in the shown text of an offset in the value. The composition is after this place.
    pub fn to_display(&self, value: usize) -> usize {
        let i = self.bounds.partition_point(|b| b.1 < value);
        self.bounds.get(i).or(self.bounds.last()).map_or(0, |b| b.0)
    }

    /// The offset in the value of an offset in the shown text.
    pub fn to_value(&self, display: usize) -> usize {
        let i = self.bounds.partition_point(|b| b.0 <= display);
        self.bounds[i.saturating_sub(1)].1
    }

    /// The index of the line that has an offset of the shown text. A place at a soft line break is on the later line.
    pub fn line_of(&self, display: usize) -> usize {
        self.lines.iter().rposition(|l| l.start <= display).unwrap_or(0)
    }

    fn measure(&self, host: &mut dyn TextHost, start: usize, end: usize) -> f32 {
        if start >= end {
            0.0
        } else {
            host.measure(self.font, self.size, &self.display[start..end])
        }
    }

    /// The two sides of a caret that has the width of the character after it. `x` is the place of the caret in the line
    /// `i`. The caret at the end of a line has the width of a space. The caret after a text that fills the box is in the box.
    fn caret_sides(&self, host: &mut dyn TextHost, i: usize, x: f32, caret: usize, width: f32) -> (f32, f32) {
        let next = edit::next_boundary(&self.display, caret);
        let run = self.runs[i].iter().find(|r| r.start <= caret && next <= r.end && caret < next);
        let advance = match run {
            Some(run) => run.place(host, self.font, self.size, &self.display, next) - run.place(host, self.font, self.size, &self.display, caret),
            None => host.measure(self.font, self.size, " "),
        };
        let from = x.min(x + advance).min(width - advance.abs()).max(0.0);
        (from, from + advance.abs())
    }

    /// The line and the horizontal place of an offset of the shown text.
    pub fn place(&self, host: &mut dyn TextHost, display: usize) -> (usize, f32) {
        let i = self.line_of(display);
        (i, self.x_of(host, i, display))
    }

    /// The offset in the shown text at a point. The point is relative to the content box without the scroll offset.
    pub fn display_at(&self, host: &mut dyn TextHost, x: f32, y: f32) -> usize {
        let i = if self.multiline { ((y / self.line_height).floor().max(0.0) as usize).min(self.lines.len() - 1) } else { 0 };
        self.display_in_line(host, i, x)
    }

    /// The last place of the caret in a line. The place after the last character of a line that ends at a soft
    /// line break is the first place of the next line, so the caret stops before that character.
    fn line_end(&self, index: usize) -> usize {
        let line = self.lines[index];
        let soft = self.lines.get(index + 1).is_some_and(|next| next.start == line.end);
        if soft && line.end > line.start {
            edit::prev_boundary(&self.display, line.end).max(line.start)
        } else {
            line.end
        }
    }

    /// The offset in the shown text of the place in one line that is nearest to `x`.
    pub fn display_in_line(&self, host: &mut dyn TextHost, index: usize, x: f32) -> usize {
        // The part of the line at `x`, in visual order.
        let runs = &self.runs[index];
        let Some(run) = runs.iter().find(|r| x < r.x + r.width).or(runs.last()).copied() else { return self.lines[index].start };
        let end = run.end.min(self.line_end(index)).max(run.start);
        let stops = edit::boundaries(&self.display[run.start..end]);
        // The distance from the start of the part: from its right end in a part from right to left.
        let x = if run.rtl { run.x + run.width - x } else { x - run.x };
        // The width of a prefix grows with its length: a binary search finds the last stop that is not after `x`.
        let (mut low, mut high) = (0, stops.len() - 1);
        while low < high {
            let middle = (low + high).div_ceil(2);
            if self.measure(host, run.start, run.start + stops[middle]).min(run.width) <= x {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        if low + 1 < stops.len() {
            let before = self.measure(host, run.start, run.start + stops[low]);
            let after = self.measure(host, run.start, run.start + stops[low + 1]);
            if x - before > after - x {
                low += 1;
            }
        }
        run.start + stops[low]
    }

    /// The offset in the value at a point.
    pub fn value_at(&self, host: &mut dyn TextHost, x: f32, y: f32) -> usize {
        self.to_value(self.display_at(host, x, y))
    }

    /// The offsets in the value of the start and of the end of the line that has an offset of the value.
    pub fn line_range(&self, value: usize) -> (usize, usize) {
        let index = self.line_of(self.to_display(value));
        (self.to_value(self.lines[index].start), self.to_value(self.line_end(index)))
    }

    /// The offset in the value of the place one line above (`delta` -1) or below (`delta` 1) an offset, at the
    /// horizontal place `x`. The result is `None` if there is no such line.
    pub fn vertical(&self, host: &mut dyn TextHost, value: usize, delta: i32, x: f32) -> Option<usize> {
        let line = self.line_of(self.to_display(value)) as i32 + delta;
        if line < 0 || line as usize >= self.lines.len() {
            return None;
        }
        Some(self.to_value(self.display_in_line(host, line as usize, x)))
    }

    /// The height of all lines.
    pub fn height(&self) -> f32 {
        if self.multiline {
            self.lines.len() as f32 * self.line_height
        } else {
            self.line_height
        }
    }

    /// The range of the scroll offset of the text in a content box with this size, with the signs of CSSOM View
    /// (`paint::build::ScrollRange`). The text of a `textarea` shows in the padding too: `end` is the padding at the end
    /// side of the line.
    pub fn scroll_range(&self, size: (f32, f32), end: f32) -> ScrollRange {
        let runs = self.runs.iter().flatten();
        let mut range = ScrollRange::default();
        // The line of an `input` has its place in the middle of the box, also if it is higher: it does not scroll there.
        range.max.y = if self.multiline { (self.height() - size.1).max(0.0) } else { 0.0 };
        let end = if self.multiline { end } else { 0.0 };
        if self.rtl {
            range.min.x = (runs.map(|r| r.x).fold(0.0, f32::min) + end).min(0.0);
        } else {
            let over = runs.map(|r| r.x + r.width).fold(0.0, f32::max) - size.0 - end;
            // One more pixel of an `input` has the place of a caret at the end of the text.
            range.max.x = if over > 0.0 { over + if self.multiline { 0.0 } else { 1.0 } } else { 0.0 };
        }
        range
    }
}

/// How the lines of a text control break: the properties of CSS Text of its style.
struct Wrap {
    tailor: Tailor,
    /// The width of the box, or infinity for `white-space: pre` and `nowrap`.
    width: f32,
    /// A word that is wider than the box breaks between two clusters (`overflow-wrap`).
    anywhere: bool,
}

/// True for white space that stays at the end of a line: it does not move a word to the next line.
fn hangs(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\u{3000}')
}

/// Breaks one paragraph into lines. A line breaks at a break opportunity of the Unicode Line Breaking Algorithm
/// (`crate::linebreak`), as a line of the inline layout does. The white space is preserved, and the spaces at the
/// end of a line stay on that line. A word that is wider than the box breaks between two clusters.
fn wrap(host: &mut dyn TextHost, font: FontId, size: f32, text: &str, base: usize, how: &Wrap, lines: &mut Vec<Line>) {
    let width = how.width;
    let breaks = plain_breaks(text, &how.tailor);
    // The byte offset of each place where a line can end, with true for a place where it must end.
    let mut stops: Vec<(usize, bool)> = text
        .char_indices()
        .zip(&breaks)
        .skip(1)
        .filter(|(_, b)| **b != Break::No)
        .map(|((at, _), b)| (at, *b == Break::Mandatory))
        .collect();
    stops.push((text.len(), false));
    let mut measure = |start: usize, end: usize| if start < end { host.measure(font, size, &text[start..end]) } else { 0.0 };
    let mut line_start = 0;
    let mut x = 0.0f32;
    let mut pos = 0;
    let mut forced = false;
    for (end, must) in stops {
        // One token: the text up to the next opportunity. The white space at its end hangs.
        let word_end = pos + text[pos..end].trim_end_matches(hangs).len();
        let word = measure(pos, word_end);
        if forced || (x > 0.0 && x + word > width) {
            lines.push(Line { start: base + line_start, end: base + pos, y: 0.0 });
            line_start = pos;
            x = 0.0;
        }
        if x == 0.0 && word > width && how.anywhere {
            let mut at = pos;
            while at < word_end {
                let next = edit::next_boundary(text, at);
                let w = measure(at, next);
                if x > 0.0 && x + w > width {
                    lines.push(Line { start: base + line_start, end: base + at, y: 0.0 });
                    line_start = at;
                    x = 0.0;
                }
                x += w;
                at = next;
            }
            x += measure(word_end, end);
        } else {
            x += measure(pos, end);
        }
        pos = end;
        forced = must;
    }
    lines.push(Line { start: base + line_start, end: base + text.len(), y: 0.0 });
}

/// What the paint of one text control needs.
pub struct TextPaint {
    pub color: Color,
    /// The selection as two offsets of the shown text, with the start first.
    pub selection: Option<(usize, usize)>,
    /// The offset of the caret in the shown text, if the caret shows now.
    pub caret: Option<usize>,
    pub caret_color: Color,
    pub caret_shape: CaretShape,
    pub focused: bool,
    /// The colors of `::selection`, if a style sheet gives them: the background and the text.
    pub selection_background: Option<Color>,
    pub selection_color: Option<Color>,
    pub scroll: Point,
    /// The size of the content box.
    pub width: f32,
    pub height: f32,
}

/// Makes the display items of the text. The coordinates are relative to the content box of the control.
pub fn paint(host: &mut dyn TextHost, layout: &TextLayout, p: &TextPaint, out: &mut Vec<DisplayItem>) {
    let half_leading = layout.leading;
    let visible = |line: &Line| line.y - p.scroll.y < p.height + layout.line_height && line.y - p.scroll.y + layout.line_height > -layout.line_height;
    if let Some((start, end)) = p.selection.filter(|(s, e)| s < e) {
        for (i, line) in layout.lines.iter().enumerate() {
            if end < line.start || start > line.end || !visible(line) {
                continue;
            }
            let color = p.selection_background.unwrap_or(if p.focused { SELECTION } else { SELECTION_INACTIVE });
            let mut rect = |x0: f32, x1: f32| {
                if x1 > x0 {
                    out.push(DisplayItem::Rect {
                        rect: Rect::new(x0 - p.scroll.x, line.y - p.scroll.y, x1 - x0, layout.line_height),
                        color,
                        radii: Radii::ZERO,
                    });
                }
            };
            for run in layout.runs[i].clone() {
                let (a, b) = (start.max(run.start), end.min(run.end));
                if a < b {
                    let xa = run.place(host, layout.font, layout.size, &layout.display, a);
                    let xb = run.place(host, layout.font, layout.size, &layout.display, b);
                    rect(xa.min(xb), xa.max(xb));
                }
            }
            // A selection that goes on after the end of the line shows the line break as a short box.
            if end > line.end && i + 1 < layout.lines.len() {
                let x = layout.x_of(host, i, line.end);
                let w = layout.size * 0.3;
                if layout.rtl {
                    rect(x - w, x);
                } else {
                    rect(x, x + w);
                }
            }
        }
    }
    let caret = p.caret.map(|caret| {
        let (i, x) = layout.place(host, caret);
        (i, x, caret)
    });
    // The text is above a block.
    if let Some((i, x, caret)) = caret.filter(|_| p.caret_shape == CaretShape::Block) {
        let (from, to) = layout.caret_sides(host, i, x - p.scroll.x, caret, p.width);
        let rect = Rect::new(from, layout.lines[i].y - p.scroll.y + half_leading, to - from, layout.ascent + layout.descent);
        out.push(DisplayItem::Rect { rect, color: p.caret_color, radii: Radii::ZERO });
    }
    for (i, line) in layout.lines.iter().enumerate().filter(|(_, l)| visible(l)) {
        let text = &layout.display[line.start..line.end];
        if text.chars().all(unicode::is_white_space) {
            continue;
        }
        // The selected text has its own color if `::selection` gives one: then the line is three runs of text.
        let selected = match (p.selection, p.selection_color) {
            (Some((s, e)), Some(color)) if s < e && s < line.end && e > line.start => Some((s.max(line.start), e.min(line.end), color)),
            _ => None,
        };
        let runs = match selected {
            Some((s, e, color)) => vec![(line.start, s, p.color), (s, e, color), (e, line.end, p.color)],
            None => vec![(line.start, line.end, p.color)],
        };
        // Each part with one direction, in visual order, in the parts with one color.
        for run in &layout.runs[i] {
            for &(start, end, color) in &runs {
                let (start, end) = (start.max(run.start), end.min(run.end));
                if start >= end || layout.display[start..end].chars().all(unicode::is_white_space) {
                    continue;
                }
                let xa = run.place(host, layout.font, layout.size, &layout.display, start);
                let xb = run.place(host, layout.font, layout.size, &layout.display, end);
                out.push(DisplayItem::Text {
                    origin: Point::new(xa.min(xb) - p.scroll.x, line.y - p.scroll.y + half_leading + layout.ascent),
                    text: layout.display[start..end].to_string(),
                    font: layout.font,
                    size: layout.size,
                    color,
                    letter_spacing: 0.0,
                    word_spacing: 0.0,
                    width: layout.measure(host, start, end),
                    rtl: run.rtl,
                    flow: Default::default(),
                });
            }
        }
    }
    if let Some((start, end)) = layout.preedit {
        // The composition has a line under it: the text is not in the value yet.
        for (i, line) in layout.lines.iter().enumerate() {
            for run in &layout.runs[i] {
                let (s, e) = (start.max(run.start), end.min(run.end));
                if s >= e {
                    continue;
                }
                let xa = run.place(host, layout.font, layout.size, &layout.display, s) - p.scroll.x;
                let xb = run.place(host, layout.font, layout.size, &layout.display, e) - p.scroll.x;
                let y = (line.y - p.scroll.y + half_leading + layout.ascent + layout.size * 0.12).round() + 0.5;
                out.push(DisplayItem::Line { from: Point::new(xa.min(xb), y), to: Point::new(xa.max(xb), y), width: 1.0, color: p.color, style: BorderStyle::Solid });
            }
        }
    }
    if let Some((i, x, caret)) = caret.filter(|_| p.caret_shape != CaretShape::Block) {
        let line = layout.lines[i];
        // The caret after a text that fills the box is in the box.
        let (x, y) = (x - p.scroll.x, line.y - p.scroll.y + half_leading);
        let height = layout.ascent + layout.descent;
        out.push(DisplayItem::Rect {
            rect: match p.caret_shape {
                CaretShape::Underscore => {
                    let (from, to) = layout.caret_sides(host, i, x, caret, p.width);
                    Rect::new(from, y + height - 1.0, to - from, 1.0)
                }
                _ => Rect::new(x.min(p.width - 1.0).max(0.0).round(), y, 1.0, height),
            },
            color: p.caret_color,
            radii: Radii::ZERO,
        });
    }
}

/// Adds the matches of the text search to the items of `paint`: two byte offsets of the value, in order, and true
/// for the active match.
pub(crate) fn paint_marks(host: &mut dyn TextHost, layout: &TextLayout, p: &TextPaint, marks: &[(usize, usize, bool)], dark: bool, out: &mut Vec<DisplayItem>) {
    let mut work = MAX_MARK_WORK;
    let top = layout.leading + layout.ascent;
    for (i, line) in layout.lines.iter().enumerate() {
        let y = line.y - p.scroll.y;
        if y >= p.height || y + layout.line_height <= 0.0 {
            continue;
        }
        // The part of the line that shows. A line with more than one run can have its parts in another order.
        let (mut start, mut end) = (line.start, line.end);
        if layout.runs[i].len() == 1 && !marks.is_empty() {
            let (a, b) = (layout.display_in_line(host, i, p.scroll.x), layout.display_in_line(host, i, p.scroll.x + p.width));
            start = edit::prev_boundary(&layout.display, a.min(b)).max(start);
            end = edit::next_boundary(&layout.display, a.max(b)).min(end);
        }
        let first = marks.partition_point(|m| layout.to_display(m.1) <= start);
        let last = marks.partition_point(|m| layout.to_display(m.0) < end);
        let marks = &marks[first.min(last)..last];
        // The active match is the first one: the work has a limit.
        for &(from, to, active) in marks.iter().filter(|m| m.2).chain(marks.iter().filter(|m| !m.2)) {
            let (background, color) = crate::find::colors(active, dark);
            let (from, to) = (layout.to_display(from), layout.to_display(to));
            for run in &layout.runs[i] {
                if work == 0 {
                    return;
                }
                work -= 1;
                let (a, b) = (from.max(run.start).max(line.start), to.min(run.end).min(line.end));
                if a >= b {
                    continue;
                }
                work = work.saturating_sub(a + b - 2 * run.start);
                let xa = run.place(host, layout.font, layout.size, &layout.display, a);
                let xb = run.place(host, layout.font, layout.size, &layout.display, b);
                let (x, width) = (xa.min(xb) - p.scroll.x, (xa - xb).abs());
                out.push(DisplayItem::Rect { rect: Rect::new(x, y, width, layout.line_height), color: background, radii: Radii::ZERO });
                out.push(DisplayItem::Text {
                    origin: Point::new(x, y + top),
                    text: layout.display[a..b].to_string(),
                    font: layout.font,
                    size: layout.size,
                    color,
                    letter_spacing: 0.0,
                    word_spacing: 0.0,
                    width,
                    rtl: run.rtl,
                    flow: Default::default(),
                });
            }
        }
    }
}

/// The range of the scroll offset of a text control from the layout of the text that it shows.
pub(crate) fn control_range(layout: &TextLayout, style: &ComputedStyle, content: &Rect, padding: &crate::geom::Edges) -> ScrollRange {
    let end = if style.direction == Direction::Rtl { padding.left } else { padding.right };
    layout.scroll_range((content.width, content.height), end)
}

/// Changes a scroll offset so that it is in its range, and so that the caret shows if `caret` has its place and
/// the top of its line.
pub fn clamp_scroll(scroll: Point, range: &ScrollRange, bx: (f32, f32), caret: Option<(f32, f32)>, line_height: f32) -> Point {
    let mut s = scroll;
    if let Some((x, y)) = caret {
        if x < s.x {
            s.x = x;
        } else if x + 1.0 > s.x + bx.0 {
            s.x = x + 1.0 - bx.0;
        }
        if y < s.y {
            s.y = y;
        } else if y + line_height > s.y + bx.1 {
            s.y = y + line_height - bx.1;
        }
    }
    range.clamp(s)
}

/// Moves a display item of a control to the page position of the content box of the control.
pub(crate) fn translate(item: &DisplayItem, dx: f32, dy: f32) -> DisplayItem {
    let mut item = item.clone();
    match &mut item {
        DisplayItem::Rect { rect, .. } | DisplayItem::Border { rect, .. } | DisplayItem::Shadow { rect, .. } | DisplayItem::PushClip { rect, .. } => {
            *rect = rect.translate(dx, dy);
        }
        DisplayItem::Text { origin, .. } => *origin = Point::new(origin.x + dx, origin.y + dy),
        // The icons of a control bar (`super::media`).
        DisplayItem::PushClipPolygon { points, .. } => points.iter_mut().for_each(|p| *p = Point::new(p.x + dx, p.y + dy)),
        DisplayItem::Line { from, to, .. } => {
            *from = Point::new(from.x + dx, from.y + dy);
            *to = Point::new(to.x + dx, to.y + dy);
        }
        // The only gradient of a control is the linear gradient of a gauge (`super::gauge`).
        DisplayItem::Gradient { rect, gradient: Gradient { shape: GradientShape::Linear { start, end }, .. }, .. } => {
            *rect = rect.translate(dx, dy);
            *start = Point::new(start.x + dx, start.y + dy);
            *end = Point::new(end.x + dx, end.y + dy);
        }
        _ => {}
    }
    item
}
