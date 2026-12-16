//! The presentation properties of SVG elements: their values, and the style rules of an SVG file.
//!
//! An SVG file has its own small cascade: the presentation attributes, the rules of its `style` elements, and the
//! `style` attributes. A selector of a rule has type, class, id, and universal parts, with descendant and child
//! combinators. A rule with another kind of selector, and each at-rule, is dropped.
//! An `svg` element of an HTML document does not use this cascade: the cascade of the document gives its values.

use super::path::numbers;
use super::stroke::{Cap, Join};
use super::{Shared, Tf, Tree};
use crate::canvas::paint::Op;
use crate::style::{FilterFn, PointerEvents, TransformOp};
use crate::css::properties::{Decl, PValue, Prop, Sv};
use crate::css::values::{CssColor, Ctx, LP};
use crate::geom::Color;
use crate::style::{ComputedStyle, Direction, FontProps, FontStyle};
use std::rc::Rc;

/// A length that the renderer resolves when it knows the viewport and the font size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Len {
    /// User units, which are CSS pixels.
    Px(f32),
    Percent(f32),
    Em(f32),
}

impl Len {
    /// The length in user units. `base` is the length that 100 % means.
    pub fn resolve(self, base: f32, font_size: f32) -> f32 {
        match self {
            Len::Px(v) => v,
            Len::Percent(p) => p / 100.0 * base,
            Len::Em(v) => v * font_size,
        }
    }
}

/// Parses an angle in degrees: a number with an optional unit.
pub fn parse_angle(text: &str) -> Option<f32> {
    let text = text.trim_ascii();
    let units = [("deg", 1.0), ("grad", 0.9), ("rad", 180.0 / std::f32::consts::PI), ("turn", 360.0)];
    let (number, k) = units.iter().find_map(|(unit, k)| Some((text.strip_suffix(unit)?, *k))).unwrap_or((text, 1.0));
    number.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v * k)
}

/// Parses a length: a number with an optional unit.
pub fn parse_len(text: &str) -> Option<Len> {
    let text = text.trim_ascii();
    let end = text.find(|c: char| c.is_ascii_alphabetic() && !matches!(c, 'e' | 'E') || c == '%').unwrap_or(text.len());
    // The letter `e` starts an exponent or the unit `em` or `ex`.
    let (number, unit) = match text[..end].rfind(['e', 'E']) {
        Some(at) if text[at..].eq_ignore_ascii_case("em") || text[at..].eq_ignore_ascii_case("ex") => text.split_at(at),
        _ => text.split_at(end),
    };
    let v: f32 = number.trim_ascii().parse().ok()?;
    if !v.is_finite() {
        return None;
    }
    Some(match unit.to_ascii_lowercase().as_str() {
        "" | "px" => Len::Px(v),
        "%" => Len::Percent(v),
        "em" => Len::Em(v),
        "ex" => Len::Em(v / 2.0),
        "rem" => Len::Px(v * 16.0),
        "pt" => Len::Px(v * 96.0 / 72.0),
        "pc" => Len::Px(v * 16.0),
        "in" => Len::Px(v * 96.0),
        "cm" => Len::Px(v * 96.0 / 2.54),
        "mm" => Len::Px(v * 96.0 / 25.4),
        "q" => Len::Px(v * 96.0 / 101.6),
        _ => return None,
    })
}

/// Parses a color in a form of CSS. `currentColor` is `CssColor::Current`; each other color is
/// `CssColor::Rgba`. An expression with `currentColor` in it (`color-mix(in srgb, currentColor, red)`) is not
/// implemented for SVG: it does not parse.
pub fn parse_color(text: &str) -> Option<CssColor> {
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = cssparser::Parser::new(&mut input);
    let color = crate::css::values::parse_color(&mut parser).ok()?;
    if !parser.is_exhausted() {
        return None;
    }
    // The cascade gave a presentation property the color of its color scheme. An SVG file is light.
    match color.in_scheme(false) {
        CssColor::Expr(_) => None,
        CssColor::Abs(c) => Some(CssColor::Rgba(c.to_color())),
        color => Some(color),
    }
}

/// The value of `fill` or `stroke`.
#[derive(Clone, Debug, PartialEq)]
pub enum PaintSpec {
    None,
    Color(Color),
    /// `currentColor`.
    Current,
    /// A paint server by its id, and the color to use if the document has no such server. An empty id is a
    /// reference to another file, which the engine does not load.
    Server(Rc<str>, Option<Color>),
}

/// The parts of a shape in the order of `paint-order`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Fill,
    Stroke,
    Markers,
}

/// Parses `paint-order`. The parts that the value does not name come after the ones that it names.
fn parse_paint_order(text: &str) -> Option<[Part; 3]> {
    const ALL: [Part; 3] = [Part::Fill, Part::Stroke, Part::Markers];
    if text == "normal" {
        return Some(ALL);
    }
    let mut order = Vec::new();
    for word in text.split_ascii_whitespace() {
        let part = match word {
            "fill" => Part::Fill,
            "stroke" => Part::Stroke,
            "markers" => Part::Markers,
            _ => return None,
        };
        if order.contains(&part) {
            return None;
        }
        order.push(part);
    }
    if order.is_empty() {
        return None;
    }
    order.extend(ALL.into_iter().filter(|p| !order.contains(p)).collect::<Vec<_>>());
    order.try_into().ok()
}

/// The id of `url(#id)`, and the text after it. A reference to another file gives an empty id.
fn parse_url(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim_ascii().strip_prefix("url(").or_else(|| text.trim_ascii().strip_prefix("URL("))?;
    let (inside, after) = rest.split_once(')')?;
    let inside = inside.trim_ascii().trim_matches(['"', '\'']).trim_ascii();
    Some((inside.strip_prefix('#').unwrap_or(""), after.trim_ascii()))
}

pub fn parse_paint(text: &str) -> Option<PaintSpec> {
    let text = text.trim_ascii();
    if let Some((id, after)) = parse_url(text) {
        let fallback = match parse_color(after) {
            Some(CssColor::Rgba(c)) => Some(c),
            _ => None,
        };
        return Some(PaintSpec::Server(id.into(), fallback));
    }
    if text.eq_ignore_ascii_case("none") {
        return Some(PaintSpec::None);
    }
    match parse_color(text)? {
        CssColor::Current => Some(PaintSpec::Current),
        color => Some(PaintSpec::Color(color.resolve(Color::BLACK))),
    }
}

/// `text-anchor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Anchor {
    #[default]
    Start,
    Middle,
    End,
}

/// The baselines of `dominant-baseline` and `alignment-baseline` that the engine knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Baseline {
    /// `auto`, `alphabetic`, and `baseline`.
    #[default]
    Alphabetic,
    Middle,
    Central,
    Hanging,
    Mathematical,
    /// The top of the em box: `text-before-edge` and `text-top`.
    Top,
    /// The bottom of the em box: `text-after-edge`, `text-bottom`, and `ideographic`.
    Bottom,
}

/// `font-weight` of one element of an SVG file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    Number(u16),
    Bolder,
    Lighter,
}

/// `baseline-shift`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shift {
    Sub,
    Super,
    Len(Len),
}

/// The text properties that one element specifies. Few elements have them, so they are not in `Spec` itself.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TextSpec {
    pub families: Option<Rc<[String]>>,
    pub weight: Option<Weight>,
    pub italic: Option<bool>,
    /// The other font properties (`font-stretch`, `font-variant`, and the others).
    pub font: Option<Rc<FontProps>>,
    pub letter_spacing: Option<Len>,
    pub word_spacing: Option<Len>,
    pub anchor: Option<Anchor>,
    /// `dominant-baseline`.
    pub baseline: Option<Baseline>,
    /// True for `direction: rtl`.
    pub rtl: Option<bool>,
    /// True if the text keeps its spaces (`xml:space="preserve"`, `white-space: pre`).
    pub preserve: Option<bool>,
    // Properties that are not inherited.
    /// `alignment-baseline`. `baseline` and `auto` are `None`.
    pub align: Option<Baseline>,
    pub shift: Option<Shift>,
}

/// The presentation properties that one element specifies. `None` means: the element does not specify the
/// property. For an inherited property, the value then comes from the parent.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Spec {
    // Inherited properties.
    pub fill: Option<PaintSpec>,
    pub stroke: Option<PaintSpec>,
    pub color: Option<Color>,
    pub fill_opacity: Option<f32>,
    pub stroke_opacity: Option<f32>,
    pub stroke_width: Option<Len>,
    pub cap: Option<Cap>,
    pub join: Option<Join>,
    pub miter_limit: Option<f32>,
    pub dashes: Option<Shared<Len>>,
    pub dash_offset: Option<Len>,
    /// True for `evenodd`.
    pub fill_rule: Option<bool>,
    pub clip_rule: Option<bool>,
    pub visible: Option<bool>,
    /// A percentage is a part of the font size of the parent.
    pub font_size: Option<Len>,
    pub text: Option<Box<TextSpec>>,
    /// The ids of the `marker` elements at the first vertex, at the vertices between, and at the last vertex. An
    /// empty id means: no marker.
    pub markers: [Option<Rc<str>>; 3],
    pub paint_order: Option<[Part; 3]>,
    pub pointer: Option<PointerEvents>,
    /// True for `color-interpolation-filters: linearRGB`.
    pub linear_filters: Option<bool>,
    // Properties that are not inherited.
    /// True for `overflow: visible`.
    pub overflow: Option<bool>,
    /// True for `vector-effect: non-scaling-stroke`.
    pub fixed_stroke: Option<bool>,
    /// True for `mask-type: alpha`.
    pub alpha_mask: Option<bool>,
    pub flood_color: Option<CssColor>,
    pub flood_opacity: Option<f32>,
    pub lighting_color: Option<CssColor>,
    pub opacity: Option<f32>,
    /// The operator of `mix-blend-mode`.
    pub blend: Option<Op>,
    /// True for `isolation: isolate`.
    pub isolate: Option<bool>,
    /// True for `display: none`.
    pub hidden: Option<bool>,
    pub stop_color: Option<CssColor>,
    pub stop_opacity: Option<f32>,
    /// The id of the `clipPath` element. An empty text means: no clip path.
    pub clip_path: Option<Rc<str>>,
    /// The id of the `mask` element.
    pub mask: Option<Rc<str>>,
    pub filter: Option<Shared<FilterFn<f32>>>,
    pub transform: Option<Box<TransformSpec>>,
}

/// The transform properties of CSS that an element specifies.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TransformSpec {
    /// The functions. `None`: the attribute `transform` gives the transform.
    pub list: Option<Shared<TransformOp<LP>>>,
    pub origin: Option<[LP; 2]>,
    /// The box of the percentages: the bounding box of the element (`fill-box`), or the viewport (`view-box`).
    pub fill_box: Option<bool>,
}

/// The names of the presentation attributes that the engine reads.
pub const PRESENTATION: &[&str] = &[
    "fill",
    "stroke",
    "color",
    "fill-opacity",
    "stroke-opacity",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "fill-rule",
    "clip-rule",
    "visibility",
    "font-size",
    "font-family",
    "font-weight",
    "font-style",
    "font-stretch",
    "font-variant",
    "font-size-adjust",
    "letter-spacing",
    "word-spacing",
    "direction",
    "text-anchor",
    "dominant-baseline",
    "alignment-baseline",
    "baseline-shift",
    "opacity",
    "display",
    "stop-color",
    "stop-opacity",
    "clip-path",
    "mask",
    "filter",
    "overflow",
    "marker-start",
    "marker-mid",
    "marker-end",
    "paint-order",
    "vector-effect",
    "mask-type",
    "color-interpolation-filters",
    "flood-color",
    "flood-opacity",
    "lighting-color",
    "pointer-events",
];

/// The largest number of values of `stroke-dasharray`.
pub const MAX_DASHES: usize = 64;

fn parse_opacity(text: &str) -> Option<f32> {
    let text = text.trim_ascii();
    let v = match text.strip_suffix('%') {
        Some(p) => p.trim_ascii().parse::<f32>().ok()? / 100.0,
        None => text.parse::<f32>().ok()?,
    };
    v.is_finite().then_some(v.clamp(0.0, 1.0))
}

/// Parses the value of `stroke-dasharray`. `none` is an empty list.
pub fn parse_dashes(text: &str) -> Option<Shared<Len>> {
    if text.trim_ascii().eq_ignore_ascii_case("none") {
        return Some(Rc::from([]));
    }
    let lens: Option<Vec<Len>> = text.split([',', ' ', '\t', '\n', '\r']).filter(|p| !p.is_empty()).take(MAX_DASHES).map(parse_len).collect();
    lens.filter(|l| !l.is_empty()).map(Rc::from)
}

fn parse_baseline(text: &str) -> Option<Baseline> {
    Some(match text {
        "auto" | "alphabetic" | "baseline" | "use-script" | "no-change" | "reset-size" => Baseline::Alphabetic,
        "middle" => Baseline::Middle,
        "central" => Baseline::Central,
        "hanging" => Baseline::Hanging,
        "mathematical" => Baseline::Mathematical,
        "text-before-edge" | "before-edge" | "text-top" => Baseline::Top,
        "text-after-edge" | "after-edge" | "text-bottom" | "ideographic" => Baseline::Bottom,
        _ => return None,
    })
}

/// Parses `font-size`: a length that is not negative, or a keyword.
fn parse_font_size(text: &str) -> Option<Len> {
    Some(match text.to_ascii_lowercase().as_str() {
        "xx-small" => Len::Px(9.0),
        "x-small" => Len::Px(10.0),
        "small" => Len::Px(13.0),
        "medium" => Len::Px(16.0),
        "large" => Len::Px(18.0),
        "x-large" => Len::Px(24.0),
        "xx-large" => Len::Px(32.0),
        "xxx-large" => Len::Px(48.0),
        "smaller" => Len::Em(1.0 / 1.2),
        "larger" => Len::Em(1.2),
        _ => return parse_len(text).filter(|l| matches!(l, Len::Px(v) | Len::Percent(v) | Len::Em(v) if *v >= 0.0)),
    })
}

impl Spec {
    pub(super) fn text(&mut self) -> &mut TextSpec {
        self.text.get_or_insert_default()
    }

    /// Sets a text property from a declaration of an SVG file. The parser of CSS reads the value.
    fn set_font(&mut self, name: &str, value: &str) {
        for d in crate::css::sheet::parse_declaration(name, value, false).unwrap_or_default() {
            let Decl::Longhand(prop, PValue::Value(value)) = d.decl else { continue };
            let one = |em: f32, style: &mut ComputedStyle| prop.apply(style, &value, &Ctx::new(em, 16.0, 0.0, 0.0));
            let mut style = ComputedStyle::initial();
            match (prop, &value) {
                (Prop::FontSize, Sv::Len(len)) => {
                    // The size is a sum of a length and of a part of the font size of the parent.
                    let at = |em: f32| len.to_px(&Ctx::new(em, 16.0, 0.0, 0.0), em);
                    let part = at(1.0) - at(0.0);
                    self.font_size = Some(if part != 0.0 { Len::Em(part) } else { Len::Px(at(0.0)) });
                }
                (Prop::FontSize, Sv::Kw(k)) => self.font_size = parse_font_size(k).or(self.font_size),
                (Prop::FontWeight, Sv::Kw(k)) if k == "bolder" => self.text().weight = Some(Weight::Bolder),
                (Prop::FontWeight, Sv::Kw(k)) if k == "lighter" => self.text().weight = Some(Weight::Lighter),
                (Prop::FontWeight, _) => {
                    one(16.0, &mut style);
                    self.text().weight = Some(Weight::Number(style.font_weight));
                }
                (Prop::FontFamily, _) => {
                    one(16.0, &mut style);
                    self.text().families = Some(style.font_family.clone());
                }
                (Prop::FontStyle, _) => {
                    one(16.0, &mut style);
                    self.text().italic = Some(style.font_style == FontStyle::Italic);
                }
                (Prop::Direction, _) => {
                    one(16.0, &mut style);
                    self.text().rtl = Some(style.direction == Direction::Rtl);
                }
                (Prop::WhiteSpaceCollapse, _) => {
                    one(16.0, &mut style);
                    self.text().preserve = Some(style.keeps_spaces());
                }
                _ if name.starts_with("font") && prop != Prop::LineHeight => {
                    // Each value goes into the group that the element has already.
                    if let Some(font) = &self.text().font {
                        *style.inherited.font = (**font).clone();
                    }
                    one(16.0, &mut style);
                    self.text().font = Some(Rc::new((*style.inherited.font).clone()));
                }
                _ => {}
            }
        }
    }

    /// Sets a property from the text of its value. A value that is not valid changes nothing.
    pub fn set(&mut self, name: &str, value: &str) {
        let value = value.trim_ascii();
        if value.eq_ignore_ascii_case("inherit") {
            return;
        }
        let lower = value.to_ascii_lowercase();
        let reference = |v: &str| match parse_url(v) {
            Some((id, _)) => Some(Rc::from(id)),
            None if v.eq_ignore_ascii_case("none") => Some(Rc::from("")),
            None => None,
        };
        match name {
            "fill" => self.fill = parse_paint(value).or(self.fill.take()),
            "stroke" => self.stroke = parse_paint(value).or(self.stroke.take()),
            "color" => {
                if let Some(CssColor::Rgba(c)) = parse_color(value) {
                    self.color = Some(c);
                }
            }
            "fill-opacity" => self.fill_opacity = parse_opacity(value).or(self.fill_opacity),
            "stroke-opacity" => self.stroke_opacity = parse_opacity(value).or(self.stroke_opacity),
            "opacity" => self.opacity = parse_opacity(value).or(self.opacity),
            "mix-blend-mode" if lower == "normal" => self.blend = None,
            "mix-blend-mode" => self.blend = Op::parse(&lower).filter(|o| o.blends()).or(self.blend),
            "isolation" if matches!(&*lower, "auto" | "isolate") => self.isolate = Some(lower == "isolate"),
            "stop-opacity" => self.stop_opacity = parse_opacity(value).or(self.stop_opacity),
            "stroke-width" => self.stroke_width = parse_len(value).or(self.stroke_width),
            "stroke-dashoffset" => self.dash_offset = parse_len(value).or(self.dash_offset),
            "stroke-dasharray" => self.dashes = parse_dashes(value).or(self.dashes.take()),
            "stroke-miterlimit" => self.miter_limit = value.parse::<f32>().ok().filter(|v| *v >= 1.0).or(self.miter_limit),
            "stroke-linecap" => {
                self.cap = match lower.as_str() {
                    "butt" => Some(Cap::Butt),
                    "round" => Some(Cap::Round),
                    "square" => Some(Cap::Square),
                    _ => self.cap,
                }
            }
            "stroke-linejoin" => {
                self.join = match lower.as_str() {
                    "miter" | "miter-clip" | "arcs" => Some(Join::Miter),
                    "round" => Some(Join::Round),
                    "bevel" => Some(Join::Bevel),
                    _ => self.join,
                }
            }
            "fill-rule" | "clip-rule" => {
                let rule = match lower.as_str() {
                    "evenodd" => Some(true),
                    "nonzero" => Some(false),
                    _ => return,
                };
                if name == "fill-rule" {
                    self.fill_rule = rule;
                } else {
                    self.clip_rule = rule;
                }
            }
            "visibility" => {
                self.visible = match lower.as_str() {
                    "visible" => Some(true),
                    "hidden" | "collapse" => Some(false),
                    _ => self.visible,
                }
            }
            "display" => self.hidden = Some(lower == "none"),
            "font-size" => self.font_size = parse_font_size(value).or(self.font_size),
            "letter-spacing" | "word-spacing" => {
                let Some(len) = (if lower == "normal" { Some(Len::Px(0.0)) } else { parse_len(value) }) else { return };
                let text = self.text();
                *(if name == "letter-spacing" { &mut text.letter_spacing } else { &mut text.word_spacing }) = Some(len);
            }
            "text-anchor" => {
                self.text().anchor = Some(match lower.as_str() {
                    "start" => Anchor::Start,
                    "middle" => Anchor::Middle,
                    "end" => Anchor::End,
                    _ => return,
                })
            }
            "dominant-baseline" => {
                if let Some(b) = parse_baseline(&lower) {
                    self.text().baseline = Some(b);
                }
            }
            "alignment-baseline" => {
                if let Some(b) = parse_baseline(&lower) {
                    self.text().align = Some(b);
                }
            }
            "baseline-shift" => {
                let shift = match lower.as_str() {
                    "baseline" => Some(Shift::Len(Len::Px(0.0))),
                    "sub" => Some(Shift::Sub),
                    "super" => Some(Shift::Super),
                    _ => parse_len(value).map(Shift::Len),
                };
                if let Some(shift) = shift {
                    self.text().shift = Some(shift);
                }
            }
            "direction" | "white-space" => self.set_font(name, value),
            _ if name.starts_with("font") => self.set_font(name, value),
            "stop-color" => self.stop_color = parse_color(value).or(self.stop_color.take()),
            "flood-color" => self.flood_color = parse_color(value).or(self.flood_color.take()),
            "lighting-color" => self.lighting_color = parse_color(value).or(self.lighting_color.take()),
            "flood-opacity" => self.flood_opacity = parse_opacity(value).or(self.flood_opacity),
            "marker-start" => self.markers[0] = reference(value).or(self.markers[0].take()),
            "marker-mid" => self.markers[1] = reference(value).or(self.markers[1].take()),
            "marker-end" => self.markers[2] = reference(value).or(self.markers[2].take()),
            "marker" => {
                if let Some(id) = reference(value) {
                    self.markers = [Some(id.clone()), Some(id.clone()), Some(id)];
                }
            }
            "pointer-events" => self.pointer = PointerEvents::from_kw(&lower).or(self.pointer),
            "paint-order" => self.paint_order = parse_paint_order(&lower).or(self.paint_order),
            "vector-effect" => {
                self.fixed_stroke = match lower.as_str() {
                    "none" => Some(false),
                    "non-scaling-stroke" => Some(true),
                    _ => self.fixed_stroke,
                }
            }
            "transform" | "transform-origin" => {
                let mut style = ComputedStyle::initial();
                for d in crate::css::sheet::parse_declaration(name, value, false).unwrap_or_default() {
                    if let Decl::Longhand(prop, PValue::Value(value)) = d.decl {
                        prop.apply(&mut style, &value, &Ctx::new(16.0, 16.0, 0.0, 0.0));
                        let own = self.transform.get_or_insert_default();
                        if name == "transform" {
                            own.list = Some(style.transform.clone());
                        } else {
                            own.origin = Some([style.transform_origin[0].clone(), style.transform_origin[1].clone()]);
                        }
                    }
                }
            }
            "transform-box" => {
                let fill_box = match lower.as_str() {
                    "fill-box" | "content-box" => true,
                    "view-box" => false,
                    _ => return,
                };
                self.transform.get_or_insert_default().fill_box = Some(fill_box);
            }
            "mask-type" => {
                self.alpha_mask = match lower.as_str() {
                    "luminance" => Some(false),
                    "alpha" => Some(true),
                    _ => self.alpha_mask,
                }
            }
            "color-interpolation-filters" => {
                self.linear_filters = match lower.as_str() {
                    "auto" | "linearrgb" => Some(true),
                    "srgb" => Some(false),
                    _ => self.linear_filters,
                }
            }
            "overflow" => self.overflow = Some(matches!(lower.as_str(), "visible" | "auto")),
            "clip-path" => self.clip_path = reference(value).or(self.clip_path.take()),
            "mask" => self.mask = reference(value).or(self.mask.take()),
            "filter" => self.filter = parse_filter(value).or(self.filter.take()),
            _ => {}
        }
    }
}

/// The value of `filter` in an SVG file. A relative length has the font size of 16 pixels.
fn parse_filter(text: &str) -> Option<Shared<FilterFn<f32>>> {
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = cssparser::Parser::new(&mut input);
    let list = parser.parse_entirely(|p| crate::css::properties::parse_filters(p).map_err(|_| p.new_custom_error::<(), ()>(()))).ok()?;
    let ctx = crate::css::values::Ctx::new(16.0, 16.0, 0.0, 0.0);
    crate::style::FromSv::from_sv(&crate::css::properties::Sv::Filters(list), &ctx)
}

/// True if the text is a valid value of the presentation property with this name.
pub fn is_valid(name: &str, value: &str) -> bool {
    let mut spec = Spec::default();
    spec.set(name, value);
    spec != Spec::default()
}

/// Parses a list of transform functions of the `transform` attribute. An error ends the list.
pub fn parse_transform(text: &str) -> Tf {
    let mut tf = Tf::IDENTITY;
    let mut rest = text;
    // A document cannot make the product slow with a very long list.
    for _ in 0..256 {
        rest = rest.trim_start_matches([' ', '\t', '\n', '\r', ',']);
        let Some((name, after)) = rest.split_once('(') else { break };
        let Some((args, after)) = after.split_once(')') else { break };
        rest = after;
        let v = numbers(args, 7);
        let arg = |i: usize| v.get(i).copied();
        let op = match (name.trim_ascii(), v.len()) {
            ("matrix", 6) => Tf { a: v[0], b: v[1], c: v[2], d: v[3], e: v[4], f: v[5] },
            ("translate", 1 | 2) => Tf::translate(v[0], arg(1).unwrap_or(0.0)),
            ("scale", 1 | 2) => Tf::scale(v[0], arg(1).unwrap_or(v[0])),
            ("rotate", 1 | 3) => {
                let turn = Tf::rotate(v[0]);
                let (cx, cy) = (arg(1).unwrap_or(0.0), arg(2).unwrap_or(0.0));
                Tf::translate(cx, cy).then(&turn).then(&Tf::translate(-cx, -cy))
            }
            ("skewX", 1) => Tf { c: v[0].to_radians().tan(), ..Tf::IDENTITY },
            ("skewY", 1) => Tf { b: v[0].to_radians().tan(), ..Tf::IDENTITY },
            _ => break,
        };
        tf = tf.then(&op);
    }
    tf
}

/// One part of a selector: the conditions for one element.
#[derive(Debug, Default, PartialEq)]
struct Compound {
    name: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
}

/// A selector: the compounds from the subject to the outermost ancestor. `child` is true if the next
/// compound must match the parent.
#[derive(Debug, PartialEq)]
struct Selector {
    parts: Vec<(Compound, bool)>,
    specificity: (u32, u32, u32),
}

fn parse_compound(text: &str) -> Option<Compound> {
    let mut out = Compound::default();
    let mut rest = text;
    let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii();
    let name_end = rest.find(|c| !is_name(c)).unwrap_or(rest.len());
    if name_end > 0 {
        out.name = Some(rest[..name_end].to_string());
        rest = &rest[name_end..];
    } else if let Some(after) = rest.strip_prefix('*') {
        rest = after;
    }
    while !rest.is_empty() {
        let kind = rest.as_bytes()[0];
        let body = &rest[1..];
        let end = body.find(|c| !is_name(c)).unwrap_or(body.len());
        if end == 0 {
            return None;
        }
        match kind {
            b'.' => out.classes.push(body[..end].to_string()),
            b'#' => out.id = Some(body[..end].to_string()),
            // An attribute selector, a pseudo-class, or a pseudo-element.
            _ => return None,
        }
        rest = &body[end..];
    }
    Some(out)
}

fn parse_selector(text: &str) -> Option<Selector> {
    let mut parts: Vec<(Compound, bool)> = Vec::new();
    let mut child = false;
    for token in text.replace('>', " > ").split_ascii_whitespace() {
        if token == ">" {
            if parts.is_empty() || child {
                return None;
            }
            child = true;
            continue;
        }
        if let Some(last) = parts.last_mut() {
            last.1 = child;
        }
        child = false;
        parts.push((parse_compound(token)?, false));
    }
    if parts.is_empty() || child {
        return None;
    }
    let mut specificity = (0, 0, 0);
    for (c, _) in &parts {
        specificity.0 += c.id.is_some() as u32;
        specificity.1 += c.classes.len() as u32;
        specificity.2 += c.name.is_some() as u32;
    }
    // `parts[i].1` says how the compound relates to the compound after it. The matcher starts at the subject.
    parts.reverse();
    let mut relations: Vec<bool> = parts.iter().map(|p| p.1).collect();
    relations.rotate_left(1);
    for (p, r) in parts.iter_mut().zip(relations) {
        p.1 = r;
    }
    Some(Selector { parts, specificity })
}

struct Rule {
    selector: Selector,
    /// The index of the declarations in the list of blocks.
    block: usize,
}

/// The largest number of style rules of an SVG file. Each selector of a list counts.
const MAX_RULES: usize = 1024;
/// The largest number of steps of the match of the rules of an SVG file and of the files in it. The other rules do not
/// apply.
pub(super) const MAX_STYLE_WORK: u64 = 200_000_000;

/// Parses the text of a style sheet into rules and blocks of declarations (the name, the value, `!important`).
fn parse_sheet(text: &str, rules: &mut Vec<Rule>, blocks: &mut Vec<Vec<(String, String, bool)>>) {
    // Comments go away first.
    let mut clean = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("/*") {
        clean.push_str(&rest[..at]);
        rest = rest[at + 2..].split_once("*/").map_or("", |p| p.1);
    }
    clean.push_str(rest);
    let mut rest = clean.as_str();
    while rules.len() < MAX_RULES {
        let Some(at) = rest.find(['{', ';']) else { break };
        let prelude = rest[..at].trim_ascii();
        let is_block = rest.as_bytes()[at] == b'{';
        rest = &rest[at + 1..];
        if !is_block {
            continue;
        }
        // The end of the block: the brace that closes it. An at-rule can have blocks in its block.
        let mut depth = 1;
        let end = rest.find(|c| {
            depth += (c == '{') as i32 - (c == '}') as i32;
            depth == 0
        });
        let body = &rest[..end.unwrap_or(rest.len())];
        rest = end.map_or("", |e| &rest[e + 1..]);
        if prelude.starts_with('@') || body.contains('{') {
            continue;
        }
        blocks.push(parse_declarations(body));
        for selector in prelude.split(',').filter_map(parse_selector).take(MAX_RULES - rules.len()) {
            rules.push(Rule { selector, block: blocks.len() - 1 });
        }
    }
}

fn parse_declarations(text: &str) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    for declaration in text.split(';') {
        let Some((name, value)) = declaration.split_once(':') else { continue };
        let (value, important) = match value.rsplit_once('!') {
            Some((v, flag)) if flag.trim_ascii().eq_ignore_ascii_case("important") => (v, true),
            _ => (value, false),
        };
        out.push((name.trim_ascii().to_ascii_lowercase(), value.trim_ascii().to_string(), important));
    }
    out
}

fn matches_compound(tree: &Tree, node: u32, c: &Compound, work: &mut u64) -> bool {
    let n = &tree.nodes[node as usize];
    *work = work.saturating_sub(2);
    if c.name.as_deref().is_some_and(|name| &*n.name != name) {
        return false;
    }
    if c.id.is_some() || !c.classes.is_empty() {
        *work = work.saturating_sub(n.attrs.len() as u64 + (c.classes.len() * n.attr("class").map_or(0, str::len)) as u64);
    }
    c.id.as_deref().is_none_or(|id| n.attr("id") == Some(id))
        && (c.classes.is_empty() || {
            let classes = n.attr("class").unwrap_or("");
            c.classes.iter().all(|class| classes.split_ascii_whitespace().any(|k| k == class))
        })
}

/// True if the selector matches the node. `ancestors` has the ancestors of the node from the root to its parent.
fn matches(tree: &Tree, node: u32, ancestors: &[u32], selector: &Selector, work: &mut u64) -> bool {
    let (subject, mut child) = (&selector.parts[0].0, selector.parts[0].1);
    if !matches_compound(tree, node, subject, work) {
        return false;
    }
    // The first ancestor that matches a compound is enough for a descendant combinator: the ancestors of that
    // ancestor are all the candidates for the next compound.
    let mut ancestors = ancestors.iter().rev();
    for (compound, next_child) in &selector.parts[1..] {
        loop {
            let Some(&ancestor) = ancestors.next() else { return false };
            if matches_compound(tree, ancestor, compound, work) {
                break;
            }
            if child {
                return false;
            }
        }
        child = *next_child;
    }
    true
}

/// Gives each node of the tree of an SVG file its presentation properties: the presentation attributes, then
/// the rules of the `style` elements in the order of their specificity, then the `style` attribute, then the
/// declarations with `!important`. `work` is the number of steps that the caller still accepts.
pub fn apply_sheets(tree: &mut Tree, work: &mut u64) {
    let (mut rules, mut blocks) = (Vec::new(), Vec::new());
    for node in &tree.nodes {
        let is_css = node.attr("type").is_none_or(|t| t.trim_ascii().is_empty() || t.trim_ascii().eq_ignore_ascii_case("text/css"));
        if &*node.name == "style" && is_css {
            parse_sheet(&node.text, &mut rules, &mut blocks);
        }
    }
    // The walk keeps the ancestors of the node: (the node, the index of its next child).
    let mut stack: Vec<(u32, usize)> = vec![(0, 0)];
    let mut ancestors: Vec<u32> = Vec::new();
    let mut found: Vec<((u32, u32, u32), usize, usize)> = Vec::new();
    let mut specs: Vec<(u32, Spec)> = Vec::new();
    while let Some((node, next)) = stack.pop() {
        if next == 0 {
            let n = &tree.nodes[node as usize];
            let mut spec = Spec::default();
            for (name, value) in &n.attrs {
                if PRESENTATION.contains(&&**name) {
                    spec.set(name, value);
                } else if &**name == "xml:space" {
                    spec.text().preserve = Some(value.trim_ascii() == "preserve");
                }
            }
            found.clear();
            for (order, rule) in rules.iter().enumerate().take_while(|_| !n.is_text()) {
                if *work > 0 && matches(tree, node, &ancestors, &rule.selector, work) {
                    let size: usize = blocks[rule.block].iter().map(|d| 64 + d.1.len()).sum();
                    *work = work.saturating_sub(size as u64);
                    found.push((rule.selector.specificity, order, rule.block));
                }
            }
            found.sort();
            let own = n.attr("style").map(parse_declarations).unwrap_or_default();
            let declarations = || found.iter().flat_map(|f| blocks[f.2].iter()).chain(own.iter());
            for (name, value, _) in declarations().filter(|d| !d.2) {
                spec.set(name, value);
            }
            for (name, value, _) in declarations().filter(|d| d.2) {
                spec.set(name, value);
            }
            specs.push((node, spec));
        }
        match tree.nodes[node as usize].children.get(next) {
            Some(&child) => {
                stack.push((node, next + 1));
                stack.push((child, 0));
                ancestors.push(node);
            }
            None => {
                ancestors.pop();
            }
        }
    }
    for (node, spec) in specs {
        tree.nodes[node as usize].spec = spec;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_with_units() {
        assert_eq!(parse_len("12"), Some(Len::Px(12.0)));
        assert_eq!(parse_len(" 1.5px "), Some(Len::Px(1.5)));
        assert_eq!(parse_len("50%"), Some(Len::Percent(50.0)));
        assert_eq!(parse_len("2em"), Some(Len::Em(2.0)));
        assert_eq!(parse_len("2ex"), Some(Len::Em(1.0)));
        assert_eq!(parse_len("1e2"), Some(Len::Px(100.0)));
        assert_eq!(parse_len("1e1em"), Some(Len::Em(10.0)));
        assert_eq!(parse_len("72pt"), Some(Len::Px(96.0)));
        assert_eq!(parse_len("1in"), Some(Len::Px(96.0)));
        assert_eq!(parse_len("25.4mm"), Some(Len::Px(96.0)));
        assert_eq!(parse_len("-.5"), Some(Len::Px(-0.5)));
        for bad in ["", "px", "1vw", "abc", "1 2", "inf"] {
            assert_eq!(parse_len(bad), None, "{bad}");
        }
        assert_eq!(Len::Percent(50.0).resolve(80.0, 16.0), 40.0);
        assert_eq!(Len::Em(2.0).resolve(80.0, 16.0), 32.0);
    }

    #[test]
    fn paints() {
        assert_eq!(parse_paint("none"), Some(PaintSpec::None));
        assert_eq!(parse_paint("currentColor"), Some(PaintSpec::Current));
        assert_eq!(parse_paint("#f00"), Some(PaintSpec::Color(Color::rgb(255, 0, 0))));
        assert_eq!(parse_paint("rgb(0 128 0 / 50%)"), Some(PaintSpec::Color(Color::rgba(0, 128, 0, 128))));
        assert_eq!(parse_paint("hsl(240, 100%, 50%)"), Some(PaintSpec::Color(Color::rgb(0, 0, 255))));
        assert_eq!(parse_paint("RebeccaPurple"), Some(PaintSpec::Color(Color::rgb(102, 51, 153))));
        assert_eq!(parse_paint("url(#a)"), Some(PaintSpec::Server("a".into(), None)));
        assert_eq!(parse_paint("url('#a') red"), Some(PaintSpec::Server("a".into(), Some(Color::rgb(255, 0, 0)))));
        assert_eq!(parse_paint("url(other.svg#a) none"), Some(PaintSpec::Server("".into(), None)));
        assert_eq!(parse_paint("nope"), None);
        assert_eq!(parse_paint("red blue"), None);
    }

    #[test]
    fn a_value_that_is_not_valid_changes_nothing() {
        let mut spec = Spec::default();
        spec.set("fill", "red");
        spec.set("fill", "nope");
        spec.set("fill", "inherit");
        assert_eq!(spec.fill, Some(PaintSpec::Color(Color::rgb(255, 0, 0))));
        spec.set("opacity", "50%");
        spec.set("stroke-width", "2");
        spec.set("stroke-dasharray", "1, 2 3%");
        spec.set("display", "none");
        spec.set("clip-path", "url(#c)");
        spec.set("stroke-miterlimit", "0.5");
        assert_eq!(spec.opacity, Some(0.5));
        assert_eq!(spec.stroke_width, Some(Len::Px(2.0)));
        assert_eq!(spec.dashes.as_deref(), Some(&[Len::Px(1.0), Len::Px(2.0), Len::Percent(3.0)][..]));
        assert_eq!(spec.hidden, Some(true));
        assert_eq!(spec.clip_path.as_deref(), Some("c"));
        assert_eq!(spec.miter_limit, None);
        spec.set("stroke-dasharray", "none");
        spec.set("clip-path", "none");
        assert_eq!(spec.dashes.as_deref(), Some(&[][..]));
        assert_eq!(spec.clip_path.as_deref(), Some(""));
    }

    fn close(tf: Tf, m: [f32; 6]) -> bool {
        [tf.a, tf.b, tf.c, tf.d, tf.e, tf.f].iter().zip(m).all(|(a, b)| (a - b).abs() < 1e-4)
    }

    #[test]
    fn transform_functions() {
        assert!(close(parse_transform("translate(10)"), [1.0, 0.0, 0.0, 1.0, 10.0, 0.0]));
        assert!(close(parse_transform("translate(10,20) scale(2)"), [2.0, 0.0, 0.0, 2.0, 10.0, 20.0]));
        // The list applies from the right: the scale comes first, then the translation.
        assert_eq!(parse_transform("translate(10 20) scale(2 3)").apply(1.0, 1.0), (12.0, 23.0));
        assert_eq!(parse_transform("scale(2 3),translate(10 20)").apply(1.0, 1.0), (22.0, 63.0));
        assert!(close(parse_transform("rotate(90)"), [0.0, 1.0, -1.0, 0.0, 0.0, 0.0]));
        // A turn around the point (10, 10) keeps that point.
        let (x, y) = parse_transform("rotate(45, 10, 10)").apply(10.0, 10.0);
        assert!((x - 10.0).abs() < 1e-4 && (y - 10.0).abs() < 1e-4);
        assert!(close(parse_transform("matrix(1 2 3 4 5 6)"), [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
        assert!(close(parse_transform("skewX(45)"), [1.0, 0.0, 1.0, 1.0, 0.0, 0.0]));
        assert!(close(parse_transform("skewY(45)"), [1.0, 1.0, 0.0, 1.0, 0.0, 0.0]));
        // An error ends the list.
        assert!(close(parse_transform("scale(2) nope(1) scale(5)"), [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]));
        assert!(close(parse_transform(""), [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
        let inverse = parse_transform("translate(10 20) scale(2 4)").invert().unwrap();
        assert_eq!(inverse.apply(12.0, 24.0), (1.0, 1.0));
        assert!(Tf::scale(0.0, 1.0).invert().is_none());
    }

    fn styled(text: &str) -> Tree {
        let mut tree = crate::svg::xml::parse(text).unwrap();
        apply_sheets(&mut tree, &mut MAX_STYLE_WORK.clone());
        tree
    }

    fn fill(tree: &Tree, node: usize) -> Option<Color> {
        match tree.nodes[node].spec.fill {
            Some(PaintSpec::Color(c)) => Some(c),
            _ => None,
        }
    }

    #[test]
    fn rules_of_a_style_element() {
        let (red, green, blue) = (Color::rgb(255, 0, 0), Color::rgb(0, 128, 0), Color::rgb(0, 0, 255));
        let tree = styled(
            "<svg><style>/* c */ rect { fill: red } .a { fill: green } #b { fill: blue } g > circle, g path.x.y { fill: blue }\
             @media print { rect { fill: blue } } rect:hover { fill: blue } [x] { fill: blue }</style>\
             <rect/><rect class='z a'/><rect class='a' id='b'/><g><g><circle/></g><a><path class='y x'/><path class='x'/></a></g><circle/></svg>",
        );
        let names: Vec<&str> = tree.nodes.iter().map(|n| &*n.name).collect();
        assert_eq!(names, ["svg", "style", "rect", "rect", "rect", "g", "g", "circle", "a", "path", "path", "circle"]);
        assert_eq!(fill(&tree, 2), Some(red));
        assert_eq!(fill(&tree, 3), Some(green));
        assert_eq!(fill(&tree, 4), Some(blue));
        assert_eq!(fill(&tree, 7), Some(blue));
        assert_eq!(fill(&tree, 9), Some(blue));
        assert_eq!(fill(&tree, 10), None);
        assert_eq!(fill(&tree, 11), None);
    }

    #[test]
    fn the_order_of_the_cascade() {
        let (red, green, blue) = (Color::rgb(255, 0, 0), Color::rgb(0, 128, 0), Color::rgb(0, 0, 255));
        // A rule wins over a presentation attribute, and the `style` attribute wins over a rule.
        let tree = styled("<svg><style>rect { fill: green }</style><rect fill='red'/><rect fill='red' style='fill: blue'/><circle fill='red'/></svg>");
        assert_eq!([fill(&tree, 2), fill(&tree, 3), fill(&tree, 4)], [Some(green), Some(blue), Some(red)]);
        // `!important` wins over the `style` attribute, and the later rule wins at the same specificity.
        let tree = styled("<svg><style>rect { fill: green !important } circle { fill: red } circle { fill: blue }</style><rect style='fill: blue'/><circle/></svg>");
        assert_eq!([fill(&tree, 2), fill(&tree, 3)], [Some(green), Some(blue)]);
    }
}
