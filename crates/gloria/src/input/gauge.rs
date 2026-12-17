//! The bars of `progress` and `meter` (HTML Standard, sections 4.10.13 and 4.10.14).
//!
//! The style sheet of the engine gives the box its size. The page makes the track and the value part in the
//! content box (`Page::paint_controls`), so the author CSS of the box applies.

use super::slider::bar;
use super::BoxGeom;
use crate::dom::{DomTree, NodeId};
use crate::geom::{Color, Radii, Rect};
use crate::microsyntax::parse_float;
use crate::page::Page;
use crate::paint::DisplayItem;
use crate::style::{BgImage, ComputedStyle, Direction};
use crate::theme::{self, Theme};
use crate::writing::Mode;

/// The colors of the three kinds of regions of a `meter`: good, fair, and poor. The second list is for the dark look.
const REGIONS: [[Color; 3]; 2] = [
    [Color::rgb(0x10, 0x7c, 0x10), Color::rgb(0xff, 0xb9, 0x00), Color::rgb(0xd8, 0x3b, 0x01)],
    [Color::rgb(0x74, 0xb3, 0x74), Color::rgb(0xf2, 0xc8, 0x12), Color::rgb(0xe9, 0x8f, 0x6d)],
];

/// What a gauge shows: the part of the range from 0 to 1, or `None` for a progress bar without a value.
struct Gauge {
    part: Option<f32>,
    color: Color,
}

impl Page {
    fn gauge(&self, n: NodeId, style: &ComputedStyle, theme: &Theme) -> Gauge {
        let number = |name: &str| self.dom.attr(n, name).and_then(parse_float);
        if self.dom.is_html(n, "progress") {
            let max = number("max").filter(|m| *m > 0.0).unwrap_or(1.0);
            let part = self.dom.has_attr(n, "value").then(|| (number("value").unwrap_or(0.0) / max).clamp(0.0, 1.0) as f32);
            return Gauge { part, color: theme.accent() };
        }
        let min = number("min").unwrap_or(0.0);
        let max = number("max").unwrap_or(1.0).max(min);
        let value = number("value").unwrap_or(0.0).clamp(min, max);
        let low = number("low").unwrap_or(min).clamp(min, max);
        let high = number("high").unwrap_or(max).clamp(low, max);
        let optimum = number("optimum").unwrap_or(min / 2.0 + max / 2.0).clamp(min, max);
        // The region with the optimum is good, the next region is fair, and the region after that is poor.
        let [good, fair, poor] = REGIONS[usize::from(style.inherited.dark)];
        let color = if optimum < low {
            if value <= low { good } else if value <= high { fair } else { poor }
        } else if optimum > high {
            if value >= high { good } else if value >= low { fair } else { poor }
        } else if (low..=high).contains(&value) {
            good
        } else {
            fair
        };
        let part = if max > min { ((value - min) / (max - min)).clamp(0.0, 1.0) as f32 } else { 0.0 };
        Gauge { part: Some(part), color }
    }

    /// The display items of a `progress` or a `meter`, relative to its content box: the track and the value part.
    /// The bar goes along the inline axis of the element, from the start side.
    pub(super) fn paint_gauge(&self, n: NodeId, geom: &BoxGeom) -> Vec<DisplayItem> {
        let content = geom.content();
        let Some(style) = self.dom.style(n).filter(|_| !content.is_empty()) else { return Vec::new() };
        let theme = Theme::of(&self.dom, n, style).on_accent();
        let gauge = self.gauge(n, style, &theme);
        let full = Rect::new(0.0, 0.0, content.width, content.height);
        let mode = Mode::of(style.writing_mode);
        let vertical = mode.is_vertical();
        // The lines of `sideways-lr` go up.
        let rtl = (style.direction == Direction::Rtl) != (mode == Mode::Slr);
        // The part of `rect` from `from` to `to` along the bar.
        let cut = |rect: Rect, from: f32, to: f32| {
            let (from, to) = if rtl { (1.0 - to, 1.0 - from) } else { (from, to) };
            if vertical {
                Rect::new(rect.x, rect.y + from * rect.height, rect.width, (to - from) * rect.height)
            } else {
                Rect::new(rect.x + from * rect.width, rect.y, (to - from) * rect.width, rect.height)
            }
        };
        // Without the look of the engine, the bar is flat: it fills the content box, and the background of the box
        // is the track.
        let flat = !theme::has_look(style);
        let own_track = flat && (style.background_color.resolve(style.color).a > 0 || style.background_image.0.iter().any(|i| *i != BgImage::None));
        let theme = Theme::of(&self.dom, n, style).on_accent();
        // Without a value: a part in the middle. It does not move.
        let (from, to) = gauge.part.map_or((0.4, 0.6), |part| (0.0, part));
        if flat {
            let mut items = Vec::new();
            if !own_track {
                items.push(DisplayItem::Rect { rect: full, color: theme.track().0, radii: Radii::ZERO });
            }
            if to > 0.0 {
                items.push(DisplayItem::Rect { rect: cut(full, from, to), color: gauge.color, radii: Radii::ZERO });
            }
            return items;
        }
        // The bar has one half of the thickness of the box.
        let track = if vertical {
            Rect::new(full.width / 4.0, 0.0, full.width / 2.0, full.height)
        } else {
            Rect::new(0.0, full.height / 4.0, full.width, full.height / 2.0)
        };
        let zoom = style.used_zoom();
        let (fill, line) = theme.track();
        // The value part of a meter is inside of the line. The line of a progress bar is on it.
        let (line, inside) = if self.dom.is_html(n, "meter") { (theme.meter_line(), zoom) } else { (line, 0.0) };
        let value = (gauge.part.is_some() && to > 0.0).then(|| (cut(track, from, to), gauge.color, inside));
        let mut items = bar(track, (fill, line), zoom, value);
        if gauge.part.is_none() {
            let r = track.width.min(track.height) / 2.0;
            items.push(DisplayItem::Rect { rect: cut(track, from, to), color: gauge.color, radii: Radii([(r, r); 4]) });
        }
        items
    }
}
