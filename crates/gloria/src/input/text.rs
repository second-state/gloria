//! The text of a text control: its lines, the place of the caret, the hit test, and its display items.
//!
//! The page lays out and paints the text of an `input` and of a `textarea` here, not in the inline layout.
//! Thus a byte offset in the value has an exact place, and the control can scroll its text.
//! The layout tree keeps a text child for the control: it gives only the baseline of the box.

use super::edit;
use gloria_js::unicode;
use crate::geom::{Color, Point, Radii, Rect};
use crate::host::{FontId, FontQuery, TextHost};
use crate::layout::linebreak::is_wide;
use crate::paint::{BorderStyle, DisplayItem};
use crate::style::{ComputedStyle, FontStyle, TextAlign};

/// The character that a password field shows for each character of its value.
const BULLET: char = '\u{2022}';

/// The color of the selection in a control with the focus, and in a control without it.
const SELECTION: Color = Color { r: 0xb3, g: 0xd4, b: 0xfc, a: 0xff };
const SELECTION_INACTIVE: Color = Color { r: 0xdc, g: 0xdc, b: 0xdc, a: 0xff };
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
    /// The left edge of the line, relative to the left edge of the content box without the scroll offset.
    /// It is not zero if `text-align` moves a line that is narrower than the box.
    pub x: f32,
}

/// The lines of the text of one control.
pub struct TextLayout {
    /// The shown text: the value, with bullets for a password and with the composition in it.
    pub display: String,
    /// The offset in the shown text and the offset in the value of each character boundary, in order.
    bounds: Vec<(usize, usize)>,
    pub lines: Vec<Line>,
    pub font: FontId,
    pub size: f32,
    pub ascent: f32,
    pub descent: f32,
    pub line_height: f32,
    /// The range of the composition in the shown text.
    pub preedit: Option<(usize, usize)>,
    multiline: bool,
}

/// The font of a style.
pub(crate) fn font_of(host: &mut dyn TextHost, style: &ComputedStyle) -> FontId {
    host.font(&FontQuery { families: &style.font_family, weight: style.font_weight, italic: style.font_style == FontStyle::Italic, web_fonts: &[] })
}

impl TextLayout {
    /// Lays out the text for a content box of the given size.
    pub fn new(host: &mut dyn TextHost, style: &ComputedStyle, source: &TextSource, width: f32, height: f32) -> TextLayout {
        let font = font_of(host, style);
        let size = style.font_size;
        let m = host.metrics(font, size);
        let line_height = style.line_height_px(m.ascent + m.descent + m.line_gap).max(1.0);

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
                _ if source.mask => BULLET,
                '\n' | '\r' if !source.multiline => ' ',
                c => c,
            });
        }
        put_preedit(source.value.len(), &mut display, &mut bounds);
        bounds.push((display.len(), source.value.len()));

        let mut lines = Vec::new();
        if source.multiline {
            let mut start = 0;
            for part in display.split('\n') {
                wrap(host, font, size, part, start, width, &mut lines);
                start += part.len() + 1;
            }
            for (i, line) in lines.iter_mut().enumerate() {
                line.y = i as f32 * line_height;
            }
        } else {
            lines.push(Line { start: 0, end: display.len(), y: ((height - line_height) / 2.0).max(0.0), x: 0.0 });
        }
        // A line that is narrower than the box moves to the center or to the right edge. One pixel at the right
        // edge stays free for the caret. A line that is wider starts at the left edge, so the control can scroll.
        let part = match style.text_align {
            TextAlign::Center | TextAlign::WebkitCenter => 0.5,
            TextAlign::Right | TextAlign::End => 1.0,
            TextAlign::Start | TextAlign::Left | TextAlign::Justify => 0.0,
        };
        if part > 0.0 {
            for line in &mut lines {
                let free = width - host.measure(font, size, &display[line.start..line.end]);
                line.x = if part == 1.0 { (free - 1.0).max(0.0) } else { (free * part).max(0.0).floor() };
            }
        }
        TextLayout { display, bounds, lines, font, size, ascent: m.ascent, descent: m.descent, line_height, preedit, multiline: source.multiline }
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

    /// The line and the horizontal place of an offset of the shown text.
    pub fn place(&self, host: &mut dyn TextHost, display: usize) -> (usize, f32) {
        let i = self.line_of(display);
        let line = self.lines[i];
        (i, line.x + self.measure(host, line.start, display.min(line.end)))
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
        let line = self.lines[index];
        let x = x - line.x;
        let stops = edit::boundaries(&self.display[line.start..self.line_end(index)]);
        // The width of a prefix grows with its length: a binary search finds the last stop that is not after `x`.
        let (mut low, mut high) = (0, stops.len() - 1);
        while low < high {
            let middle = (low + high).div_ceil(2);
            if self.measure(host, line.start, line.start + stops[middle]) <= x {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        if low + 1 < stops.len() {
            let before = self.measure(host, line.start, line.start + stops[low]);
            let after = self.measure(host, line.start, line.start + stops[low + 1]);
            if x - before > after - x {
                low += 1;
            }
        }
        line.start + stops[low]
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

    /// The width of the longest line.
    pub fn width(&self, host: &mut dyn TextHost) -> f32 {
        self.lines.iter().map(|l| l.x + self.measure(host, l.start, l.end)).fold(0.0, f32::max)
    }
}

/// Breaks one paragraph into lines. A line breaks after white space and before and after a wide character.
/// A word that is wider than the box breaks between two clusters.
fn wrap(host: &mut dyn TextHost, font: FontId, size: f32, text: &str, base: usize, width: f32, lines: &mut Vec<Line>) {
    let mut measure = |start: usize, end: usize| if start < end { host.measure(font, size, &text[start..end]) } else { 0.0 };
    let mut line_start = 0;
    let mut x = 0.0f32;
    let mut pos = 0;
    while pos < text.len() {
        // One token: a word (or one wide character) and the white space after it.
        let mut word_end = pos;
        for (i, c) in text[pos..].char_indices() {
            if unicode::is_white_space(c) || (i > 0 && (is_wide(c) || text[pos..pos + i].chars().next_back().is_some_and(is_wide))) {
                break;
            }
            word_end = pos + i + c.len_utf8();
        }
        let mut end = word_end;
        for c in text[word_end..].chars() {
            if !unicode::is_white_space(c) {
                break;
            }
            end += c.len_utf8();
        }
        let word = measure(pos, word_end);
        if x > 0.0 && x + word > width {
            lines.push(Line { start: base + line_start, end: base + pos, y: 0.0, x: 0.0 });
            line_start = pos;
            x = 0.0;
        }
        if x == 0.0 && word > width {
            let mut at = pos;
            while at < word_end {
                let next = edit::next_boundary(text, at);
                let w = measure(at, next);
                if x > 0.0 && x + w > width {
                    lines.push(Line { start: base + line_start, end: base + at, y: 0.0, x: 0.0 });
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
    }
    lines.push(Line { start: base + line_start, end: base + text.len(), y: 0.0, x: 0.0 });
}

/// What the paint of one text control needs.
pub struct TextPaint {
    pub color: Color,
    /// The selection as two offsets of the shown text, with the start first.
    pub selection: Option<(usize, usize)>,
    /// The offset of the caret in the shown text, if the caret shows now.
    pub caret: Option<usize>,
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
    let half_leading = (layout.line_height - layout.ascent - layout.descent) / 2.0;
    let visible = |line: &Line| line.y - p.scroll.y < p.height + layout.line_height && line.y - p.scroll.y + layout.line_height > -layout.line_height;
    if let Some((start, end)) = p.selection.filter(|(s, e)| s < e) {
        for (i, line) in layout.lines.iter().enumerate() {
            if end < line.start || start > line.end || !visible(line) {
                continue;
            }
            let x0 = line.x + layout.measure(host, line.start, start.max(line.start));
            let mut x1 = line.x + layout.measure(host, line.start, end.min(line.end));
            // A selection that goes on after the end of the line shows the line break as a short box.
            if end > line.end && i + 1 < layout.lines.len() {
                x1 += layout.size * 0.3;
            }
            if x1 > x0 {
                out.push(DisplayItem::Rect {
                    rect: Rect::new(x0 - p.scroll.x, line.y - p.scroll.y, x1 - x0, layout.line_height),
                    color: p.selection_background.unwrap_or(if p.focused { SELECTION } else { SELECTION_INACTIVE }),
                    radii: Radii::ZERO,
                });
            }
        }
    }
    for line in layout.lines.iter().filter(|l| visible(l)) {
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
        for (start, end, color) in runs {
            if layout.display[start..end].chars().all(unicode::is_white_space) {
                continue;
            }
            let x = line.x + layout.measure(host, line.start, start);
            out.push(DisplayItem::Text {
                origin: Point::new(x - p.scroll.x, line.y - p.scroll.y + half_leading + layout.ascent),
                text: layout.display[start..end].to_string(),
                font: layout.font,
                size: layout.size,
                color,
                letter_spacing: 0.0,
                word_spacing: 0.0,
                width: layout.measure(host, start, end),
            });
        }
    }
    if let Some((start, end)) = layout.preedit {
        // The composition has a line under it: the text is not in the value yet.
        for line in &layout.lines {
            let (s, e) = (start.max(line.start), end.min(line.end));
            if s >= e {
                continue;
            }
            let x0 = line.x + layout.measure(host, line.start, s) - p.scroll.x;
            let x1 = line.x + layout.measure(host, line.start, e) - p.scroll.x;
            let y = (line.y - p.scroll.y + half_leading + layout.ascent + layout.size * 0.12).round() + 0.5;
            out.push(DisplayItem::Line { from: Point::new(x0, y), to: Point::new(x1, y), width: 1.0, color: p.color, style: BorderStyle::Solid });
        }
    }
    if let Some(caret) = p.caret {
        let (i, x) = layout.place(host, caret);
        let line = layout.lines[i];
        out.push(DisplayItem::Rect {
            rect: Rect::new((x - p.scroll.x).round(), line.y - p.scroll.y + half_leading, 1.0, layout.ascent + layout.descent),
            color: p.color,
            radii: Radii::ZERO,
        });
    }
}

/// Changes a scroll offset so that it is in its range, and so that the caret shows if `caret` has its place and
/// the top of its line.
pub fn clamp_scroll(scroll: Point, text: (f32, f32), bx: (f32, f32), caret: Option<(f32, f32)>, line_height: f32) -> Point {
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
    // One more pixel of width has the place of a caret at the end of the text.
    s.x = s.x.clamp(0.0, (text.0 + 1.0 - bx.0).max(0.0));
    s.y = s.y.clamp(0.0, (text.1 - bx.1).max(0.0));
    s
}

/// Moves a display item of a control to the page position of the content box of the control.
pub(crate) fn translate(item: &DisplayItem, dx: f32, dy: f32) -> DisplayItem {
    let mut item = item.clone();
    match &mut item {
        DisplayItem::Rect { rect, .. } | DisplayItem::Border { rect, .. } | DisplayItem::Shadow { rect, .. } | DisplayItem::PushClip { rect, .. } => {
            *rect = rect.translate(dx, dy);
        }
        DisplayItem::Text { origin, .. } => *origin = Point::new(origin.x + dx, origin.y + dy),
        DisplayItem::Line { from, to, .. } => {
            *from = Point::new(from.x + dx, from.y + dy);
            *to = Point::new(to.x + dx, to.y + dy);
        }
        _ => {}
    }
    item
}
