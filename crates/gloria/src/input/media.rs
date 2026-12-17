//! The control bar of the media elements with the `controls` attribute, and the cues of the text tracks over a video.
//!
//! The page paints both into the content box of the element (`Page::paint_controls`). The bar of an `audio` element
//! fills its box. The bar of a `video` element is at the bottom, and it goes away while the video plays and the user
//! does nothing.

use super::text::push_line;
use super::BoxGeom;
use crate::dom::{self, Dom, DomTree, NodeId};
use crate::font::font_of;
use crate::geom::{Color, Point, Radii, Rect};
use crate::layout::linebreak::{plain_breaks, Tailor};
use crate::linebreak::Break;
use crate::media::{self, webvtt::Align, Element};
use crate::page::{Key, Page};
use crate::paint::{BorderStyle, DisplayItem};

/// The size of the box of `audio controls`.
pub(crate) const AUDIO_SIZE: (f32, f32) = (300.0, 54.0);
/// The height of the bar of a video.
const BAR: f32 = 40.0;
/// The width of the place for a button.
const BUTTON: f32 = 36.0;
const TEXT: f32 = 13.0;
/// The space for one character of the time. The bar has the same parts with each font.
const CHAR: f32 = 7.5;
const THUMB: f32 = 12.0;
const TRACK: f32 = 4.0;
/// The time after an action of the user for which the bar of a video that plays shows.
const SHOW_MS: f64 = 3000.0;
/// An arrow key moves the position by this number of seconds, or the volume by this part.
const KEY_SECONDS: f64 = 5.0;
const KEY_VOLUME: f64 = 0.1;
/// The largest number of lines of the cues.
const MAX_LINES: usize = 64;
/// The largest number of characters of a line of a cue that the page paints.
const MAX_LINE_CHARS: usize = 1000;
/// The page reads this number of bytes of the text of a cue: the rest does not show.
const MAX_TEXT_BYTES: usize = MAX_LINES * MAX_LINE_CHARS * 4;

/// The text of a cue that shows, with its place (WebVTT, section 3).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CueText {
    pub text: String,
    /// `None`: `auto`.
    pub line: Option<f64>,
    /// `line` is the number of a line, not a percentage.
    pub snap: bool,
    pub position: Option<f64>,
    pub size: f64,
    pub align: Align,
}

impl CueText {
    pub(crate) fn bytes(&self) -> usize {
        std::mem::size_of::<CueText>() + self.text.capacity()
    }

    /// The text that shows for the text of a cue: without the tags, and with the lines that the page can paint. A
    /// script gives each text, so the work and the copy have a limit.
    pub(crate) fn shown(text: &str) -> String {
        let mut end = text.len().min(MAX_TEXT_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let plain = crate::media::webvtt::plain_text(&text[..end]);
        let lines: Vec<String> = plain.split('\n').take(MAX_LINES).map(|l| l.chars().take(MAX_LINE_CHARS).collect()).collect();
        lines.join("\n")
    }
}

/// A part of the control bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Play,
    Time,
    Track,
    Mute,
    /// The picture of the video: a click plays or pauses it.
    Surface,
}

/// The part of a bar that the pointer pressed.
pub(crate) struct Press {
    pub node: NodeId,
    part: Part,
}

/// The places of the parts in the content box. A part without room is empty.
struct Bar {
    rect: Rect,
    play: Rect,
    time: Rect,
    track: Rect,
    mute: Rect,
}

fn bar(video: bool, width: f32, height: f32, time: &str) -> Bar {
    let h = if video { BAR.min(height) } else { height };
    let y = height - h;
    let place = |x: f32, w: f32| Rect::new(x, y, w, h);
    let pad = if video { 4.0 } else { (h / 4.0).min(12.0) };
    let play = place(pad.min(width), BUTTON.min((width - pad).max(0.0)));
    let mute = if width >= 2.0 * (BUTTON + pad) { place(width - pad - BUTTON, BUTTON) } else { place(width, 0.0) };
    let time_width = time.len() as f32 * CHAR;
    let room = (mute.x - play.right()).max(0.0);
    let time = place(play.right(), if room >= time_width { time_width } else { 0.0 });
    let rest = mute.x - time.right() - 12.0;
    let track = if rest >= 2.0 * THUMB { place(time.right() + 4.0, rest) } else { place(time.right(), 0.0) };
    Bar { rect: place(0.0, width), play, time, track, mute }
}

impl Bar {
    fn part_at(&self, x: f32, y: f32) -> Option<Part> {
        if !self.rect.contains(x, y) {
            return None;
        }
        let parts = [(self.play, Part::Play), (self.mute, Part::Mute), (self.track, Part::Track)];
        Some(parts.into_iter().find(|(r, _)| r.contains(x, y)).map_or(Part::Time, |p| p.1))
    }

    /// The part of the duration at a horizontal place.
    fn part_of(&self, x: f32) -> f64 {
        let travel = self.track.width - THUMB;
        if travel > 0.0 { f64::from((x - self.track.x - THUMB / 2.0) / travel).clamp(0.0, 1.0) } else { 0.0 }
    }
}

/// `m:ss`, or `h:mm:ss`.
fn clock(seconds: f64) -> String {
    // A file can state each number: the text stays short.
    let s = if seconds.is_finite() { seconds.clamp(0.0, 359_999.0) as u64 } else { 0 };
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

fn time_text(e: Option<&Element>) -> String {
    let (at, end) = e.map_or((0.0, f64::NAN), |e| (e.time(), e.duration));
    if end.is_nan() || end.is_infinite() { clock(at) } else { format!("{} / {}", clock(at), clock(end)) }
}

fn rounded(r: f32) -> Radii {
    Radii([(r, r); 4])
}

fn polygon(out: &mut Vec<DisplayItem>, points: &[(f32, f32)], color: Color) {
    let bounds = points.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, p| (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1)));
    out.push(DisplayItem::PushClipPolygon { points: points.iter().map(|p| Point::new(p.0, p.1)).collect(), even_odd: false });
    out.push(DisplayItem::Rect { rect: Rect::new(bounds.0, bounds.1, bounds.2 - bounds.0, bounds.3 - bounds.1), color, radii: Radii::ZERO });
    out.push(DisplayItem::PopClip);
}

/// True if the element has a control bar.
pub(crate) fn has_bar(dom: &Dom, n: NodeId) -> bool {
    media::is_media(dom, n) && dom.has_attr(n, "controls")
}

impl Page {
    /// The bar of an element with its place in the viewport.
    fn media_bar(&self, n: NodeId, geom: &BoxGeom) -> (Bar, Rect) {
        let content = geom.content();
        let time = time_text(dom::media(&self.dom, n));
        (bar(self.dom.is_html(n, "video"), content.width, content.height, &time), content)
    }

    /// True if the bar shows now. The bar of a video that plays shows for some time after an action of the user.
    fn media_bar_shows(&self, n: NodeId) -> bool {
        let Some(e) = dom::media(&self.dom, n) else { return true };
        !self.dom.is_html(n, "video") || e.paused || e.hover_until > self.c.clock_now() || self.input.media.as_ref().is_some_and(|p| p.node == n)
    }

    /// The display items of a media element, relative to its content box.
    pub(crate) fn paint_media(&self, n: NodeId, geom: &BoxGeom) -> Option<Vec<DisplayItem>> {
        let controls = has_bar(&self.dom, n);
        let e = dom::media(&self.dom, n);
        let cues = e.map_or(&[][..], |e| &e.cues);
        if !controls && cues.is_empty() {
            return None;
        }
        let style = self.dom.style(n)?;
        let mut out = Vec::new();
        let bar = (controls && self.media_bar_shows(n)).then(|| self.media_bar(n, geom).0);
        let content = geom.content();
        if !cues.is_empty() && self.dom.is_html(n, "video") {
            let bottom = bar.as_ref().map_or(content.height, |b| b.rect.y);
            self.paint_cues(&mut out, cues, n, content.width, bottom);
        }
        let Some(bar) = bar else { return Some(out) };
        let video = self.dom.is_html(n, "video");
        let light = !video && !style.inherited.dark;
        let ink = if light { Color::rgb(0x20, 0x21, 0x24) } else { Color::WHITE };
        let back = match (video, light) {
            (true, _) => Color::rgba(0, 0, 0, 0xa0),
            (_, true) => Color::rgb(0xf1, 0xf3, 0xf4),
            _ => Color::rgb(0x3b, 0x3c, 0x3e),
        };
        out.push(DisplayItem::Rect { rect: bar.rect, color: back, radii: if video { Radii::ZERO } else { rounded(bar.rect.height.min(bar.rect.width) / 2.0) } });
        let middle = bar.rect.y + bar.rect.height / 2.0;
        // A bar that is lower than its parts shows smaller ones.
        let s = (bar.rect.height / 24.0).min(1.0);
        if bar.play.width >= 12.0 {
            let x = bar.play.x + bar.play.width / 2.0;
            if e.is_none_or(|e| e.paused) {
                polygon(&mut out, &[(x - 5.0 * s, middle - 7.0 * s), (x + 7.0 * s, middle), (x - 5.0 * s, middle + 7.0 * s)], ink);
            } else {
                for left in [-5.0, 2.0] {
                    out.push(DisplayItem::Rect { rect: Rect::new(x + left * s, middle - 6.0 * s, 4.0 * s, 12.0 * s), color: ink, radii: Radii::ZERO });
                }
            }
        }
        if bar.time.width > 0.0 {
            let mut text = self.c.hosts.text.borrow_mut();
            let host = text.as_mut();
            let font = font_of(host, style);
            let m = host.metrics(font, TEXT);
            let base = middle + (m.ascent - m.descent) / 2.0;
            push_line(&mut out, host, font, TEXT, &time_text(e), Point::new(bar.time.x, base), ink);
        }
        if bar.track.width > 0.0 {
            let part = e.filter(|e| e.duration.is_finite() && e.duration > 0.0).map_or(0.0, |e| (e.time() / e.duration).clamp(0.0, 1.0)) as f32;
            let at = part * (bar.track.width - THUMB);
            let line = |width: f32| Rect::new(bar.track.x, middle - TRACK / 2.0, width, TRACK);
            out.push(DisplayItem::Rect { rect: line(bar.track.width), color: Color { a: 0x50, ..ink }, radii: rounded(TRACK / 2.0) });
            out.push(DisplayItem::Rect { rect: line(at + THUMB / 2.0), color: ink, radii: rounded(TRACK / 2.0) });
            out.push(DisplayItem::Rect { rect: Rect::new(bar.track.x + at, middle - THUMB / 2.0, THUMB, THUMB), color: ink, radii: rounded(THUMB / 2.0) });
        }
        if bar.mute.width > 0.0 {
            let x = bar.mute.x + bar.mute.width / 2.0;
            let speaker = [(-8.0, -3.0), (-4.0, -3.0), (1.0, -7.0), (1.0, 7.0), (-4.0, 3.0), (-8.0, 3.0)];
            polygon(&mut out, &speaker.map(|p| (x + p.0 * s, middle + p.1 * s)), ink);
            let mut line = |from: (f32, f32), to: (f32, f32)| {
                let p = |p: (f32, f32)| Point::new(x + p.0 * s, middle + p.1 * s);
                out.push(DisplayItem::Line { from: p(from), to: p(to), width: 1.5, color: ink, style: BorderStyle::Solid });
            };
            if e.map_or(self.dom.has_attr(n, "muted"), |e| e.muted || e.volume == 0.0) {
                line((3.0, -3.0), (9.0, 3.0));
                line((3.0, 3.0), (9.0, -3.0));
            } else {
                line((4.0, -3.0), (4.0, 3.0));
                line((7.0, -5.0), (7.0, 5.0));
            }
        }
        Some(out)
    }

    /// Paints the cues into the box from the top to `height`.
    fn paint_cues(&self, out: &mut Vec<DisplayItem>, cues: &[CueText], n: NodeId, width: f32, height: f32) {
        let Some(style) = self.dom.style(n) else { return };
        let mut text = self.c.hosts.text.borrow_mut();
        let host = text.as_mut();
        let font = font_of(host, style);
        let size = (height * 0.05).clamp(10.0, 60.0);
        let m = host.metrics(font, size);
        let row = ((m.ascent + m.descent) * 1.1).max(1.0);
        let tailor = Tailor::new(style, false);
        // The cues without a line stack from the bottom.
        let mut bottom = height;
        let mut left = MAX_LINES;
        for cue in cues {
            if left == 0 {
                break;
            }
            let region = width * (cue.size as f32 / 100.0).clamp(0.0, 1.0);
            let position = cue.position.unwrap_or(match cue.align {
                Align::Start | Align::Left => 0.0,
                Align::End | Align::Right => 100.0,
                Align::Center => 50.0,
            }) as f32
                / 100.0
                * width;
            let part = match cue.align {
                Align::Start | Align::Left => 0.0,
                Align::Center => 0.5,
                Align::End | Align::Right => 1.0,
            };
            let x = (position - part * region).clamp(0.0, (width - region).max(0.0));
            let lines = wrap(&cue.text, &tailor, region.max(size), left, &mut |t| host.measure(font, size, t));
            left -= lines.len();
            let all = lines.len() as f32 * row;
            let top = match cue.line {
                Some(v) if cue.snap && v >= 0.0 => v as f32 * row,
                Some(v) if cue.snap => height + v as f32 * row,
                Some(v) => v as f32 / 100.0 * height,
                None => {
                    bottom -= all;
                    bottom
                }
            };
            let mut y = if top.is_finite() { top.clamp(0.0, (height - all).max(0.0)) } else { 0.0 };
            for line in lines {
                let w = host.measure(font, size, &line);
                let at = x + part * (region - w);
                out.push(DisplayItem::Rect { rect: Rect::new(at - 4.0, y, w + 8.0, row), color: Color::rgba(0, 0, 0, 0xcc), radii: Radii::ZERO });
                push_line(out, host, font, size, &line, Point::new(at, y + (row - m.ascent - m.descent) / 2.0 + m.ascent), Color::WHITE);
                y += row;
            }
        }
    }

    /// The part of a media element at a place of the viewport.
    fn media_part(&self, n: NodeId, x: f32, y: f32) -> Option<Part> {
        if !has_bar(&self.dom, n) {
            return None;
        }
        let (bar, content) = self.media_bar(n, &self.box_of(n)?);
        if self.media_bar_shows(n) {
            if let Some(part) = bar.part_at(x - content.x, y - content.y) {
                return Some(part);
            }
        }
        self.dom.is_html(n, "video").then_some(Part::Surface)
    }

    /// The bar of a video shows for some time.
    fn show_media_bar(&mut self, n: NodeId) {
        let until = self.c.clock_now() + SHOW_MS;
        media::state(&mut self.dom, n).hover_until = until;
        media::activate(&mut self.dom, n);
        self.c.canvas_epoch += 1;
    }

    /// The default action of a pointer move over an element. The move of a tap does not show the bar: its press does.
    pub(crate) fn media_hover(&mut self, to: Option<NodeId>) {
        if self.touch.tap.is_some() {
            return;
        }
        if let Some(n) = to.filter(|n| has_bar(&self.dom, *n) && self.dom.is_html(*n, "video")) {
            self.show_media_bar(n);
        }
    }

    /// The default action of a pointer press. False: the element has no bar. The release on a button does its action
    /// (`media_click`), and a press on the time line moves the position.
    pub(crate) fn media_pointer_down(&mut self, n: NodeId, x: f32, y: f32) -> bool {
        let Some(part) = self.media_part(n, x, y) else { return false };
        // A tap on the picture of a video that plays shows the bar.
        let hidden = self.touch.tap.is_some() && !self.media_bar_shows(n);
        self.show_media_bar(n);
        self.input.media = (!hidden).then_some(Press { node: n, part });
        if part == Part::Track {
            self.media_pointer_move(x);
        }
        true
    }

    /// A finger starts to move along the time line.
    pub(crate) fn media_finger_drag(&mut self, n: NodeId, from: Point, x: f32) -> bool {
        if self.media_part(n, from.x, from.y) != Some(Part::Track) {
            return false;
        }
        self.input.media = Some(Press { node: n, part: Part::Track });
        self.media_pointer_move(x);
        true
    }

    /// The pointer drags the thumb of the time line.
    pub(crate) fn media_pointer_move(&mut self, x: f32) {
        let Some(n) = self.input.media.as_ref().filter(|p| p.part == Part::Track).map(|p| p.node) else { return };
        let Some(geom) = self.box_of(n).filter(|_| has_bar(&self.dom, n) && self.dom.is_connected(n)) else {
            self.input.media = None;
            return;
        };
        let (bar, content) = self.media_bar(n, &geom);
        let part = bar.part_of(x - content.x);
        let duration = media::state(&mut self.dom, n).duration;
        if duration.is_finite() {
            self.media_seek(n, part * duration);
        }
    }

    /// The drag of the thumb is at its end. A press on a button waits for the click.
    pub(crate) fn media_release(&mut self) {
        if self.input.media.as_ref().is_some_and(|p| p.part == Part::Track) {
            self.input.media = None;
        }
    }

    /// The activation behavior of a media element: the action of the button that the pointer pressed. False: the pointer
    /// pressed no part of a bar.
    pub(crate) fn media_click(&mut self, n: NodeId) -> bool {
        let part = self.input.media.take().filter(|p| p.node == n).map(|p| p.part);
        if !has_bar(&self.dom, n) {
            return false;
        }
        match part {
            Some(Part::Play | Part::Surface) => self.media_toggle(n),
            Some(Part::Mute) => self.media_mute(n),
            _ => {}
        }
        // The bar is a part of the element: a link around it does not work for a click on it.
        true
    }

    fn media_toggle(&mut self, n: NodeId) {
        let (dom, core) = (&mut self.dom, &mut *self.c);
        media::flush(dom, core);
        if media::state(dom, n).paused { media::start_play(dom, core, n) } else { media::pause(dom, core, n) }
        self.show_media_bar(n);
    }

    fn media_mute(&mut self, n: NodeId) {
        let (dom, core) = (&mut self.dom, &mut *self.c);
        let e = media::state(dom, n);
        let silent = e.muted || e.volume == 0.0;
        if silent && e.volume == 0.0 {
            media::set_volume(dom, core, n, 1.0);
        }
        media::set_muted(dom, core, n, !silent);
        self.show_media_bar(n);
    }

    fn media_seek(&mut self, n: NodeId, to: f64) {
        let (dom, core) = (&mut self.dom, &mut *self.c);
        media::flush(dom, core);
        if media::state(dom, n).ready > 0 {
            media::seek(dom, core, n, to);
        }
        self.show_media_bar(n);
    }

    /// The default action of a key for a media element with a bar.
    pub(crate) fn media_key(&mut self, n: NodeId, key: &Key) -> bool {
        if !has_bar(&self.dom, n) {
            return false;
        }
        let e = media::state(&mut self.dom, n);
        let (at, end, volume) = (e.time(), e.duration, e.volume);
        match key {
            Key::Space | Key::Enter => self.media_toggle(n),
            Key::ArrowLeft => self.media_seek(n, at - KEY_SECONDS),
            Key::ArrowRight => self.media_seek(n, at + KEY_SECONDS),
            Key::Home => self.media_seek(n, 0.0),
            Key::End if end.is_finite() => self.media_seek(n, end),
            Key::ArrowUp | Key::ArrowDown => {
                let step = if *key == Key::ArrowUp { KEY_VOLUME } else { -KEY_VOLUME };
                // The sum has no small error: 0.7 and not 0.7000000000000001.
                let volume = ((volume + step) * 100.0).round() / 100.0;
                media::set_volume(&mut self.dom, &mut self.c, n, volume.clamp(0.0, 1.0));
                self.show_media_bar(n);
            }
            Key::Character('m' | 'M') => self.media_mute(n),
            _ => return false,
        }
        true
    }
}

/// Breaks the text of a cue into lines that are not wider than `width`.
fn wrap(text: &str, tailor: &Tailor, width: f32, limit: usize, measure: &mut dyn FnMut(&str) -> f32) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.split('\n').take(limit) {
        let line: String = line.chars().take(MAX_LINE_CHARS).collect();
        let breaks = plain_breaks(&line, tailor);
        // `run` is the width of the text from `start` to `last`: each piece is measured one time, so the work is linear.
        let (mut start, mut last, mut run) = (0, 0, 0.0);
        for ((i, _), b) in line.char_indices().zip(breaks).chain([((line.len(), ' '), Break::Allowed)]) {
            if b == Break::No || i == 0 {
                continue;
            }
            let piece = &line[last..i];
            if last > start && run + measure(piece.trim_ascii_end()) > width {
                out.push(line[start..last].trim_ascii_end().to_string());
                start = last;
                run = 0.0;
            }
            run += measure(piece);
            last = i;
        }
        if start < line.len() {
            out.push(line[start..].trim_ascii_end().to_string());
        }
        if out.len() >= limit {
            out.truncate(limit);
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::ComputedStyle;

    #[test]
    fn the_parts_of_a_bar_fit_into_each_box() {
        for (w, h) in [(300.0, 54.0), (200.0, 54.0), (30.0, 20.0), (0.0, 0.0), (5000.0, 3.0)] {
            for video in [true, false] {
                let b = bar(video, w, h, "0:00 / 1:00");
                for r in [b.play, b.time, b.track, b.mute] {
                    assert!(r.x >= 0.0 && r.right() <= w + 0.01 && r.width >= 0.0, "{w}x{h} {r:?}");
                }
            }
        }
        let b = bar(false, 300.0, 54.0, "0:00 / 1:00");
        assert_eq!(b.part_at(b.track.x + 1.0, 20.0), Some(Part::Track));
        assert_eq!((b.part_of(0.0), b.part_of(300.0)), (0.0, 1.0));
    }

    #[test]
    fn a_time_is_short_text() {
        assert_eq!([0.0, 61.9, 3600.0, -5.0, f64::NAN, 1e300].map(clock), ["0:00", "1:01", "1:00:00", "0:00", "0:00", "99:59:59"]);
    }

    #[test]
    fn a_cue_breaks_at_spaces() {
        let tailor = Tailor::new(&ComputedStyle::initial(), false);
        let lines = wrap("one two three\nfour", &tailor, 8.0, 64, &mut |t| t.len() as f32);
        assert_eq!(lines, ["one two", "three", "four"]);
        assert_eq!(wrap("a\nb\nc", &tailor, 8.0, 2, &mut |t| t.len() as f32).len(), 2);
    }
}
