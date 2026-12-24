//! The presentation properties of SVG elements and their values.
//!
//! The cascade of CSS gives the values for an `svg` element of an HTML document (`super::inline`) and for an SVG file with
//! CSS (`super::sheet`). In a file without CSS, the presentation attributes give them (`apply_attributes`).

use crate::count::{List};
use super::path::numbers;
use super::stroke::{Cap, Join};
use super::{Shared, Tf, Tree};
use crate::canvas::paint::Op;
use crate::style::{FilterFn, PointerEvents, TransformOp};
use crate::css::properties::{Decl, PValue, Prop, Sv};
use crate::css::values::{CssColor, Ctx, LP};
use crate::geom::Color;
use crate::style::{ComputedStyle, Direction, FontProps};
use std::rc::Rc;

/// A length that the renderer resolves when it knows the viewport and the font size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Len {
    /// User units, which are CSS pixels.
    Px(f32),
    Percent(f32),
    Em(f32),
    /// A percentage and a number of pixels: `calc(50% + 5px)`.
    Sum(f32, f32),
}

impl Len {
    /// The length in user units. `base` is the length that 100 % means.
    pub fn resolve(self, base: f32, font_size: f32) -> f32 {
        match self {
            Len::Px(v) => v,
            Len::Percent(p) => p / 100.0 * base,
            Len::Em(v) => v * font_size,
            Len::Sum(p, v) => p / 100.0 * base + v,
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

/// Parses a length: a number with an optional unit. A computed value can be the sum of a percentage and of pixels.
pub fn parse_len(text: &str) -> Option<Len> {
    let text = text.trim_ascii();
    if let Some(sum) = text.strip_prefix("calc(") {
        let (percent, rest) = sum.strip_suffix("px)")?.split_once("% ")?;
        let (sign, px) = rest.split_at_checked(2)?;
        let k = match sign { "+ " => 1.0, "- " => -1.0, _ => return None };
        let sum = Len::Sum(percent.parse().ok()?, k * px.parse::<f32>().ok()?);
        return matches!(sum, Len::Sum(p, v) if p.is_finite() && v.is_finite()).then_some(sum);
    }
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
/// `CssColor::Rgba`. An expression with `currentColor` in it does not parse: see `mixed_color`.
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
    pub families: Option<List<String>>,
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
    /// True for `shape-rendering: crispEdges` and `optimizeSpeed`.
    pub crisp: Option<bool>,
    /// True for `color-interpolation-filters: linearRGB`.
    pub linear_filters: Option<bool>,
    /// True for `color-interpolation: linearRGB`. Only the gradients read it.
    pub linear_gradients: Option<bool>,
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
    pub outline: Option<Box<super::outline::Outline>>,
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
    /// The geometry properties (`cx`, `width`) with a declaration. They take the place of the attributes. `None`: `auto`.
    pub geometry: Vec<(&'static str, Option<Len>)>,
    /// The path data of the property `d`.
    pub path: Option<Rc<str>>,
}

/// The geometry properties with a length.
pub const GEOMETRY: [&str; 7] = ["cx", "cy", "x", "y", "r", "rx", "ry"];

/// The transform properties of CSS that an element specifies.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TransformSpec {
    /// The functions. `None`: the attribute `transform` gives the transform.
    pub list: Option<Shared<TransformOp<LP>>>,
    /// The motion path, which comes after `list`.
    pub motion: Option<MotionSpec>,
    pub origin: Option<[LP; 2]>,
    /// The box of the percentages: the bounding box of the element (`fill-box`), or the viewport (`view-box`).
    pub fill_box: Option<bool>,
}

/// The motion path of an element at its distance.
#[derive(Clone, Debug, PartialEq)]
pub struct MotionSpec {
    /// The point and the angle in degrees.
    pub place: (f32, f32, f32),
    /// `None`: the origin of the transform.
    pub anchor: Option<[LP; 2]>,
    /// The functions of `transform`, which come after the motion path.
    pub after: Shared<TransformOp<LP>>,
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
    "shape-rendering",
    "mask-type",
    "color-interpolation",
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
    let mut open = false;
    let between = |c: char| {
        open = c == '(' || (open && c != ')');
        !open && matches!(c, ',' | ' ' | '\t' | '\n' | '\r')
    };
    let lens: Option<Vec<Len>> = text.split(between).filter(|p| !p.is_empty()).take(MAX_DASHES).map(parse_len).collect();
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
                    self.text().italic = Some(style.font_style.is_slanted());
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
            _ if GEOMETRY.contains(&name) => {
                let len = parse_len(value);
                if let Some(known) = GEOMETRY.iter().find(|n| **n == name).filter(|n| len.is_some() || (lower == "auto" && n.starts_with('r') && n.len() == 2)) {
                    self.geometry.push((known, len));
                }
            }
            "stroke-dashoffset" => self.dash_offset = parse_len(value).or(self.dash_offset),
            "d" if lower == "none" => self.path = Some(Rc::from("")),
            "d" => self.path = super::path::path_string(value).map(Rc::from).or(self.path.take()),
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
            "shape-rendering" => {
                self.crisp = match lower.as_str() {
                    "auto" | "geometricprecision" => Some(false),
                    "crispedges" | "optimizespeed" => Some(true),
                    _ => self.crisp,
                }
            }
            "transform" | "transform-origin" => {
                let mut style = ComputedStyle::initial();
                for d in crate::css::sheet::parse_declaration(name, value, false).unwrap_or_default() {
                    if let Decl::Longhand(prop, PValue::Value(value)) = d.decl {
                        prop.apply(&mut style, &value, &Ctx::new(16.0, 16.0, 0.0, 0.0));
                        let own = self.transform.get_or_insert_default();
                        if name == "transform" {
                            own.list = Some(style.transform.iter().cloned().collect());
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
            "color-interpolation" => {
                self.linear_gradients = match lower.as_str() {
                    "linearrgb" => Some(true),
                    "auto" | "srgb" => Some(false),
                    _ => self.linear_gradients,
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
    let list: Option<crate::style::List<FilterFn<f32>>> = crate::style::FromSv::from_sv(&crate::css::properties::Sv::Filters(list), &ctx);
    list.map(|l| l.iter().cloned().collect())
}

/// True if the text is a valid value of the presentation property with this name.
pub fn is_valid(name: &str, value: &str) -> bool {
    let negative = || super::path::numbers(value, MAX_DASHES).iter().any(|v| *v < 0.0);
    match name {
        "stroke-width" | "stroke-dasharray" if value.contains('-') && negative() => return false,
        "r" | "rx" | "ry" if value.starts_with('-') => return false,
        "stroke-miterlimit" if value.parse::<f32>().is_ok_and(|v| v < 0.0) => return false,
        // Only the attributes of SVG 1.1 have these values.
        "dominant-baseline" if matches!(value.to_ascii_lowercase().as_str(), "text-top" | "text-bottom") => return false,
        "stroke-linejoin" if matches!(value.to_ascii_lowercase().as_str(), "miter-clip" | "arcs") => return false,
        _ => {}
    }
    let mut spec = Spec::default();
    spec.set(name, value);
    spec != Spec::default() || (matches!(name, "fill" | "stroke" | "stop-color" | "flood-color" | "lighting-color") && mixed_color(value, Color::BLACK).is_some())
}

/// The color of an expression with `currentColor` in it (`color-mix(in srgb, currentColor, red)`). `color` is the value of
/// `color` of the element.
pub fn mixed_color(text: &str, color: Color) -> Option<Color> {
    let mut input = cssparser::ParserInput::new(text);
    let mut parser = cssparser::Parser::new(&mut input);
    let mixed = crate::css::values::parse_color(&mut parser).ok().filter(|_| parser.is_exhausted())?;
    matches!(mixed, CssColor::Expr(_)).then(|| mixed.resolve(color))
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

/// The largest number of steps of the matcher of the selectors for an SVG file and for the files in it (`sheet`). The
/// other rules do not apply.
pub(super) const MAX_STYLE_WORK: u64 = 200_000_000;

/// Gives each node of the tree of an SVG file without CSS its presentation properties.
pub fn apply_attributes(tree: &mut Tree) {
    for node in &mut tree.nodes {
        let mut spec = Spec::default();
        for (name, value) in &node.attrs {
            if PRESENTATION.contains(&&**name) {
                spec.set(name, value);
            } else if &**name == "xml:space" {
                spec.text().preserve = Some(value.trim_ascii() == "preserve");
            }
        }
        node.spec = spec;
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
}
