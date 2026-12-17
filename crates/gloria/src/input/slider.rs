//! The slider of `input type=range` and the color well of `input type=color`: their display items, and the
//! pointer and the keys of the slider (HTML Standard, sections 4.10.5.1.14 and 4.10.5.1.15).
//!
//! The box of a slider has no children. The page makes a track and a thumb in its content box
//! (`Page::paint_controls`), so the author CSS of the box (the size, the margin, the border) applies.

use super::BoxGeom;
use crate::dom::{DomTree, NodeId};
use crate::forms::{self, number};
use crate::geom::{Color, Edges, Radii, Rect};
use crate::page::{DomEvent, Key, Page};
use crate::paint::{BorderStyle, DisplayItem};
use crate::style::{Appearance, Direction};
use crate::theme::Theme;

/// The slider that the pointer drags.
pub(crate) struct SliderDrag {
    pub node: NodeId,
    /// The value at the press. The release fires a `change` event if the value is different.
    pub start: String,
}

/// The line of the swatch of a color well.
const EDGE: Color = Color::rgb(0x77, 0x77, 0x77);
/// The largest diameter of the thumb.
const THUMB: f32 = 16.0;
const TRACK: f32 = 8.0;

/// The display items of a bar with round ends: its background, its value part, and its line. `value` has the rectangle
/// and the color of the value part, and the distance from the edge of the bar to the place where that part can start.
pub(super) fn bar(track: Rect, (fill, line): (Color, Color), zoom: f32, value: Option<(Rect, Color, f32)>) -> Vec<DisplayItem> {
    let r = track.width.min(track.height) / 2.0;
    let radii = Radii([(r, r); 4]);
    let mut items = vec![DisplayItem::Rect { rect: track, color: fill, radii }];
    if let Some((rect, color, inside)) = value {
        let edges = Edges::new(inside, inside, inside, inside);
        items.push(DisplayItem::PushClip { rect: track.inset(&edges), radii: radii.shrink(&edges) });
        items.push(DisplayItem::Rect { rect, color, radii: Radii::ZERO });
        items.push(DisplayItem::PopClip);
    }
    let w = zoom;
    items.push(DisplayItem::Border { rect: track, widths: Edges::new(w, w, w, w), colors: [line; 4], styles: [BorderStyle::Solid; 4], radii });
    items
}

/// The minimum and the maximum of a slider. A maximum that is less than the minimum is the minimum.
fn span(limits: &number::Limits) -> (f64, f64) {
    let min = limits.min.unwrap_or(0.0);
    (min, limits.max.unwrap_or(100.0).max(min))
}

impl Page {
    pub(crate) fn is_slider(&self, n: NodeId) -> bool {
        self.dom.is_html(n, "input") && forms::input_type(&self.dom, n) == "range"
    }

    /// The part of the range at which the value of a slider is: 0 at the minimum and 1 at the maximum.
    fn slider_part(&self, n: NodeId) -> f32 {
        let (min, max) = span(&number::limits(&self.dom, n, "range"));
        let v = number::to_number("range", &forms::value(&self.dom, n)).unwrap_or(min);
        if max > min { ((v - min) / (max - min)).clamp(0.0, 1.0) as f32 } else { 0.0 }
    }

    /// True if the slider goes from right to left: its `direction` is `rtl`.
    fn slider_rtl(&self, n: NodeId) -> bool {
        self.dom.style(n).is_some_and(|s| s.direction == Direction::Rtl)
    }

    /// The diameter of the thumb of a slider with this content box.
    fn thumb(&self, n: NodeId, content: &Rect) -> f32 {
        let zoom = self.dom.style(n).map_or(1.0, |s| s.used_zoom());
        (THUMB * zoom).min(content.height).min(content.width)
    }

    /// The display items of a slider, relative to its content box: the track, its part below the value, and
    /// the thumb.
    fn paint_slider(&self, n: NodeId, geom: &BoxGeom) -> Vec<DisplayItem> {
        let Some(style) = self.dom.style(n) else { return Vec::new() };
        let content = geom.content();
        let d = self.thumb(n, &content);
        // In a box from right to left, the smallest value is at the right end.
        let rtl = self.slider_rtl(n);
        let part = self.slider_part(n);
        let x = if rtl { 1.0 - part } else { part } * (content.width - d);
        let theme = Theme::of(&self.dom, n, style).on_accent();
        let color = theme.accent();
        // Chrome paints the thumb and the track one half of a pixel smaller at each side.
        let zoom = style.used_zoom();
        let edge = 0.5 * zoom;
        let inner = Edges::new(edge, edge, edge, edge);
        let r = (d / 2.0 - edge).max(0.0);
        let thumb = DisplayItem::Rect { rect: Rect::new(x, (content.height - d) / 2.0, d, d).inset(&inner), color, radii: Radii([(r, r); 4]) };
        // `appearance: none` removes the track. The thumb has its own look, so it stays.
        if style.appearance == Appearance::None {
            return vec![thumb];
        }
        let height = (TRACK * zoom).min(content.height);
        let track = Rect::new(edge, (content.height - height) / 2.0, (content.width - 2.0 * edge).max(0.0), height);
        let middle = x + d / 2.0;
        let value = if rtl { Rect { x: middle, width: (track.right() - middle).max(0.0), ..track } } else { Rect { width: (middle - track.x).max(0.0), ..track } };
        let mut items = bar(track, theme.track(), zoom, Some((value, color, 0.0)));
        items.push(thumb);
        items
    }

    /// The display items of a color well, relative to its content box: a swatch with the color of the value.
    fn paint_color_well(&self, n: NodeId, geom: &BoxGeom) -> Vec<DisplayItem> {
        let content = geom.content();
        let zoom = self.dom.style(n).map_or(1.0, |s| s.used_zoom());
        let rect = Rect::new(0.0, 0.0, content.width, content.height).inset(&Edges::new(4.0 * zoom, 2.0 * zoom, 4.0 * zoom, 2.0 * zoom));
        if rect.is_empty() {
            return Vec::new();
        }
        let value = forms::value(&self.dom, n);
        let part = |at: usize| u8::from_str_radix(value.get(at..at + 2).unwrap_or("00"), 16).unwrap_or(0);
        let color = Color { r: part(1), g: part(3), b: part(5), a: 0xff };
        vec![
            DisplayItem::Rect { rect, color, radii: Radii::ZERO },
            DisplayItem::Border { rect, widths: Edges::new(zoom, zoom, zoom, zoom), colors: [EDGE; 4], styles: [BorderStyle::Solid; 4], radii: Radii::ZERO },
        ]
    }

    /// Adds the display items of the sliders, the color wells, the gauges, and the media elements in `controls`.
    pub(crate) fn paint_other_controls(&self, controls: &[NodeId], boxes: &std::collections::HashMap<NodeId, BoxGeom>, out: &mut std::collections::HashMap<NodeId, Vec<DisplayItem>>) {
        for n in controls {
            let Some(geom) = boxes.get(n) else { continue };
            if self.dom.is_html(*n, "progress") || self.dom.is_html(*n, "meter") {
                out.insert(*n, self.paint_gauge(*n, geom));
                continue;
            }
            if crate::media::is_media(&self.dom, *n) {
                out.extend(self.paint_media(*n, geom).map(|items| (*n, items)));
                continue;
            }
            if !self.dom.is_html(*n, "input") {
                continue;
            }
            match forms::input_type(&self.dom, *n).as_str() {
                "range" => out.insert(*n, self.paint_slider(*n, geom)),
                "color" => out.insert(*n, self.paint_color_well(*n, geom)),
                _ => continue,
            };
        }
    }

    /// Gives a slider a number as its value. The value sanitization algorithm puts the number into the range and
    /// on a step. Returns true if the value changed.
    fn set_slider(&mut self, n: NodeId, v: f64) -> bool {
        let before = forms::value(&self.dom, n);
        let text = forms::sanitize(&self.dom, n, &number::to_text("range", v).unwrap_or_default());
        if text == before {
            return false;
        }
        self.dom.set_control_value(n, &text);
        self.c.paint_dirty = true;
        true
    }

    /// Puts the thumb of a slider below the pointer. An `input` event fires if the value changed.
    fn slider_to(&mut self, n: NodeId, x: f32) {
        let Some(geom) = self.box_of(n) else { return };
        let content = geom.content();
        let d = self.thumb(n, &content);
        let travel = content.width - d;
        let part = if travel > 0.0 { ((x - content.x - d / 2.0) / travel).clamp(0.0, 1.0) } else { 0.0 };
        let part = if self.slider_rtl(n) { 1.0 - part } else { part };
        let (min, max) = span(&number::limits(&self.dom, n, "range"));
        if self.set_slider(n, min + f64::from(part) * (max - min)) {
            self.dispatch_event(n, DomEvent::new("input", true, false));
        }
    }

    /// The default action of a pointer press on a slider: the thumb goes to the pointer, and a drag starts.
    /// Returns false if the element is not a slider that the user can change.
    pub(crate) fn slider_pointer_down(&mut self, n: NodeId, x: f32) -> bool {
        if !self.is_slider(n) || forms::is_disabled(&self.dom, n) {
            return false;
        }
        self.input.slider = Some(SliderDrag { node: n, start: forms::value(&self.dom, n) });
        self.slider_to(n, x);
        true
    }

    /// The default action of a pointer move while the pointer drags a slider, or the time line of a media element.
    pub(crate) fn slider_pointer_move(&mut self, x: f32) {
        self.media_pointer_move(x);
        let Some(n) = self.input.slider.as_ref().map(|s| s.node) else { return };
        if !self.dom.is_connected(n) || !self.is_slider(n) || forms::is_disabled(&self.dom, n) {
            self.input.slider = None;
            return;
        }
        self.slider_to(n, x);
    }

    /// The end of a drag of a slider: a `change` event fires if the value is not the value at the press.
    pub(crate) fn slider_release(&mut self) {
        self.media_release();
        let Some(drag) = self.input.slider.take() else { return };
        if self.dom.is_connected(drag.node) && self.is_slider(drag.node) && forms::value(&self.dom, drag.node) != drag.start {
            self.dom.set_state(drag.node, crate::dom::ElementState::USER_VALIDITY, true);
            self.dispatch_event(drag.node, DomEvent::new("change", true, false));
        }
    }

    /// The default action of a key for a slider. Returns true if the slider used the key.
    pub(crate) fn slider_key(&mut self, n: NodeId, key: &Key) -> bool {
        if !self.is_slider(n) {
            return false;
        }
        let limits = number::limits(&self.dom, n, "range");
        let (min, max) = span(&limits);
        // A slider without a step moves by one hundredth of its range.
        let step = limits.step.unwrap_or((max - min) / 100.0);
        let page = step.max((max - min) / 10.0);
        let v = number::to_number("range", &forms::value(&self.dom, n)).unwrap_or(min);
        // The arrow that points to the end of the track with the largest value makes the value larger.
        let rtl = self.slider_rtl(n);
        let to = match key {
            Key::ArrowUp => v + step,
            Key::ArrowDown => v - step,
            Key::ArrowRight | Key::ArrowLeft => v + if (*key == Key::ArrowRight) != rtl { step } else { -step },
            Key::PageUp => v + page,
            Key::PageDown => v - page,
            Key::Home => min,
            Key::End => max,
            _ => return false,
        };
        // Without a step, the sum has 12 significant digits: 0.52 - 0.1 is 0.42.
        let to = if limits.step.is_none() { format!("{to:.11e}").parse().unwrap_or(to) } else { to };
        if self.set_slider(n, to.clamp(min, max)) {
            self.fire_input_change(n);
        }
        true
    }
}
