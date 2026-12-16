//! The bars of `progress` and `meter` (HTML Standard, sections 4.10.13 and 4.10.14), and the properties
//! `accent-color` and `appearance` for the controls that the page paints.
//!
//! The style sheet of the engine gives the box its size. The page makes the track and the value part in the
//! content box (`Page::paint_controls`), so the author CSS of the box applies.

use super::slider::{track_color, ACCENT};
use super::BoxGeom;
use crate::css::values::CssColor;
use crate::dom::{DomTree, NodeId};
use crate::geom::{Color, Point, Radii, Rect};
use crate::microsyntax::parse_float;
use crate::page::Page;
use crate::paint::{DisplayItem, Gradient, GradientShape};
use crate::style::{Appearance, BgImage, ComputedStyle, Direction};
use crate::writing::Mode;

/// The colors of the three kinds of regions of a `meter`.
const GOOD: Color = Color::rgb(0x10, 0x7c, 0x10);
const FAIR: Color = Color::rgb(0xff, 0xb9, 0x00);
const POOR: Color = Color::rgb(0xd8, 0x3b, 0x01);

/// The relative luminance of a color (WCAG 2).
fn luminance(c: Color) -> f32 {
    let part = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b)
}

/// The used value of `accent-color`.
fn accent(style: &ComputedStyle) -> Color {
    style.inherited.accent_color.as_ref().map_or(ACCENT, |c| c.resolve(style.color))
}

/// The style for the box of a checked checkbox or radio button, if it is not the style that the cascade gave.
///
/// The style sheet of the engine gives a checked box the default accent color. `accent-color` replaces it. With
/// `appearance: none`, the box has the look of a box that is not checked. The colors of the author stay.
pub(crate) fn checked_look(style: &ComputedStyle) -> Option<ComputedStyle> {
    let (fill, edge) = match style.appearance {
        // The colors of the style sheet of the engine for a box that is not checked.
        Appearance::None if style.inherited.dark => (Color::rgb(0x3b, 0x3b, 0x3b), Color::rgb(0x85, 0x85, 0x85)),
        Appearance::None => (Color::WHITE, Color::rgb(0x76, 0x76, 0x76)),
        _ => (accent(style), accent(style)),
    };
    let own = CssColor::Rgba(ACCENT);
    if edge == ACCENT {
        return None;
    }
    let mut look = style.clone();
    let borders = [&mut look.border_top_color, &mut look.border_right_color, &mut look.border_bottom_color, &mut look.border_left_color];
    let mut changed = false;
    for (color, to) in borders.into_iter().map(|c| (c, edge)).chain([(&mut look.background_color, fill)]) {
        if *color == own {
            *color = CssColor::Rgba(to);
            changed = true;
        }
    }
    changed.then_some(look)
}

/// The color of the mark of a checked box: white, or black if white has a contrast below 3 on the accent color.
pub(crate) fn mark_color(style: &ComputedStyle) -> Color {
    if 1.05 / (luminance(accent(style)) + 0.05) < 3.0 { Color::BLACK } else { Color::WHITE }
}

/// What a gauge shows: the part of the range from 0 to 1, or `None` for a progress bar without a value.
struct Gauge {
    part: Option<f32>,
    color: Color,
}

impl Page {
    /// The used accent color of an element.
    pub(super) fn accent(&self, n: NodeId) -> Color {
        self.dom.style(n).map_or(ACCENT, |s| accent(s))
    }

    fn gauge(&self, n: NodeId) -> Gauge {
        let number = |name: &str| self.dom.attr(n, name).and_then(parse_float);
        if self.dom.is_html(n, "progress") {
            let max = number("max").filter(|m| *m > 0.0).unwrap_or(1.0);
            let part = self.dom.has_attr(n, "value").then(|| (number("value").unwrap_or(0.0) / max).clamp(0.0, 1.0) as f32);
            return Gauge { part, color: self.accent(n) };
        }
        let min = number("min").unwrap_or(0.0);
        let max = number("max").unwrap_or(1.0).max(min);
        let value = number("value").unwrap_or(0.0).clamp(min, max);
        let low = number("low").unwrap_or(min).clamp(min, max);
        let high = number("high").unwrap_or(max).clamp(low, max);
        let optimum = number("optimum").unwrap_or(min / 2.0 + max / 2.0).clamp(min, max);
        // The region with the optimum is good, the next region is fair, and the region after that is poor.
        let color = if optimum < low {
            if value <= low { GOOD } else if value <= high { FAIR } else { POOR }
        } else if optimum > high {
            if value >= high { GOOD } else if value >= low { FAIR } else { POOR }
        } else if (low..=high).contains(&value) {
            GOOD
        } else {
            FAIR
        };
        let part = if max > min { ((value - min) / (max - min)).clamp(0.0, 1.0) as f32 } else { 0.0 };
        Gauge { part: Some(part), color }
    }

    /// The display items of a `progress` or a `meter`, relative to its content box: the track and the value part.
    /// The bar goes along the inline axis of the element, from the start side.
    pub(super) fn paint_gauge(&self, n: NodeId, geom: &BoxGeom) -> Vec<DisplayItem> {
        let content = geom.content();
        let Some(style) = self.dom.style(n).filter(|_| !content.is_empty()) else { return Vec::new() };
        let gauge = self.gauge(n);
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
        // With `appearance: none`, the bar is flat: it fills the content box, and the background of the box is
        // the track.
        let flat = style.appearance == Appearance::None;
        let own_track = flat && (style.background_color.resolve(style.color).a > 0 || style.background_image.0.iter().any(|i| *i != BgImage::None));
        let (bar, radii) = if flat {
            (full, Radii::ZERO)
        } else {
            // The bar has one half of the thickness of the box.
            let bar = if vertical {
                Rect::new(full.width / 4.0, 0.0, full.width / 2.0, full.height)
            } else {
                Rect::new(0.0, full.height / 4.0, full.width, full.height / 2.0)
            };
            let r = bar.width.min(bar.height) / 2.0;
            (bar, Radii([(r, r); 4]))
        };
        let mut items = Vec::new();
        if !own_track {
            items.push(DisplayItem::Rect { rect: bar, color: track_color(style), radii });
        }
        match gauge.part {
            Some(part) if part > 0.0 => items.push(DisplayItem::Rect { rect: cut(bar, 0.0, part), color: gauge.color, radii }),
            Some(_) => {}
            // Without a value: a part in the middle whose color goes away to the two ends. It does not move.
            None => {
                let end = if vertical { Point::new(bar.x, bar.bottom()) } else { Point::new(bar.right(), bar.y) };
                let clear = Color { a: 0, ..gauge.color };
                let gradient = Gradient {
                    shape: GradientShape::Linear { start: Point::new(bar.x, bar.y), end },
                    stops: vec![(0.1, clear), (0.4, gauge.color), (0.6, gauge.color), (0.9, clear)],
                    repeating: false,
                };
                items.push(DisplayItem::Gradient { rect: bar, radii, gradient });
            }
        }
        items
    }
}
