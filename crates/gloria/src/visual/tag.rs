//! `<meta name=viewport>`: the parser and the size of the layout viewport (docs/browser-design.md, section 7, "The
//! viewport tag"). The rules are the ones of Chrome on Android, which follow CSS Device Adaptation 1.

use crate::dom::{Dom, DomTree, NodeId};
use crate::geom::Size;

/// The scales that a page permits without a tag, as in Chrome on Android.
const MIN_SCALE: f32 = 0.25;
pub(super) const MAX_SCALE: f32 = 5.0;

/// The width of the layout viewport of a page without a tag, if the host asks for it (`Page::set_wide_fallback`).
pub(super) const WIDE: f32 = 980.0;

/// What the on-screen keyboard makes smaller (`interactive-widget`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Widget {
    #[default]
    ResizesVisual,
    ResizesContent,
    OverlaysContent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Width {
    Device,
    DeviceHeight,
    Px(f32),
}

/// The content of a tag. `None` is `auto`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Tag {
    width: Option<Width>,
    pub initial: Option<f32>,
    min: Option<f32>,
    max: Option<f32>,
    locked: bool,
    pub widget: Widget,
}

/// The layout viewport and the scales that a tag gives for a screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Fit {
    pub layout: Size,
    pub initial: f32,
    pub min: f32,
    pub max: f32,
}

/// The last viewport tag of the document. The tag of a shadow tree does nothing.
pub(crate) fn find(dom: &Dom, nodes: &[NodeId]) -> Option<Tag> {
    let last = nodes.iter().rev().find(|n| is_tag(dom, **n) && dom.containing_shadow_root(**n).is_none())?;
    Some(Tag::parse(dom.attr(*last, "content")?))
}

pub(super) fn is_tag(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, "meta") && dom.attr(n, "name").is_some_and(|v| v.eq_ignore_ascii_case("viewport")) && dom.has_attr(n, "content")
}

impl Tag {
    pub fn parse(text: &str) -> Tag {
        let mut tag = Tag::default();
        let space = |c: char| c.is_ascii_whitespace();
        // As in Chrome, a semicolon is a part of the value.
        let separator = |c: char| c == ',';
        let mut rest = text;
        loop {
            rest = rest.trim_start_matches(|c| space(c) || separator(c) || c == '=');
            if rest.is_empty() {
                return tag;
            }
            let name;
            (name, rest) = rest.split_at(rest.find(|c| space(c) || separator(c) || c == '=').unwrap_or(rest.len()));
            // The text between the name and the equals sign does not count.
            rest = &rest[rest.find(|c| separator(c) || c == '=').unwrap_or(rest.len())..];
            if !rest.starts_with('=') {
                continue;
            }
            rest = rest.trim_start_matches(|c| space(c) || c == '=');
            let value;
            (value, rest) = rest.split_at(rest.find(|c| space(c) || separator(c) || c == '=').unwrap_or(rest.len()));
            tag.set(&name.to_ascii_lowercase(), &value.to_ascii_lowercase());
        }
    }

    fn set(&mut self, name: &str, value: &str) {
        match name {
            "width" => {
                self.width = match value {
                    "device-width" => Some(Width::Device),
                    "device-height" => Some(Width::DeviceHeight),
                    _ => number(value).filter(|v| *v >= 0.0).map(|v| Width::Px(v.clamp(1.0, 10000.0))),
                }
            }
            "initial-scale" => self.initial = scale(value),
            "minimum-scale" => self.min = scale(value),
            "maximum-scale" => self.max = scale(value),
            "user-scalable" => {
                self.locked = match value {
                    "yes" | "device-width" | "device-height" => false,
                    "no" => true,
                    _ => number(value).is_none_or(|v| v.abs() < 1.0),
                }
            }
            "interactive-widget" => {
                self.widget = match value {
                    "resizes-content" => Widget::ResizesContent,
                    "overlays-content" => Widget::OverlaysContent,
                    _ => Widget::ResizesVisual,
                }
            }
            _ => {}
        }
    }

    /// The layout viewport for a screen. `fallback` is the width for a tag without a width and without a scale.
    ///
    /// The smallest scale is the one at which the layout viewport fills the screen.
    pub(super) fn fit(&self, screen: Size, fallback: f32) -> Fit {
        if screen.width <= 0.0 || screen.height <= 0.0 {
            return Fit { layout: screen, initial: 1.0, min: 1.0, max: MAX_SCALE };
        }
        let in_limits = |s: f32| s.clamp(MIN_SCALE, MAX_SCALE);
        let min = self.min.map(in_limits);
        let max = self.max.map(|m| in_limits(m).max(min.unwrap_or(0.0)));
        let zoom = self.initial.map(|z| in_limits(z).min(max.unwrap_or(MAX_SCALE)).max(min.unwrap_or(0.0)));
        // The width that the screen shows at the largest scale that the tag gives for the start.
        let shown = match (zoom, max) {
            (Some(a), Some(b)) => Some(screen.width / a.min(b)),
            (a, b) => a.or(b).map(|s| screen.width / s),
        };
        let wanted = match self.width {
            Some(Width::Device) => Some(screen.width),
            Some(Width::DeviceHeight) => Some(screen.height),
            Some(Width::Px(w)) => Some(w),
            None if zoom.is_none() => Some(fallback),
            None => None,
        };
        let width = match (wanted, shown) {
            (Some(a), Some(b)) => a.max(b),
            (a, b) => a.or(b).unwrap_or(screen.width),
        };
        let width = width.max(screen.width / MAX_SCALE);
        let layout = if (width - screen.width).abs() < 0.01 {
            screen
        } else {
            // Chrome cuts the numbers.
            Size::new(width.floor().max(1.0), (width * screen.height / screen.width).floor().max(1.0))
        };
        let fills = screen.width / layout.width;
        let (low, high) = if self.locked {
            let only = zoom.unwrap_or(fills);
            (only, only)
        } else {
            (min.unwrap_or(MIN_SCALE), max.unwrap_or(MAX_SCALE))
        };
        let low = low.max(fills);
        let high = high.max(low);
        Fit { layout, initial: zoom.unwrap_or(low).clamp(low, high), min: low, max: high }
    }
}

/// The number at the start of a text.
fn number(text: &str) -> Option<f32> {
    crate::microsyntax::parse_float(text).map(|v| v as f32)
}

fn scale(value: &str) -> Option<f32> {
    let v = match value {
        "yes" => 1.0,
        "no" => 0.0,
        "device-width" | "device-height" => 10.0,
        _ => number(value)?,
    };
    (v >= 0.0).then(|| v.clamp(0.1, 10.0))
}
