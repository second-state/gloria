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
use crate::style::{Appearance, ComputedStyle, Direction};

/// The slider that the pointer drags.
pub(crate) struct SliderDrag {
    pub node: NodeId,
    /// The value at the press. The release fires a `change` event if the value is different.
    pub start: String,
}

/// The largest diameter of the thumb.
const THUMB: f32 = 16.0;
const TRACK: f32 = 4.0;
pub(crate) const ACCENT: Color = Color { r: 0x00, g: 0x75, b: 0xff, a: 0xff };
const OFF: Color = Color { r: 0xb0, g: 0xb0, b: 0xb0, a: 0xff };
const EDGE: Color = Color { r: 0x76, g: 0x76, b: 0x76, a: 0xff };

/// The color of the track of a slider and of a gauge.
pub(crate) fn track_color(style: &ComputedStyle) -> Color {
    if style.inherited.dark { Color::rgb(0x4f, 0x4f, 0x4f) } else { Color::rgb(0xdd, 0xdd, 0xdd) }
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

    /// The display items of a slider, relative to its content box: the track, its part below the value, and
    /// the thumb.
    fn paint_slider(&self, n: NodeId, geom: &BoxGeom) -> Vec<DisplayItem> {
        let content = geom.content();
        let d = THUMB.min(content.height).min(content.width);
        // In a box from right to left, the smallest value is at the right end.
        let rtl = self.slider_rtl(n);
        let part = self.slider_part(n);
        let x = if rtl { 1.0 - part } else { part } * (content.width - d);
        let top = (content.height - TRACK.min(content.height)) / 2.0;
        let track = Rect::new(0.0, top, content.width, TRACK.min(content.height));
        let round = |r: f32| Radii([(r, r); 4]);
        let color = if forms::is_disabled(&self.dom, n) { OFF } else { self.accent(n) };
        let mut items = vec![
            DisplayItem::Rect { rect: track, color: self.dom.style(n).map_or(Color::TRANSPARENT, |s| track_color(s)), radii: round(TRACK / 2.0) },
            if rtl {
                DisplayItem::Rect { rect: Rect::new(x + d / 2.0, top, content.width - x - d / 2.0, track.height), color, radii: round(TRACK / 2.0) }
            } else {
                DisplayItem::Rect { rect: Rect::new(0.0, top, x + d / 2.0, track.height), color, radii: round(TRACK / 2.0) }
            },
            DisplayItem::Rect { rect: Rect::new(x, (content.height - d) / 2.0, d, d), color, radii: round(d / 2.0) },
        ];
        // `appearance: none` removes the track. The thumb has its own look, so it stays.
        if self.dom.style(n).is_some_and(|s| s.appearance == Appearance::None) {
            items.drain(..2);
        }
        items
    }

    /// The display items of a color well, relative to its content box: a swatch with the color of the value.
    fn paint_color_well(&self, n: NodeId, geom: &BoxGeom) -> Vec<DisplayItem> {
        let content = geom.content();
        let rect = Rect::new(0.0, 0.0, content.width, content.height);
        let value = forms::value(&self.dom, n);
        let part = |at: usize| u8::from_str_radix(value.get(at..at + 2).unwrap_or("00"), 16).unwrap_or(0);
        let color = Color { r: part(1), g: part(3), b: part(5), a: 0xff };
        vec![
            DisplayItem::Rect { rect, color, radii: Radii::ZERO },
            DisplayItem::Border { rect, widths: Edges::new(1.0, 1.0, 1.0, 1.0), colors: [EDGE; 4], styles: [BorderStyle::Solid; 4], radii: Radii::ZERO },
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
        let d = THUMB.min(content.height).min(content.width);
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
