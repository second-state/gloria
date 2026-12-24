//! Transitions and animations of CSS.
//!
//! The `Animator` of a page holds the transitions and the animations that run. It has two entry points:
//!
//! - `restyle`: the cascade calls it for each element whose style asks for a transition or an animation, and for
//!   each element that has an effect. It gets the style of the cascade (the base style) and returns the style with
//!   the effects. It starts a transition for each property whose base value changed, and it starts and stops the
//!   animations of `animation-name`.
//! - `tick`: the page calls it one time in each `pump`, before style and layout. It moves the time, makes the
//!   events, and writes the new style of each element with an effect into the style slot. It returns the
//!   `Damage`: the stages of the pipeline that must run again.
//!
//! The time is the time of the Clock at the last `tick`. All times are in milliseconds.
//!
//! Each transition and each animation is an animation of Web Animations (`Anim`): it has the playback state of
//! the standard (`timing::Playback`) and an effect with a timing (`timing::Timing`). The cascade makes the
//! animations of CSS and controls them while their element asks for them. A script makes animations with the
//! bindings (`js/animations.rs`), and it can change each animation. An element composes the effects of the
//! animations whose target it is, in the composite order: the transitions, the animations of `animation-name`,
//! and the animations of scripts in the order in which the scripts made them.

mod timing;

use crate::budget::{Budget, Charge};
use crate::css::properties::{all_sets, shorthand, Decl, Declaration, PValue, Prop};
use crate::css::sheet::Keyframes;
use crate::css::grid::{Breadth, TrackEntry, TrackList, TrackSize};
use crate::css::values::{CssColor, Ctx, LP};
use crate::dom::{Dom, DomTree, NodeId, Pseudo};
use crate::geom::Color;
use crate::layout::meter;
use crate::layout::tree::Patch;
use crate::matrix::{Matrix4, Quaternion};
use crate::page::{Core, DomEvent, EventField, Page};
use crate::style::*;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::rc::{Rc, Weak};
pub(crate) use timing::{Fill, Phase, PlayState, Timing};
use timing::{Pending, Playback, Refused};

/// The time between two frames while an effect runs.
pub const FRAME_MS: f64 = 16.0;

// ---- Timing functions ----

/// The output of a timing function for an input from 0 to 1.
pub fn ease(easing: &Easing, t: f64) -> f64 {
    match easing {
        Easing::Linear => t,
        Easing::LinearStops(points) => {
            // The line between the two points around the input. An input outside of the points is on the line
            // of the first two points or of the last two points (CSS Easing 2, section 2.1.2).
            let n = points.len();
            if n < 2 {
                return t;
            }
            let i = points.iter().rposition(|p| p.1 as f64 <= t).unwrap_or(0).min(n - 2);
            let ((o0, i0), (o1, i1)) = ((points[i].0 as f64, points[i].1 as f64), (points[i + 1].0 as f64, points[i + 1].1 as f64));
            if i1 == i0 {
                o1
            } else {
                o0 + (o1 - o0) * (t - i0) / (i1 - i0)
            }
        }
        Easing::CubicBezier(x1, y1, x2, y2) => cubic_bezier(*x1 as f64, *y1 as f64, *x2 as f64, *y2 as f64, t),
        Easing::Steps(count, position) => {
            let n = *count as f64;
            let (jumps, first) = match position {
                StepPosition::Start => (n, 1.0),
                StepPosition::End => (n, 0.0),
                StepPosition::None => (n - 1.0, 0.0),
                StepPosition::Both => (n + 1.0, 1.0),
            };
            (((t * n).floor() + first).clamp(0.0, jumps)) / jumps
        }
    }
}

/// The y of the curve at the x `t`. The curve goes from (0, 0) to (1, 1), and x1 and x2 are from 0 to 1, so the x
/// of the curve only grows: a search by halves finds the parameter.
fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, t: f64) -> f64 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let at = |a: f64, b: f64, s: f64| {
        let u = 1.0 - s;
        3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
    };
    let (mut lo, mut hi, mut s) = (0.0, 1.0, t);
    for _ in 0..48 {
        let x = at(x1, x2, s);
        if (x - t).abs() < 1e-9 {
            break;
        }
        if x < t {
            lo = s;
        } else {
            hi = s;
        }
        s = (lo + hi) / 2.0;
    }
    at(y1, y2, s)
}

// ---- Values ----

/// The computed value of a property that the engine can interpolate.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Num(f32),
    Lp(LP),
    Size(Size),
    Color(Color),
    Lp2([LP; 2]),
    Lp3([LP; 3]),
    Num2([f32; 2]),
    Transform(Rc<[TransformOp<LP>]>),
    /// Shadows. Their colors are resolved.
    Shadows(Rc<[Shadow]>),
    /// A filter list. The colors of the shadows are resolved.
    Filters(Rc<[FilterFn<f32>]>),
    Visibility(Visibility),
    LineHeight(LineHeight),
    /// The positions of the layers of a background or of a mask on one axis.
    Positions(Layers<LP>),
    BgSizes(Layers<BgSize>),
    Tracks(Rc<TrackList<LP>>),
    AutoTracks(Rc<[TrackSize<LP>]>),
    FontTags(FontTags),
    /// The value of `clip-path` or `shape-outside`.
    Shape(ShapeValue<LP>),
    Shapes([ShapeValue<LP>; 2]),
    Corner(Curve),
    RuleWidths(GapList<f32>),
    RuleColors(GapList<Color>),
    RuleInset(RuleInset),
    /// The value of a property that has no other `Value`: a style that has the value. Two such values have no
    /// values between them.
    Discrete(Whole),
    Custom(CustomValue),
    /// The text of a property of SVG without a color (`svg_value`).
    Svg(Rc<str>),
    Route(OffsetPath),
    /// `offset-position`.
    Place(OffsetPosition),
    OffsetRotate(OffsetRotate),
}

impl Value {
    /// The part of the lists of a value of a transition that the animator counts (`Animator::settle`). `base` is the
    /// base style of the element: the animator counts that style in another place. The lists in a shape, in a track
    /// list, and in a path count nothing.
    fn bytes(&self, base: Option<&Rc<ComputedStyle>>) -> usize {
        match self {
            Value::Transform(list) => shared_part(list, std::mem::size_of_val(&**list)),
            Value::Shadows(list) => shared_part(list, std::mem::size_of_val(&**list)),
            Value::Filters(list) => shared_part(list, std::mem::size_of_val(&**list)),
            Value::AutoTracks(list) => shared_part(list, std::mem::size_of_val(&**list)),
            Value::Positions(Layers(list)) => shared_part(list, std::mem::size_of_val(&**list)),
            Value::BgSizes(Layers(list)) => shared_part(list, std::mem::size_of_val(&**list)),
            Value::Svg(text) => shared_part(text, text.len()),
            // The style before a change lives only in the values of the transitions that the change started.
            Value::Discrete(Whole { style, .. }) if base.is_none_or(|b| !Rc::ptr_eq(b, style)) => (meter::STYLE + style.list_bytes()) / Rc::strong_count(style),
            _ => 0,
        }
    }
}

/// The computed value of a custom property.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CustomValue {
    /// `None`: the guaranteed-invalid value.
    pub text: Option<Rc<str>>,
    /// The value for the syntax of the property. `None`: the property has no values between two values.
    pub value: Option<crate::css::registered::Value>,
}

/// The size of the values of custom properties from which on the effects of an element count them.
const LARGE_TEXTS: usize = 4096;

impl CustomValue {
    /// A value that an effect calculates from two values. Data of an attribute keeps its mark.
    fn new(value: crate::css::registered::Value, a: &CustomValue, b: &CustomValue) -> CustomValue {
        use crate::css::functions::{is_tainted, mark};
        let from = [a, b].into_iter().filter_map(|v| v.text.as_deref()).find(|t| is_tainted(t)).unwrap_or_default();
        CustomValue { text: Some(mark(value.text(), from).into()), value: Some(value) }
    }

    /// The bytes of the value. A text has more than one owner, so this is its part.
    fn bytes(&self) -> usize {
        self.text.as_ref().map_or(0, |t| t.len() / Rc::strong_count(t)) + self.value.as_ref().map_or(0, |v| v.bytes())
    }
}

/// The property of a transition.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Name {
    Prop(Prop),
    Custom(Rc<str>),
}

impl Name {
    fn text(&self) -> &str {
        match self {
            Name::Prop(p) => p.name(),
            Name::Custom(name) => name,
        }
    }
}

/// The value of one property in a style.
#[derive(Clone, Debug)]
pub(crate) struct Whole {
    prop: Prop,
    style: Rc<ComputedStyle>,
}

impl PartialEq for Whole {
    fn eq(&self, other: &Whole) -> bool {
        self.prop == other.prop && (Rc::ptr_eq(&self.style, &other.style) || self.prop.same(&self.style, &other.style))
    }
}

/// The value of a property in a style, for each property.
fn value_of(p: Prop, s: &Rc<ComputedStyle>) -> Value {
    get(p, s).unwrap_or_else(|| Value::Discrete(Whole { prop: p, style: s.clone() }))
}

/// `interpolate-size: allow-keywords` (CSS Values 5, section 11): `auto` and a content keyword of `width` or
/// `height` are `calc-size(<keyword>, size)`, which has values between it and a length.
fn keyword_size(p: Prop, s: &ComputedStyle, v: Value) -> Value {
    if s.interpolate_size != InterpolateSize::AllowKeywords || !matches!(p, Prop::Width | Prop::Height | Prop::MinWidth | Prop::MinHeight | Prop::MaxWidth | Prop::MaxHeight | Prop::FlexBasis) {
        return v;
    }
    let basis = match v {
        Value::Size(Size::Auto) if matches!(p, Prop::MaxWidth | Prop::MaxHeight) => return Value::Size(Size::Auto),
        Value::Size(Size::Auto) => SizeBasis::Auto,
        Value::Size(Size::MinContent) => SizeBasis::MinContent,
        Value::Size(Size::MaxContent) => SizeBasis::MaxContent,
        Value::Size(Size::FitContent) => SizeBasis::FitContent,
        Value::Size(Size::Stretch) => SizeBasis::Stretch,
        other => return other,
    };
    Value::Size(Size::Calc(CalcSize { basis, ..CalcSize::AUTO }))
}

/// The value between two sizes of which one or two are `calc-size()`. A length is `calc-size(any, <length>)`. Two
/// values with different bases have no values between them.
fn calc_size_mix(a: &Size, b: &Size, t: f32) -> Option<Size> {
    let parts = |s: &Size| match s {
        Size::Lp(l) => Some((None, 0.0, l.clone())),
        Size::Calc(c) => Some((Some(c.basis), c.scale, c.add.clone())),
        _ => None,
    };
    let ((basis_a, scale_a, add_a), (basis_b, scale_b, add_b)) = (parts(a)?, parts(b)?);
    let basis = match (basis_a, basis_b) {
        (Some(x), Some(y)) if x != y => return None,
        (x, y) => x.or(y)?,
    };
    Some(Size::Calc(CalcSize { basis, scale: lerp(scale_a, scale_b, t), add: lp_mix(&add_a, &add_b, t)? }))
}

/// A field of `ComputedStyle` that has a `Value`.
trait Animate: Sized {
    /// The value of the field. `style` gives `currentColor`.
    fn value(&self, style: &ComputedStyle) -> Value;
    fn from_value(v: &Value) -> Option<Self>;
}

impl Animate for FontStretch {
    fn value(&self, _style: &ComputedStyle) -> Value {
        Value::Num(self.0)
    }
    fn from_value(v: &Value) -> Option<Self> {
        if let Value::Num(n) = v { Some(FontStretch(n.max(0.0))) } else { None }
    }
}

impl Animate for DecorThickness {
    fn value(&self, _style: &ComputedStyle) -> Value {
        Value::Size(match self {
            DecorThickness::Lp(l) => Size::Lp(l.clone()),
            _ => Size::Auto,
        })
    }
    fn from_value(v: &Value) -> Option<Self> {
        match v {
            Value::Size(Size::Lp(l)) => Some(DecorThickness::Lp(l.clone())),
            Value::Size(_) => Some(DecorThickness::Auto),
            _ => None,
        }
    }
}

macro_rules! animate_plain {
    ($t:ty, $var:ident) => {
        impl Animate for $t {
            fn value(&self, _style: &ComputedStyle) -> Value {
                Value::$var(self.clone())
            }
            fn from_value(v: &Value) -> Option<Self> {
                match v {
                    Value::$var(x) => Some(x.clone()),
                    _ => None,
                }
            }
        }
    };
}
animate_plain!(f32, Num);
animate_plain!(LP, Lp);
animate_plain!(Size, Size);
animate_plain!(Color, Color);
animate_plain!([LP; 2], Lp2);
animate_plain!([LP; 3], Lp3);
animate_plain!([f32; 2], Num2);
animate_plain!(Rc<[TransformOp<LP>]>, Transform);
animate_plain!(Visibility, Visibility);
animate_plain!(LineHeight, LineHeight);
animate_plain!(ShapeValue<LP>, Shape);
animate_plain!([ShapeValue<LP>; 2], Shapes);
animate_plain!(Curve, Corner);
animate_plain!(GapList<f32>, RuleWidths);
animate_plain!(RuleInset, RuleInset);

impl Animate for GapList<CssColor> {
    fn value(&self, style: &ComputedStyle) -> Value {
        Value::RuleColors(self.map(|c| c.resolve(style.color)))
    }
    fn from_value(v: &Value) -> Option<Self> {
        if let Value::RuleColors(list) = v { Some(list.map(|c| CssColor::Rgba(*c))) } else { None }
    }
}

animate_plain!(Layers<LP>, Positions);
animate_plain!(Layers<BgSize>, BgSizes);
animate_plain!(Rc<TrackList<LP>>, Tracks);
animate_plain!(Rc<[TrackSize<LP>]>, AutoTracks);
animate_plain!(FontTags, FontTags);

impl Animate for i32 {
    fn value(&self, _style: &ComputedStyle) -> Value {
        Value::Num(*self as f32)
    }
    fn from_value(v: &Value) -> Option<i32> {
        if let Value::Num(n) = v { Some(whole(*n)) } else { None }
    }
}

/// `font-weight`.
impl Animate for u16 {
    fn value(&self, _style: &ComputedStyle) -> Value {
        Value::Num(*self as f32)
    }
    fn from_value(v: &Value) -> Option<u16> {
        if let Value::Num(n) = v { Some(n.round().clamp(1.0, 1000.0) as u16) } else { None }
    }
}

/// `caret-color` and `accent-color`: a color, or `auto`, which has no values between it and a color.
impl Animate for Option<CssColor> {
    fn value(&self, style: &ComputedStyle) -> Value {
        self.as_ref().map_or(Value::Size(Size::Auto), |c| c.value(style))
    }
    fn from_value(v: &Value) -> Option<Option<CssColor>> {
        if matches!(v, Value::Size(Size::Auto)) { Some(None) } else { CssColor::from_value(v).map(Some) }
    }
}

/// The integer that is nearest to the value. The half goes up.
fn whole(n: f32) -> i32 {
    (n + 0.5).floor() as i32
}

/// `column-count` and `z-index`: an integer, or `auto`, which has no values between it and an integer.
impl Animate for Option<i32> {
    fn value(&self, _style: &ComputedStyle) -> Value {
        match self {
            Some(n) => Value::Num(*n as f32),
            None => Value::Size(Size::Auto),
        }
    }
    fn from_value(v: &Value) -> Option<Option<i32>> {
        match v {
            Value::Num(n) => Some(Some(whole(*n))),
            Value::Size(Size::Auto) => Some(None),
            _ => None,
        }
    }
}

/// `perspective`: a length, or `none`, which has no values between it and a length.
impl Animate for Option<f32> {
    fn value(&self, _style: &ComputedStyle) -> Value {
        self.map_or(Value::Size(Size::Auto), Value::Num)
    }
    fn from_value(v: &Value) -> Option<Option<f32>> {
        match v {
            Value::Num(n) => Some(Some(n.max(0.0))),
            Value::Size(Size::Auto) => Some(None),
            _ => None,
        }
    }
}

impl Animate for CssColor {
    fn value(&self, style: &ComputedStyle) -> Value {
        Value::Color(self.resolve(style.color))
    }
    fn from_value(v: &Value) -> Option<CssColor> {
        match v {
            Value::Color(c) => Some(CssColor::Rgba(*c)),
            _ => None,
        }
    }
}

impl Animate for Rc<[Shadow]> {
    fn value(&self, style: &ComputedStyle) -> Value {
        Value::Shadows(self.iter().map(|s| Shadow { color: CssColor::Rgba(s.color.resolve(style.color)), ..s.clone() }).collect())
    }
    fn from_value(v: &Value) -> Option<Rc<[Shadow]>> {
        match v {
            Value::Shadows(s) => Some(s.clone()),
            _ => None,
        }
    }
}

impl Animate for Rc<[FilterFn<f32>]> {
    fn value(&self, style: &ComputedStyle) -> Value {
        Value::Filters(
            self.iter()
                .map(|f| match f {
                    FilterFn::DropShadow(x, y, b, c) => FilterFn::DropShadow(*x, *y, *b, CssColor::Rgba(c.resolve(style.color))),
                    other => other.clone(),
                })
                .collect(),
        )
    }
    fn from_value(v: &Value) -> Option<Rc<[FilterFn<f32>]>> {
        match v {
            Value::Filters(f) => Some(f.clone()),
            _ => None,
        }
    }
}

impl Animate for SvgValue {
    fn value(&self, _style: &ComputedStyle) -> Value {
        Value::Svg(self.0.clone().unwrap_or_default())
    }
    fn from_value(v: &Value) -> Option<Self> {
        match v {
            Value::Svg(text) => Some(SvgValue(Some(text.clone()))),
            Value::Color(c) => Some(SvgValue(Some(format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, c.a as f32 / 255.0).into()))),
            _ => None,
        }
    }
}

impl Animate for OffsetPath {
    fn value(&self, _style: &ComputedStyle) -> Value {
        Value::Route(self.clone())
    }
    fn from_value(v: &Value) -> Option<Self> {
        match v {
            Value::Route(path) => Some(path.clone()),
            _ => None,
        }
    }
}

impl Animate for OffsetPosition {
    fn value(&self, _style: &ComputedStyle) -> Value {
        Value::Place(self.clone())
    }
    fn from_value(v: &Value) -> Option<Self> {
        match v {
            Value::Place(place) => Some(place.clone()),
            _ => None,
        }
    }
}

/// `offset-anchor`: a point, or `auto`, which has no values between it and a point.
impl Animate for Option<[LP; 2]> {
    fn value(&self, _style: &ComputedStyle) -> Value {
        self.clone().map_or(Value::Size(Size::Auto), Value::Lp2)
    }
    fn from_value(v: &Value) -> Option<Self> {
        match v {
            Value::Lp2(p) => Some(Some(p.clone())),
            Value::Size(Size::Auto) => Some(None),
            _ => None,
        }
    }
}

impl Animate for OffsetRotate {
    fn value(&self, _style: &ComputedStyle) -> Value {
        Value::OffsetRotate(*self)
    }
    fn from_value(v: &Value) -> Option<Self> {
        match v {
            Value::OffsetRotate(r) => Some(*r),
            _ => None,
        }
    }
}

/// A property of SVG without a declaration gets its initial value, and a color is a `Value::Color`.
fn svg_value(p: Prop, s: &ComputedStyle, v: Value) -> Value {
    let Value::Svg(text) = v else { return v };
    let text = match (&*text, p) {
        ("", Prop::Fill | Prop::StopColor | Prop::FloodColor) => Rc::from("black"),
        ("", Prop::Stroke | Prop::StrokeDasharray) => Rc::from("none"),
        ("", Prop::LightingColor) => Rc::from("white"),
        ("", Prop::StrokeDashoffset | Prop::Cx | Prop::Cy | Prop::X | Prop::Y | Prop::R) => Rc::from("0"),
        ("", Prop::Rx | Prop::Ry) => Rc::from("auto"),
        ("", Prop::D) => Rc::from("none"),
        ("", Prop::StrokeMiterlimit) => Rc::from("4"),
        ("", _) => Rc::from("1"),
        _ => text,
    };
    if matches!(p, Prop::Fill | Prop::Stroke | Prop::StopColor | Prop::FloodColor | Prop::LightingColor) {
        match crate::svg::style::parse_color(&text) {
            Some(CssColor::Rgba(c)) => return Value::Color(c),
            Some(CssColor::Current) => return Value::Color(s.color),
            _ => {}
        }
    }
    Value::Svg(text)
}

macro_rules! animatable {
    ($($prop:ident => $($field:ident).+ $([$part:literal])?,)*) => {
        /// The properties that have a `Value`. A transition is possible only for them.
        pub(crate) const ANIMATABLE: &[Prop] = &[$(Prop::$prop),*];

        /// The value of a property in a style, or `None` for a property that is not in `ANIMATABLE`.
        pub(crate) fn get(p: Prop, s: &ComputedStyle) -> Option<Value> {
            let v = match p {
                $(Prop::$prop => s.$($field).+ $([$part])?.value(s),)*
                _ => return None,
            };
            Some(svg_value(p, s, keyword_size(p, s, v)))
        }

        fn set_field(p: Prop, s: &mut ComputedStyle, v: &Value) {
            match p {
                $(Prop::$prop => if let Some(x) = Animate::from_value(v) { s.$($field).+ $([$part])? = x; },)*
                _ => {}
            }
        }
    };
}

animatable! {
    Opacity => opacity,
    Width => width,
    Height => height,
    MinWidth => min_width,
    MinHeight => min_height,
    MaxWidth => max_width,
    MaxHeight => max_height,
    Top => top,
    Right => right,
    Bottom => bottom,
    Left => left,
    MarginTop => margin_top,
    MarginRight => margin_right,
    MarginBottom => margin_bottom,
    MarginLeft => margin_left,
    PaddingTop => padding_top,
    PaddingRight => padding_right,
    PaddingBottom => padding_bottom,
    PaddingLeft => padding_left,
    BorderTopWidth => border_top_width,
    BorderRightWidth => border_right_width,
    BorderBottomWidth => border_bottom_width,
    BorderLeftWidth => border_left_width,
    BorderTopColor => border_top_color,
    BorderRightColor => border_right_color,
    BorderBottomColor => border_bottom_color,
    BorderLeftColor => border_left_color,
    BorderTopLeftRadius => border_top_left_radius,
    BorderTopRightRadius => border_top_right_radius,
    BorderBottomRightRadius => border_bottom_right_radius,
    BorderBottomLeftRadius => border_bottom_left_radius,
    BackgroundColor => background_color,
    BackgroundPositionX => background_position_x,
    BackgroundPositionY => background_position_y,
    BackgroundSize => background_size,
    MaskPositionX => mask_position_x,
    MaskPositionY => mask_position_y,
    MaskSize => mask_size,
    GridTemplateColumns => grid_template_columns,
    GridTemplateRows => grid_template_rows,
    GridAutoColumns => grid_auto_columns,
    GridAutoRows => grid_auto_rows,
    Order => order,
    ZIndex => z_index,
    ReadingOrder => reading_order,
    CaretColor => inherited.text.caret_color,
    AccentColor => inherited.accent_color,
    FontWeight => font_weight,
    FontVariationSettings => inherited.font.variations,
    FloodColor => svg.flood_color,
    FloodOpacity => svg.flood_opacity,
    LightingColor => svg.lighting_color,
    OutlineColor => outline_color,
    OutlineWidth => outline_width,
    OutlineOffset => outline_offset,
    TextDecorationColor => text_decoration_color,
    TextEmphasisColor => inherited.text.emphasis_color,
    TextStrokeColor => inherited.text.stroke_color,
    TextFillColor => inherited.text_fill_color,
    FlexGrow => flex_grow,
    FlexShrink => flex_shrink,
    FlexBasis => flex_basis,
    RowGap => row_gap,
    ColumnGap => column_gap,
    ColumnCount => column_count,
    ColumnWidth => column_width,
    ColumnHeight => column_height,
    ColumnRuleColor => rules.column.color,
    ColumnRuleWidth => rules.column.width,
    ColumnRuleInsetCapStart => rules.column.cap_start,
    ColumnRuleInsetCapEnd => rules.column.cap_end,
    ColumnRuleInsetJunctionStart => rules.column.junction_start,
    ColumnRuleInsetJunctionEnd => rules.column.junction_end,
    RowRuleColor => rules.row.color,
    RowRuleWidth => rules.row.width,
    RowRuleInsetCapStart => rules.row.cap_start,
    RowRuleInsetCapEnd => rules.row.cap_end,
    RowRuleInsetJunctionStart => rules.row.junction_start,
    RowRuleInsetJunctionEnd => rules.row.junction_end,
    BoxShadow => box_shadow,
    TextShadow => text_shadow,
    Filter => filter,
    ClipPath => clip_path,
    ShapeOutside => shape_outside,
    ShapeMargin => shape_margin,
    ShapeImageThreshold => shape_image_threshold,
    BackdropFilter => backdrop_filter,
    Transform => transform,
    TransformOrigin => transform_origin,
    Translate => translate,
    Rotate => rotate,
    Scale => scale,
    Perspective => perspective,
    PerspectiveOrigin => perspective_origin,
    OffsetPath => motion.path,
    OffsetDistance => motion.distance,
    OffsetRotate => motion.rotate,
    OffsetAnchor => motion.anchor,
    OffsetPosition => motion.position,
    ObjectPosition => object_position,
    ObjectViewBox => object_view_box,
    CornerTopLeftShape => edge.top_left,
    CornerTopRightShape => edge.top_right,
    CornerBottomRightShape => edge.bottom_right,
    CornerBottomLeftShape => edge.bottom_left,
    BorderShape => edge.border,
    ScrollPaddingTop => scroll_padding_top,
    ScrollPaddingRight => scroll_padding_right,
    ScrollPaddingBottom => scroll_padding_bottom,
    ScrollPaddingLeft => scroll_padding_left,
    ScrollMarginTop => scroll_margin_top,
    ScrollMarginRight => scroll_margin_right,
    ScrollMarginBottom => scroll_margin_bottom,
    ScrollMarginLeft => scroll_margin_left,
    Color => color,
    FontSize => font_size,
    LineHeight => line_height,
    LetterSpacing => letter_spacing,
    WordSpacing => word_spacing,
    FontStretch => inherited.font.stretch,
    TextIndent => inherited.text.indent.length,
    TextDecorationThickness => text_decoration_thickness,
    TextUnderlineOffset => inherited.text.underline_offset,
    BorderSpacingX => border_spacing[0],
    BorderSpacingY => border_spacing[1],
    Visibility => visibility,
    Fill => inherited.fill,
    Stroke => inherited.stroke,
    FillOpacity => inherited.fill_opacity,
    StrokeOpacity => inherited.stroke_opacity,
    StrokeWidth => inherited.stroke_width,
    StrokeMiterlimit => inherited.stroke_miterlimit,
    StrokeDasharray => inherited.stroke_dasharray,
    StrokeDashoffset => inherited.stroke_dashoffset,
    Cx => rarer.svg.cx,
    Cy => rarer.svg.cy,
    X => rarer.svg.x,
    Y => rarer.svg.y,
    R => rarer.svg.r,
    Rx => rarer.svg.rx,
    Ry => rarer.svg.ry,
    D => rarer.svg.d,
    StopColor => stop_color,
    StopOpacity => stop_opacity,
}

/// True for a property whose value is not negative. A timing function can give a value outside of the two ends.
fn non_negative(p: Prop) -> bool {
    use Prop as P;
    matches!(
        p,
        P::Width | P::Height | P::MinWidth | P::MinHeight | P::MaxWidth | P::MaxHeight | P::PaddingTop | P::PaddingRight
            | P::PaddingBottom | P::PaddingLeft | P::BorderTopWidth | P::BorderRightWidth | P::BorderBottomWidth
            | P::BorderLeftWidth | P::BorderTopLeftRadius | P::BorderTopRightRadius | P::BorderBottomRightRadius
            | P::BorderBottomLeftRadius | P::OutlineWidth | P::FontSize | P::FlexGrow | P::FlexShrink | P::FlexBasis
            | P::RowGap | P::ColumnGap | P::ColumnWidth | P::ColumnHeight | P::ColumnRuleWidth | P::RowRuleWidth
    )
}

fn set(p: Prop, s: &mut ComputedStyle, v: &Value) {
    s.quirk.declare(p, false);
    if let Value::Discrete(w) = v {
        if w.prop == p {
            p.copy(s, &w.style);
        }
    } else if let (Prop::ColumnCount, Value::Num(n)) = (p, v) {
        set_field(p, s, &Value::Num(n.max(1.0)));
    } else if non_negative(p) {
        let lp = |l: LP| if !l.has_percent() { LP::px(l.px.max(0.0)) } else { l };
        let v = match v {
            Value::Num(n) => Value::Num(n.max(0.0)),
            Value::RuleWidths(list) => Value::RuleWidths(list.map(|n| n.max(0.0))),
            Value::Lp(l) => Value::Lp(lp(l.clone())),
            Value::Size(Size::Lp(l)) => Value::Size(Size::Lp(lp(l.clone()))),
            // The end of a transition to a keyword is the keyword.
            Value::Size(Size::Calc(c)) => Value::Size(c.clone().simple()),
            Value::Lp2(pair) => Value::Lp2(pair.clone().map(lp)),
            other => other.clone(),
        };
        set_field(p, s, &v);
    } else {
        set_field(p, s, v);
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub(crate) fn lp_mix(a: &LP, b: &LP, t: f32) -> Option<LP> {
    if a.is_linear() && b.is_linear() {
        let (px, percent) = (lerp(a.px, b.px, t), lerp(a.percent, b.percent, t));
        return Some(if a.has_percent() || b.has_percent() { LP::based(px, percent) } else { LP::new(px, percent) });
    }
    if a.is_normal() || b.is_normal() { None } else { crate::css::math::combine(a, 1.0 - t, b, t) }
}

pub(crate) fn color_mix(a: Color, b: Color, t: f32) -> Color {
    // The colors are interpolated with the alpha multiplied in.
    let (aa, ba) = (a.a as f32 / 255.0, b.a as f32 / 255.0);
    let alpha = lerp(aa, ba, t);
    if alpha <= 0.0 {
        return Color::TRANSPARENT;
    }
    let channel = |x: u8, y: u8| (lerp(x as f32 * aa, y as f32 * ba, t) / alpha).round().clamp(0.0, 255.0) as u8;
    Color { r: channel(a.r, b.r), g: channel(a.g, b.g), b: channel(a.b, b.b), a: (alpha * 255.0).round().clamp(0.0, 255.0) as u8 }
}

/// `a * x + b * y` for two lists of lengths or of numbers of SVG. The lists repeat up to the same length, as the list of
/// dashes does (SVG 2, section 13.5.6). `None`: a text is not such a list.
fn svg_sum(a: &str, b: &str, x: f32, y: f32) -> Option<Value> {
    use crate::svg::style::{parse_len, Len};
    let list = |text: &str| -> Option<Vec<(f32, f32)>> {
        let one = |item: &str| match parse_len(item)? {
            Len::Px(px) => Some((0.0, px)),
            Len::Percent(p) => Some((p, 0.0)),
            Len::Sum(p, px) => Some((p, px)),
            Len::Em(_) => None,
        };
        // A list can have spaces between its items, and a `calc()` has spaces in it.
        if text.contains('(') {
            return text.split(", ").take(1001).map(one).collect();
        }
        text.split([',', ' ']).filter(|t| !t.is_empty()).take(1001).map(one).collect()
    };
    let (la, lb) = (list(a)?, list(b)?);
    if la.is_empty() || lb.is_empty() {
        return None;
    }
    let (mut n, mut rest) = (la.len(), lb.len());
    while rest != 0 {
        (n, rest) = (rest, n % rest);
    }
    let length = la.len() / n * lb.len();
    if length > 1000 {
        return None;
    }
    let unit = if a.ends_with(|c: char| c.is_ascii_digit()) && b.ends_with(|c: char| c.is_ascii_digit()) { "" } else { "px" };
    let percent = a.contains('%') || b.contains('%');
    let sum = |i: usize| {
        let (a, b) = (la[i % la.len()], lb[i % lb.len()]);
        let (p, px) = (a.0 * x + b.0 * y, a.1 * x + b.1 * y);
        match (percent, px == 0.0) {
            (false, _) => format!("{px}{unit}"),
            (_, true) => format!("{p}%"),
            _ => format!("calc({p}% {} {}px)", if px < 0.0 { '-' } else { '+' }, px.abs()),
        }
    };
    Some(Value::Svg((0..length).map(sum).collect::<Vec<_>>().join(", ").into()))
}

/// The value between `a` and `b` at `t`, or `None` if the two values have no values between them.
fn interpolate(a: &Value, b: &Value, t: f32) -> Option<Value> {
    Some(match (a, b) {
        (Value::Num(x), Value::Num(y)) => Value::Num(lerp(*x, *y, t)),
        (Value::OffsetRotate(x), Value::OffsetRotate(y)) if x.auto == y.auto => Value::OffsetRotate(OffsetRotate { angle: lerp(x.angle, y.angle, t), ..*x }),
        (Value::Lp(x), Value::Lp(y)) => Value::Lp(lp_mix(x, y, t)?),
        (Value::Size(Size::Lp(x)), Value::Size(Size::Lp(y))) => Value::Size(Size::Lp(lp_mix(x, y, t)?)),
        (Value::Size(x), Value::Size(y)) => Value::Size(calc_size_mix(x, y, t)?),
        (Value::Color(x), Value::Color(y)) => Value::Color(color_mix(*x, *y, t)),
        (Value::Lp2(x), Value::Lp2(y)) => Value::Lp2([lp_mix(&x[0], &y[0], t)?, lp_mix(&x[1], &y[1], t)?]),
        (Value::Lp3(x), Value::Lp3(y)) => Value::Lp3([lp_mix(&x[0], &y[0], t)?, lp_mix(&x[1], &y[1], t)?, lp_mix(&x[2], &y[2], t)?]),
        (Value::Num2(x), Value::Num2(y)) => Value::Num2([lerp(x[0], y[0], t), lerp(x[1], y[1], t)]),
        (Value::Transform(x), Value::Transform(y)) => Value::Transform(transform_mix(x, y, t)?),
        (Value::Shadows(x), Value::Shadows(y)) => Value::Shadows(shadows_mix(x, y, t)?),
        (Value::Filters(x), Value::Filters(y)) => Value::Filters(filters_mix(x, y, t)?),
        (Value::Positions(x), Value::Positions(y)) => Value::Positions(layers_mix(x, y, |x, y| lp_mix(x, y, t))?),
        (Value::BgSizes(x), Value::BgSizes(y)) => Value::BgSizes(layers_mix(x, y, |x, y| bg_size_mix(x, y, t))?),
        (Value::Tracks(x), Value::Tracks(y)) => Value::Tracks(Rc::new(tracks_mix(x, y, t)?)),
        (Value::AutoTracks(x), Value::AutoTracks(y)) if x.len() == y.len() => {
            Value::AutoTracks(x.iter().zip(y.iter()).map(|(x, y)| track_mix(x, y, t)).collect::<Option<_>>()?)
        }
        (Value::FontTags(x), Value::FontTags(y)) => {
            // The two lists need the same axes.
            let axis = |(a, b): (&FontTag, &FontTag)| (a.0 == b.0).then(|| (a.0, lerp(a.1, b.1, t)));
            let (x, y) = (x.list(), y.list());
            if x.len() != y.len() || x.is_empty() {
                return None;
            }
            Value::FontTags(FontTags(Some(x.iter().zip(y).map(axis).collect::<Option<_>>()?)))
        },
        (Value::Shape(x), Value::Shape(y)) => Value::Shape(crate::shape::mix(x, y, t, &|a, b| lp_mix(a, b, t))?),
        (Value::Shapes([a, b]), Value::Shapes([c, d])) if b.is_some() == d.is_some() => {
            let one = |a, b| crate::shape::mix(a, b, t, &|a, b| lp_mix(a, b, t));
            Value::Shapes([one(a, c)?, if b.is_some() { one(b, d)? } else { None }])
        }
        (Value::RuleWidths(x), Value::RuleWidths(y)) => Value::RuleWidths(x.mix(y, |x, y| Some(lerp(*x, *y, t)))?),
        (Value::RuleColors(x), Value::RuleColors(y)) => Value::RuleColors(x.mix(y, |x, y| Some(color_mix(*x, *y, t)))?),
        (Value::RuleInset(RuleInset(Some(x))), Value::RuleInset(RuleInset(Some(y)))) => Value::RuleInset(RuleInset(Some(lp_mix(x, y, t)?))),
        (Value::Corner(x), Value::Corner(y)) => Value::Corner(x.mix(*y, t)),
        (Value::LineHeight(LineHeight::Number(x)), Value::LineHeight(LineHeight::Number(y))) => Value::LineHeight(LineHeight::Number(lerp(*x, *y, t))),
        (Value::LineHeight(LineHeight::Px(x)), Value::LineHeight(LineHeight::Px(y))) => Value::LineHeight(LineHeight::Px(lerp(*x, *y, t))),
        (Value::Custom(x), Value::Custom(y)) => {
            let value = x.value.as_ref()?.mix(y.value.as_ref()?, t)?;
            Value::Custom(CustomValue::new(value, x, y))
        }
        (Value::Route(OffsetPath(Some(x))), Value::Route(OffsetPath(Some(y)))) => Value::Route(OffsetPath(Some(x.mix(y, t, &|a, b| lp_mix(a, b, t))?))),
        (Value::Place(OffsetPosition::At(x)), Value::Place(OffsetPosition::At(y))) => Value::Place(OffsetPosition::At([lp_mix(&x[0], &y[0], t)?, lp_mix(&x[1], &y[1], t)?])),
        (Value::Svg(x), Value::Svg(y)) => svg_sum(x, y, 1.0 - t, t).or_else(|| Some(Value::Svg(crate::svg::path::text_between(x, y, t)?.into())))?,
        // `visibility`: the box is visible for the full time when one end is `visible`.
        (Value::Visibility(x), Value::Visibility(y)) if *x == Visibility::Visible || *y == Visibility::Visible => {
            Value::Visibility(if t <= 0.0 {
                *x
            } else if t >= 1.0 {
                *y
            } else {
                Visibility::Visible
            })
        }
        _ => return None,
    })
}

/// True if the value of `display` or of `content-visibility` hides the content.
fn hides(p: Prop, s: &ComputedStyle) -> bool {
    match p {
        Prop::Display => s.display == Display::None,
        Prop::ContentVisibility => s.content_visibility == ContentVisibility::Hidden,
        Prop::Overlay => s.overlay == Overlay::None,
        _ => false,
    }
}

/// The value at `t`. Two values without values between them change at the middle. `display` is the exception
/// (CSS Display 4, section 2.9): between `none` and another value, the box shows for the full time.
fn mix(a: &Value, b: &Value, t: f32) -> Value {
    if let (Value::Discrete(x), Value::Discrete(y)) = (a, b) {
        let (from_none, to_none) = (hides(x.prop, &x.style), hides(y.prop, &y.style));
        if x.prop == y.prop && from_none != to_none {
            let shown = if from_none { b } else { a };
            return if t <= 0.0 {
                a.clone()
            } else if t >= 1.0 {
                b.clone()
            } else {
                shown.clone()
            };
        }
    }
    interpolate(a, b, t).unwrap_or_else(|| if t < 0.5 { a.clone() } else { b.clone() })
}

/// The largest number of layers between two lists. The lists of the keyframes of a page can have any length.
const MAX_LAYERS: usize = 1000;

/// The layers between two lists. The lists repeat up to the least common multiple of their lengths.
fn layers_mix<T>(a: &Layers<T>, b: &Layers<T>, mix: impl Fn(&T, &T) -> Option<T>) -> Option<Layers<T>> {
    let (n, m) = (a.0.len(), b.0.len());
    let count = (1..=m).map(|k| n * k).find(|c| c % m == 0)?;
    if count > MAX_LAYERS.max(n).max(m) {
        return None;
    }
    (0..count).map(|i| mix(a.get(i), b.get(i))).collect::<Option<_>>().map(Layers)
}

fn bg_size_mix(a: &BgSize, b: &BgSize, t: f32) -> Option<BgSize> {
    let side = |a: &Size, b: &Size| match (a, b) {
        (Size::Lp(a), Size::Lp(b)) => lp_mix(a, b, t).map(|l| Size::Lp(if l.has_percent() { l } else { LP::px(l.px.max(0.0)) })),
        (a, b) => (a == b).then(|| a.clone()),
    };
    match (a, b) {
        (BgSize::Explicit(w, h), BgSize::Explicit(x, y)) => Some(BgSize::Explicit(side(w, x)?, side(h, y)?)),
        (a, b) => (a == b).then(|| a.clone()),
    }
}

/// The track lists between two lists (CSS Grid 2, section 7.2.6): each pair of tracks and each pair of line names has
/// its own value. The lists need the same number of tracks, and no automatic `repeat()`.
fn tracks_mix(a: &TrackList<LP>, b: &TrackList<LP>, t: f32) -> Option<TrackList<LP>> {
    let entry = |(a, b): (&TrackEntry<LP>, &TrackEntry<LP>)| match (a, b) {
        (TrackEntry::Track(a), TrackEntry::Track(b)) => track_mix(a, b, t).map(TrackEntry::Track),
        (TrackEntry::Names(_), TrackEntry::Names(_)) => Some(if t < 0.5 { a.clone() } else { b.clone() }),
        _ => None,
    };
    (a.len() == b.len()).then(|| a.iter().zip(b).map(entry).collect())?
}

fn track_mix(a: &TrackSize<LP>, b: &TrackSize<LP>, t: f32) -> Option<TrackSize<LP>> {
    let side = |a: &Breadth<LP>, b: &Breadth<LP>| match (a, b) {
        (Breadth::Len(a), Breadth::Len(b)) => lp_mix(a, b, t).map(Breadth::Len),
        (Breadth::FitContent(a), Breadth::FitContent(b)) => lp_mix(a, b, t).map(Breadth::FitContent),
        (Breadth::Fr(a), Breadth::Fr(b)) => Some(Breadth::Fr(lerp(*a, *b, t).max(0.0))),
        (a, b) => Some(if t < 0.5 { a.clone() } else { b.clone() }),
    };
    Some(TrackSize { min: side(&a.min, &b.min)?, max: side(&a.max, &b.max)? })
}

fn shadows_mix(a: &[Shadow], b: &[Shadow], t: f32) -> Option<Rc<[Shadow]>> {
    let clear = |other: &Shadow| Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, color: CssColor::Rgba(Color::TRANSPARENT), inset: other.inset };
    let mut out = Vec::new();
    for i in 0..a.len().max(b.len()) {
        // The shorter list gets shadows that show nothing.
        let (x, y) = match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) => (x.clone(), y.clone()),
            (Some(x), None) => (x.clone(), clear(x)),
            (None, Some(y)) => (clear(y), y.clone()),
            (None, None) => break,
        };
        if x.inset != y.inset {
            return None;
        }
        let color = color_mix(x.color.resolve(Color::BLACK), y.color.resolve(Color::BLACK), t);
        out.push(Shadow {
            x: lerp(x.x, y.x, t),
            y: lerp(x.y, y.y, t),
            blur: lerp(x.blur, y.blur, t).max(0.0),
            spread: lerp(x.spread, y.spread, t),
            color: CssColor::Rgba(color),
            inset: x.inset,
        });
    }
    Some(out.into())
}

// ---- Filters ----

/// The function with the initial value for interpolation of each argument (Filter Effects 1, section 5).
fn filter_identity(f: &FilterFn<f32>) -> Option<FilterFn<f32>> {
    Some(match f {
        FilterFn::Blur(_) => FilterFn::Blur(0.0),
        FilterFn::Brightness(_) => FilterFn::Brightness(1.0),
        FilterFn::Contrast(_) => FilterFn::Contrast(1.0),
        FilterFn::Grayscale(_) => FilterFn::Grayscale(0.0),
        FilterFn::HueRotate(_) => FilterFn::HueRotate(0.0),
        FilterFn::Invert(_) => FilterFn::Invert(0.0),
        FilterFn::Opacity(_) => FilterFn::Opacity(1.0),
        FilterFn::Saturate(_) => FilterFn::Saturate(1.0),
        FilterFn::Sepia(_) => FilterFn::Sepia(0.0),
        FilterFn::DropShadow(..) => FilterFn::DropShadow(0.0, 0.0, 0.0, CssColor::Rgba(Color::TRANSPARENT)),
        FilterFn::Url(_) => return None,
    })
}

/// The list between two filter lists (Filter Effects 1, section 14.1). The functions of the two lists must be
/// the same, in the same order. The shorter list (also `none`) gets the missing functions with their initial
/// values. A list with `url()` has no values between it and another list.
fn filters_mix(a: &[FilterFn<f32>], b: &[FilterFn<f32>], t: f32) -> Option<Rc<[FilterFn<f32>]>> {
    use FilterFn as F;
    let mut out = Vec::new();
    for i in 0..a.len().max(b.len()) {
        let (x, y) = match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) => (x.clone(), y.clone()),
            (Some(x), None) => (x.clone(), filter_identity(x)?),
            (None, Some(y)) => (filter_identity(y)?, y.clone()),
            (None, None) => break,
        };
        // The amounts stay not negative: a timing function can give a value outside of the two ends.
        let amount = |p: f32, q: f32| lerp(p, q, t).max(0.0);
        let unit = |p: f32, q: f32| lerp(p, q, t).clamp(0.0, 1.0);
        out.push(match (x, y) {
            (F::Blur(p), F::Blur(q)) => F::Blur(amount(p, q)),
            (F::Brightness(p), F::Brightness(q)) => F::Brightness(amount(p, q)),
            (F::Contrast(p), F::Contrast(q)) => F::Contrast(amount(p, q)),
            (F::Grayscale(p), F::Grayscale(q)) => F::Grayscale(unit(p, q)),
            (F::HueRotate(p), F::HueRotate(q)) => F::HueRotate(lerp(p, q, t)),
            (F::Invert(p), F::Invert(q)) => F::Invert(unit(p, q)),
            (F::Opacity(p), F::Opacity(q)) => F::Opacity(unit(p, q)),
            (F::Saturate(p), F::Saturate(q)) => F::Saturate(amount(p, q)),
            (F::Sepia(p), F::Sepia(q)) => F::Sepia(unit(p, q)),
            (F::DropShadow(x1, y1, b1, c1), F::DropShadow(x2, y2, b2, c2)) => F::DropShadow(
                lerp(x1, x2, t),
                lerp(y1, y2, t),
                amount(b1, b2),
                CssColor::Rgba(color_mix(c1.resolve(Color::BLACK), c2.resolve(Color::BLACK), t)),
            ),
            _ => return None,
        });
    }
    Some(out.into())
}

// ---- Transforms ----

type Op = TransformOp<LP>;

fn identity_of(op: &Op) -> Op {
    match op {
        Op::Translate(..) => Op::Translate(LP::ZERO, LP::ZERO),
        Op::Scale(..) => Op::Scale(1.0, 1.0),
        Op::Rotate(_) => Op::Rotate(0.0),
        Op::Skew(..) => Op::Skew(0.0, 0.0),
        Op::Matrix(_) => Op::Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        Op::Translate3(..) => Op::Translate3(LP::ZERO, LP::ZERO, LP::ZERO),
        Op::Scale3(_) => Op::Scale3([1.0; 3]),
        Op::Rotate3(axis, _) => Op::Rotate3(*axis, 0.0),
        Op::Matrix3(_) => Op::Matrix3(Box::new(Matrix4::IDENTITY.0.map(|v| v as f32))),
        Op::Perspective(_) => Op::Perspective(None),
    }
}

/// The two functions as functions of three dimensions, if one of them is one.
fn same_space(x: Op, y: Op) -> (Op, Op) {
    if x.is_3d() == y.is_3d() {
        return (x, y);
    }
    let up = |op: Op| match op {
        Op::Translate(x, y) => Op::Translate3(x, y, LP::ZERO),
        Op::Scale(x, y) => Op::Scale3([x, y, 1.0]),
        Op::Rotate(a) => Op::Rotate3([0.0, 0.0, 1.0], a),
        Op::Matrix(m) => Op::Matrix3(Box::new(Matrix4::from_2d(m).0.map(|v| v as f32))),
        other => other,
    };
    (up(x), up(y))
}

/// The rotation between two rotations (CSS Transforms 2, section 12.2): the angles with the same axis, or the
/// short way between the two rotations.
fn rotation_mix(a: ([f32; 3], f32), b: ([f32; 3], f32), t: f32) -> ([f32; 3], f32) {
    let unit = |v: [f32; 3]| {
        let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.map(|x| x / length.max(f32::MIN_POSITIVE))
    };
    let (ua, ub) = (unit(a.0), unit(b.0));
    let same = ua.iter().zip(ub).all(|(x, y)| (x - y).abs() < 1e-5);
    if same || b.1 == 0.0 {
        return (a.0, lerp(a.1, b.1, t));
    }
    if a.1 == 0.0 {
        return (b.0, lerp(a.1, b.1, t));
    }
    let turn = |(axis, angle)| Quaternion::of(axis, angle).or(Quaternion::of([0.0, 0.0, 1.0], 0.0));
    match (turn(a), turn(b)) {
        (Some(x), Some(y)) => x.slerp(y, t.into()).axis_angle(),
        _ => a,
    }
}

/// The distance between two distances of `perspective()`: the matrices have the inverse of the distance.
fn perspective_mix(a: Option<LP>, b: Option<LP>, t: f32) -> Option<LP> {
    let inverse = |d: Option<LP>| d.map_or(0.0, |d| 1.0 / d.px.max(1.0));
    let v = lerp(inverse(a), inverse(b), t);
    (v > 0.0).then(|| LP::px(1.0 / v))
}

/// The list between two `transform` lists. Two lists with the same functions are interpolated function by
/// function; a shorter list gets identity functions. Other lists become matrices.
fn transform_mix(a: &[Op], b: &[Op], t: f32) -> Option<Rc<[Op]>> {
    let pairs = || -> Option<Vec<Op>> {
        let mut out = Vec::new();
        for i in 0..a.len().max(b.len()) {
            let (x, y) = match (a.get(i), b.get(i)) {
                (Some(x), Some(y)) => (x.clone(), y.clone()),
                (Some(x), None) => (x.clone(), identity_of(x)),
                (None, Some(y)) => (identity_of(y), y.clone()),
                (None, None) => break,
            };
            let mixed = match same_space(x, y) {
                (Op::Translate(ax, ay), Op::Translate(bx, by)) => Op::Translate(lp_mix(&ax, &bx, t)?, lp_mix(&ay, &by, t)?),
                (Op::Scale(ax, ay), Op::Scale(bx, by)) => Op::Scale(lerp(ax, bx, t), lerp(ay, by, t)),
                (Op::Rotate(x), Op::Rotate(y)) => Op::Rotate(lerp(x, y, t)),
                (Op::Skew(ax, ay), Op::Skew(bx, by)) => Op::Skew(lerp(ax, bx, t), lerp(ay, by, t)),
                (Op::Matrix(x), Op::Matrix(y)) => Op::Matrix(matrix_mix(x, y, t)),
                (Op::Translate3(ax, ay, az), Op::Translate3(bx, by, bz)) => Op::Translate3(lp_mix(&ax, &bx, t)?, lp_mix(&ay, &by, t)?, lp_mix(&az, &bz, t)?),
                (Op::Scale3(x), Op::Scale3(y)) => Op::Scale3(std::array::from_fn(|i| lerp(x[i], y[i], t))),
                (Op::Rotate3(x, a), Op::Rotate3(y, b)) => {
                    let (axis, angle) = rotation_mix((x, a), (y, b), t);
                    Op::Rotate3(axis, angle)
                }
                (Op::Perspective(x), Op::Perspective(y)) => Op::Perspective(perspective_mix(x, y, t)),
                (x @ Op::Matrix3(_), y @ Op::Matrix3(_)) => mix_3d(&[x], &[y], t)?,
                _ => return None,
            };
            out.push(mixed.simple());
        }
        Some(out)
    };
    if let Some(list) = pairs() {
        return Some(list.into());
    }
    if a.iter().chain(b).any(Op::is_3d) {
        return Some(Rc::from(vec![mix_3d(a, b, t)?]));
    }
    Some(Rc::from(vec![Op::Matrix(matrix_mix(list_matrix(a)?, list_matrix(b)?, t))]))
}

/// The matrix between the matrices of two lists, or `None` if a list has a percentage or no inverse.
fn mix_3d(a: &[Op], b: &[Op], t: f32) -> Option<Op> {
    let percent = |op: &Op| matches!(op, Op::Translate(x, y) | Op::Translate3(x, y, _) if x.percent != 0.0 || y.percent != 0.0);
    if a.iter().chain(b).any(percent) {
        return None;
    }
    let m = Matrix4::of_list(a, (0.0, 0.0)).mix(&Matrix4::of_list(b, (0.0, 0.0)), t.into())?;
    Some(Op::Matrix3(Box::new(m.0.map(|v| v as f32))).simple())
}

/// The matrix between two computed values of `transform`: the name of the function and its numbers.
pub(crate) fn transform_text_mix(a: &str, b: &str, t: f32) -> Option<(&'static str, Vec<f32>)> {
    let list = |text: &str| -> Option<Vec<Op>> {
        let mut out = Vec::new();
        crate::css::properties::parse_property_text("transform", text, &mut out).ok()?;
        let mut style = ComputedStyle::initial();
        let (p, PValue::Value(sv)) = out.pop()? else { return None };
        p.apply(&mut style, &sv, &Ctx::new(16.0, 16.0, 0.0, 0.0));
        Some(style.transform.to_vec())
    };
    let (a, b) = (list(a)?, list(b)?);
    if a.iter().chain(&b).any(Op::is_3d) {
        return Some(match mix_3d(&a, &b, t)? {
            Op::Matrix3(m) => ("matrix3d", m.to_vec()),
            flat => ("matrix", list_matrix(&[flat])?.to_vec()),
        });
    }
    Some(("matrix", matrix_mix(list_matrix(&a)?, list_matrix(&b)?, t).to_vec()))
}

/// The matrix of a list of functions of two dimensions, or `None` if a translation has a percentage: its length
/// needs the box.
pub(crate) fn list_matrix(ops: &[Op]) -> Option<[f32; 6]> {
    let mul = |a: [f32; 6], b: [f32; 6]| {
        [
            a[0] * b[0] + a[2] * b[1],
            a[1] * b[0] + a[3] * b[1],
            a[0] * b[2] + a[2] * b[3],
            a[1] * b[2] + a[3] * b[3],
            a[0] * b[4] + a[2] * b[5] + a[4],
            a[1] * b[4] + a[3] * b[5] + a[5],
        ]
    };
    let mut m = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    for op in ops {
        let next = match op {
            Op::Translate(x, y) if x.percent == 0.0 && y.percent == 0.0 => [1.0, 0.0, 0.0, 1.0, x.px, y.px],
            Op::Translate(..) => return None,
            Op::Scale(x, y) => [*x, 0.0, 0.0, *y, 0.0, 0.0],
            Op::Rotate(deg) => {
                let (s, c) = deg.to_radians().sin_cos();
                [c, s, -s, c, 0.0, 0.0]
            }
            Op::Skew(x, y) => [1.0, y.to_radians().tan(), x.to_radians().tan(), 1.0, 0.0, 0.0],
            Op::Matrix(m) => *m,
            Op::Translate3(..) | Op::Scale3(_) | Op::Rotate3(..) | Op::Matrix3(_) | Op::Perspective(_) => return None,
        };
        m = mul(m, next);
    }
    Some(m)
}

/// The matrix between two matrices. Each matrix is a rotation, then a shear on x, then a scale; the parts are
/// interpolated, and the rotation takes the short way.
fn matrix_mix(a: [f32; 6], b: [f32; 6], t: f32) -> [f32; 6] {
    // The parts: the angle, the scale on x, the scale on y, and the shear.
    let parts = |m: [f32; 6]| {
        let angle = m[1].atan2(m[0]);
        let (s, c) = angle.sin_cos();
        let sx = m[0].hypot(m[1]);
        let sy = -s * m[2] + c * m[3];
        let shear = if sy != 0.0 { (c * m[2] + s * m[3]) / sy } else { 0.0 };
        (angle, sx, sy, shear)
    };
    let (a_angle, a_sx, a_sy, a_shear) = parts(a);
    let (b_angle, b_sx, b_sy, b_shear) = parts(b);
    let turn = std::f32::consts::TAU;
    let delta = (b_angle - a_angle + turn / 2.0).rem_euclid(turn) - turn / 2.0;
    let (s, c) = (a_angle + delta * t).sin_cos();
    let (sx, sy, shear) = (lerp(a_sx, b_sx, t), lerp(a_sy, b_sy, t), lerp(a_shear, b_shear, t));
    [c * sx, s * sx, c * shear * sy - s * sy, s * shear * sy + c * sy, lerp(a[4], b[4], t), lerp(a[5], b[5], t)]
}

// ---- The composite operations ----

pub(crate) fn lp_add(a: &LP, b: &LP) -> Option<LP> {
    lp_sum(a, b, 1.0)
}

/// `a + b * n`.
fn lp_sum(a: &LP, b: &LP, n: f32) -> Option<LP> {
    if a.is_linear() && b.is_linear() {
        return Some(LP::new(a.px + b.px * n, a.percent + b.percent * n));
    }
    if a.is_normal() || b.is_normal() { None } else { crate::css::math::combine(a, 1.0, b, n) }
}

/// The sum of `a` and `n` times `b`. The channels add with the alpha multiplied in (CSS Color 4, section 12.3).
pub(crate) fn color_add(a: Color, b: Color, n: f32) -> Color {
    let (aa, ba) = (a.a as f32 / 255.0, b.a as f32 / 255.0 * n);
    let alpha = (aa + ba).clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return Color::TRANSPARENT;
    }
    let channel = |x: u8, y: u8| ((x as f32 * aa + y as f32 * ba) / alpha).round().clamp(0.0, 255.0) as u8;
    Color { r: channel(a.r, b.r), g: channel(a.g, b.g), b: channel(a.b, b.b), a: (alpha * 255.0).round() as u8 }
}

/// The value that `n` accumulations of `v` add (`iterationComposite: accumulate`): `v` with each number
/// multiplied by `n`. A number whose value without an effect is 1 keeps that 1. `None`: the value has no sum.
fn scaled(v: &Value, n: f32) -> Option<Value> {
    let lp = |l: &LP| lp_sum(&LP::ZERO, l, n);
    let one = |x: f32| 1.0 + (x - 1.0) * n;
    let color = |c: &CssColor| CssColor::Rgba(color_add(Color::TRANSPARENT, c.resolve(Color::BLACK), n));
    Some(match v {
        Value::Num(a) => Value::Num(a * n),
        Value::Lp(a) => Value::Lp(lp(a)?),
        Value::Size(Size::Lp(a)) => Value::Size(Size::Lp(lp(a)?)),
        Value::Color(a) => Value::Color(color_add(Color::TRANSPARENT, *a, n)),
        Value::Lp2(a) => Value::Lp2([lp(&a[0])?, lp(&a[1])?]),
        Value::Lp3(a) => Value::Lp3([lp(&a[0])?, lp(&a[1])?, lp(&a[2])?]),
        Value::Num2(a) => Value::Num2([a[0] * n, a[1] * n]),
        Value::LineHeight(LineHeight::Number(a)) => Value::LineHeight(LineHeight::Number(a * n)),
        Value::LineHeight(LineHeight::Px(a)) => Value::LineHeight(LineHeight::Px(a * n)),
        Value::Transform(list) => {
            let mut out = Vec::with_capacity(list.len());
            for op in list.iter() {
                out.push(match op {
                    Op::Translate(x, y) => Op::Translate(lp(x)?, lp(y)?),
                    Op::Scale(x, y) => Op::Scale(one(*x), one(*y)),
                    Op::Rotate(a) => Op::Rotate(a * n),
                    Op::Skew(x, y) => Op::Skew(x * n, y * n),
                    Op::Translate3(x, y, z) => Op::Translate3(lp(x)?, lp(y)?, lp(z)?),
                    Op::Scale3(s) => Op::Scale3(s.map(one)),
                    Op::Rotate3(axis, a) => Op::Rotate3(*axis, a * n),
                    Op::Matrix(_) | Op::Matrix3(_) | Op::Perspective(_) => return None,
                });
            }
            Value::Transform(out.into())
        }
        Value::Shadows(list) => Value::Shadows(list.iter().map(|s| Shadow { x: s.x * n, y: s.y * n, blur: s.blur * n, spread: s.spread * n, color: color(&s.color), inset: s.inset }).collect()),
        Value::Filters(list) => {
            use FilterFn as F;
            let mut out = Vec::with_capacity(list.len());
            for f in list.iter() {
                out.push(match f {
                    F::Blur(p) => F::Blur(p * n),
                    F::Brightness(p) => F::Brightness(one(*p).max(0.0)),
                    F::Contrast(p) => F::Contrast(one(*p).max(0.0)),
                    F::Grayscale(p) => F::Grayscale((p * n).clamp(0.0, 1.0)),
                    F::HueRotate(p) => F::HueRotate(p * n),
                    F::Invert(p) => F::Invert((p * n).clamp(0.0, 1.0)),
                    F::Opacity(p) => F::Opacity(one(*p).clamp(0.0, 1.0)),
                    F::Saturate(p) => F::Saturate(one(*p).max(0.0)),
                    F::Sepia(p) => F::Sepia((p * n).clamp(0.0, 1.0)),
                    F::DropShadow(x, y, b, c) => F::DropShadow(x * n, y * n, b * n, color(c)),
                    F::Url(_) => return None,
                });
            }
            Value::Filters(out.into())
        }
        _ => return None,
    })
}

/// The sum of the underlying value `u` and the value `v` of a keyframe (Web Animations, section 5.3.5,
/// `composite: add`). With `accumulate`, a list combines item by item; if not, the list of `v` goes after the
/// list of `u`. Two values that do not combine give `v`.
///
/// The table of the kinds of value is in the design ("The Web Animations API", "The composite operations").
fn combine(prop: Prop, u: &Value, v: &Value, accumulate: bool) -> Value {
    let done = match (u, v) {
        (Value::Transform(a), Value::Transform(b)) if !accumulate && matches!(prop, Prop::Translate | Prop::Rotate | Prop::Scale) => {
            single_add(a, b).map(Value::Transform)
        }
        (Value::Num(a), Value::Num(b)) => Some(Value::Num(a + b)),
        (Value::OffsetRotate(a), Value::OffsetRotate(b)) if a.auto == b.auto => Some(Value::OffsetRotate(OffsetRotate { angle: a.angle + b.angle, ..*a })),
        (Value::LineHeight(LineHeight::Number(a)), Value::LineHeight(LineHeight::Number(b))) => Some(Value::LineHeight(LineHeight::Number(a + b))),
        (Value::LineHeight(LineHeight::Px(a)), Value::LineHeight(LineHeight::Px(b))) => Some(Value::LineHeight(LineHeight::Px(a + b))),
        (Value::Svg(a), Value::Svg(b)) => svg_sum(a, b, 1.0, 1.0),
        (Value::Lp(a), Value::Lp(b)) => lp_add(a, b).map(Value::Lp),
        (Value::Size(Size::Lp(a)), Value::Size(Size::Lp(b))) => lp_add(a, b).map(|l| Value::Size(Size::Lp(l))),
        (Value::Color(a), Value::Color(b)) => Some(Value::Color(color_add(*a, *b, 1.0))),
        (Value::Lp2(a), Value::Lp2(b)) => match (lp_add(&a[0], &b[0]), lp_add(&a[1], &b[1])) {
            (Some(x), Some(y)) => Some(Value::Lp2([x, y])),
            _ => None,
        },
        (Value::Lp3(a), Value::Lp3(b)) => match (lp_add(&a[0], &b[0]), lp_add(&a[1], &b[1]), lp_add(&a[2], &b[2])) {
            (Some(x), Some(y), Some(z)) => Some(Value::Lp3([x, y, z])),
            _ => None,
        },
        (Value::Num2(a), Value::Num2(b)) => Some(Value::Num2([a[0] + b[0], a[1] + b[1]])),
        (Value::Transform(a), Value::Transform(b)) if !accumulate => Some(Value::Transform(a.iter().chain(b.iter()).cloned().collect())),
        (Value::Transform(a), Value::Transform(b)) => transform_accumulate(a, b).map(Value::Transform),
        (Value::Shadows(a), Value::Shadows(b)) if !accumulate => Some(Value::Shadows(a.iter().chain(b.iter()).cloned().collect())),
        (Value::Shadows(a), Value::Shadows(b)) => shadows_accumulate(a, b).map(Value::Shadows),
        (Value::Filters(a), Value::Filters(b)) if !accumulate => Some(Value::Filters(a.iter().chain(b.iter()).cloned().collect())),
        (Value::Filters(a), Value::Filters(b)) => filters_accumulate(a, b).map(Value::Filters),
        (Value::Custom(a), Value::Custom(b)) => b.value.as_ref().zip(a.value.as_ref()).and_then(|(b, a)| b.add_to(a)).map(|v| Value::Custom(CustomValue::new(v, a, b))),
        _ => None,
    };
    done.unwrap_or_else(|| v.clone())
}

/// The two lists as pairs. The shorter list gets the items of `fill`: an item that changes nothing.
fn padded<T: Clone>(a: &[T], b: &[T], fill: impl Fn(&T) -> Option<T>) -> Option<Vec<(T, T)>> {
    let mut out = Vec::with_capacity(a.len().max(b.len()));
    for i in 0..a.len().max(b.len()) {
        out.push(match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) => (x.clone(), y.clone()),
            (Some(x), None) => (x.clone(), fill(x)?),
            (None, Some(y)) => (fill(y)?, y.clone()),
            (None, None) => break,
        });
    }
    Some(out)
}

/// The sum of two values of `translate`, `rotate`, or `scale` (CSS Transforms 2, section 12): a list with one
/// function. The factors of a scale multiply. The other sums are those of `accumulate`.
fn single_add(a: &Rc<[Op]>, b: &Rc<[Op]>) -> Option<Rc<[Op]>> {
    let (Some(x), Some(y)) = (a.first(), b.first()) else {
        return Some(if a.is_empty() { b.clone() } else { a.clone() });
    };
    match (x, y) {
        (Op::Scale(ax, ay), Op::Scale(bx, by)) => Some(Rc::from(vec![Op::Scale(ax * bx, ay * by)])),
        (x @ (Op::Scale(..) | Op::Scale3(_)), y @ (Op::Scale(..) | Op::Scale3(_))) => {
            let factors = |op: &Op| match op {
                Op::Scale(x, y) => [*x, *y, 1.0],
                Op::Scale3(s) => *s,
                _ => [1.0; 3],
            };
            let (x, y) = (factors(x), factors(y));
            Some(Rc::from(vec![Op::Scale3(std::array::from_fn(|i| x[i] * y[i])).simple()]))
        }
        _ => transform_accumulate(a, b),
    }
}

fn transform_accumulate(a: &[Op], b: &[Op]) -> Option<Rc<[Op]>> {
    let mut out = Vec::with_capacity(a.len().max(b.len()));
    for (x, y) in padded(a, b, |op| Some(identity_of(op)))? {
        let sum = match same_space(x, y) {
            (Op::Translate(ax, ay), Op::Translate(bx, by)) => Op::Translate(lp_add(&ax, &bx)?, lp_add(&ay, &by)?),
            (Op::Scale(ax, ay), Op::Scale(bx, by)) => Op::Scale(ax + bx - 1.0, ay + by - 1.0),
            (Op::Rotate(x), Op::Rotate(y)) => Op::Rotate(x + y),
            (Op::Skew(ax, ay), Op::Skew(bx, by)) => Op::Skew(ax + bx, ay + by),
            (Op::Translate3(ax, ay, az), Op::Translate3(bx, by, bz)) => Op::Translate3(lp_add(&ax, &bx)?, lp_add(&ay, &by)?, lp_add(&az, &bz)?),
            (Op::Scale3(x), Op::Scale3(y)) => Op::Scale3(std::array::from_fn(|i| x[i] + y[i] - 1.0)),
            (Op::Rotate3(x, a), Op::Rotate3(y, b)) if x == y => Op::Rotate3(x, a + b),
            (Op::Rotate3(x, a), Op::Rotate3(y, b)) => {
                let turn = |axis, angle| Quaternion::of(axis, angle).or(Quaternion::of([0.0, 0.0, 1.0], 0.0));
                let (axis, angle) = turn(x, a)?.mul(&turn(y, b)?).axis_angle();
                Op::Rotate3(axis, angle)
            }
            _ => return None,
        };
        out.push(sum.simple());
    }
    Some(out.into())
}

fn shadows_accumulate(a: &[Shadow], b: &[Shadow]) -> Option<Rc<[Shadow]>> {
    let clear = |other: &Shadow| Some(Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, color: CssColor::Rgba(Color::TRANSPARENT), inset: other.inset });
    let mut out = Vec::with_capacity(a.len().max(b.len()));
    for (x, y) in padded(a, b, clear)? {
        if x.inset != y.inset {
            return None;
        }
        out.push(Shadow {
            x: x.x + y.x,
            y: x.y + y.y,
            blur: x.blur + y.blur,
            spread: x.spread + y.spread,
            color: CssColor::Rgba(color_add(x.color.resolve(Color::BLACK), y.color.resolve(Color::BLACK), 1.0)),
            inset: x.inset,
        });
    }
    Some(out.into())
}

fn filters_accumulate(a: &[FilterFn<f32>], b: &[FilterFn<f32>]) -> Option<Rc<[FilterFn<f32>]>> {
    use FilterFn as F;
    let mut out = Vec::with_capacity(a.len().max(b.len()));
    for (x, y) in padded(a, b, filter_identity)? {
        // A function whose initial value is 1 adds the distances from 1.
        let one = |p: f32, q: f32| (p + q - 1.0).max(0.0);
        let unit = |p: f32, q: f32| (p + q).clamp(0.0, 1.0);
        out.push(match (x, y) {
            (F::Blur(p), F::Blur(q)) => F::Blur(p + q),
            (F::Brightness(p), F::Brightness(q)) => F::Brightness(one(p, q)),
            (F::Contrast(p), F::Contrast(q)) => F::Contrast(one(p, q)),
            (F::Grayscale(p), F::Grayscale(q)) => F::Grayscale(unit(p, q)),
            (F::HueRotate(p), F::HueRotate(q)) => F::HueRotate(p + q),
            (F::Invert(p), F::Invert(q)) => F::Invert(unit(p, q)),
            (F::Opacity(p), F::Opacity(q)) => F::Opacity((p + q - 1.0).clamp(0.0, 1.0)),
            (F::Saturate(p), F::Saturate(q)) => F::Saturate(one(p, q)),
            (F::Sepia(p), F::Sepia(q)) => F::Sepia(unit(p, q)),
            (F::DropShadow(x1, y1, b1, c1), F::DropShadow(x2, y2, b2, c2)) => {
                F::DropShadow(x1 + x2, y1 + y2, b1 + b2, CssColor::Rgba(color_add(c1.resolve(Color::BLACK), c2.resolve(Color::BLACK), 1.0)))
            }
            _ => return None,
        });
    }
    Some(out.into())
}

// ---- Effects ----

/// The stages of the pipeline that must run again after a change of the animated styles, from small to large.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Damage {
    None,
    /// Only the display list: the fragment tree gets the new styles.
    Paint,
    /// Layout and the display list.
    Layout,
    /// An inherited property changed, so the descendants need new styles.
    Inherit,
}

fn damage_of(p: Prop) -> Damage {
    use Prop as P;
    // The descendants inherit the decorations of a box. The descendants of a box without `display` have no
    // styles, so a change of `display` asks for their styles too.
    // The style of a child records if its parent makes a space (`ComputedStyle::in_space`).
    if p.inherited() || matches!(p, P::TextDecorationColor | P::TextDecorationThickness | P::Display | P::Perspective | P::TransformStyle) {
        return Damage::Inherit;
    }
    match p {
        P::Opacity | P::BackgroundColor | P::BorderTopColor | P::BorderRightColor | P::BorderBottomColor | P::BorderLeftColor
        | P::BorderTopLeftRadius | P::BorderTopRightRadius | P::BorderBottomRightRadius | P::BorderBottomLeftRadius
        | P::CornerTopLeftShape | P::CornerTopRightShape | P::CornerBottomRightShape | P::CornerBottomLeftShape | P::BorderShape
        | P::OutlineColor | P::OutlineWidth | P::OutlineOffset | P::ColumnRuleColor | P::RowRuleColor | P::WebkitMaskBoxImageWidth | P::WebkitBoxReflect | P::BoxShadow | P::Transform | P::TransformOrigin
        | P::StopColor | P::StopOpacity | P::Translate | P::Rotate | P::Scale
        | P::OffsetPath | P::OffsetDistance | P::OffsetRotate | P::OffsetAnchor | P::OffsetPosition | P::PerspectiveOrigin | P::BackfaceVisibility | P::Filter | P::BackdropFilter => Damage::Paint,
        _ => Damage::Layout,
    }
}

/// The part of an element that an effect changes: the element, or one of its pseudo-elements. The order is the
/// order of the tree (Web Animations, section 5.4.1: an element, its marker, its `::before`, its `::after`), and the
/// other pseudo-elements come after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Part {
    Element,
    Marker,
    Before,
    After,
    Backdrop,
    DetailsContent,
    /// A pseudo-element that has no effects in the engine (`::first-letter`, for example). An effect for it has
    /// its timing, and it shows nothing.
    Other,
}

impl Part {
    /// The parts that have a style slot.
    const STYLED: [Part; 6] = [Part::Element, Part::Marker, Part::Before, Part::After, Part::Backdrop, Part::DetailsContent];

    pub(crate) fn of(pseudo: Pseudo) -> Part {
        match pseudo {
            Pseudo::Marker => Part::Marker,
            Pseudo::Before => Part::Before,
            Pseudo::After => Part::After,
            Pseudo::Backdrop => Part::Backdrop,
            Pseudo::DetailsContent => Part::DetailsContent,
            _ => Part::Other,
        }
    }

    pub(crate) fn pseudo(self) -> Option<Pseudo> {
        match self {
            Part::Marker => Some(Pseudo::Marker),
            Part::Before => Some(Pseudo::Before),
            Part::After => Some(Pseudo::After),
            Part::Backdrop => Some(Pseudo::Backdrop),
            Part::DetailsContent => Some(Pseudo::DetailsContent),
            Part::Element | Part::Other => None,
        }
    }

    /// The number of the part for the bindings.
    pub(crate) fn number(self) -> u8 {
        self as u8
    }

    pub(crate) fn from_number(n: usize) -> Part {
        Part::STYLED.get(n).copied().unwrap_or(Part::Other)
    }

    /// The value of `pseudoElement` of an event.
    fn selector(self) -> &'static str {
        match self {
            Part::Marker => "::marker",
            Part::Before => "::before",
            Part::After => "::after",
            Part::Backdrop => "::backdrop",
            Part::DetailsContent => "::details-content",
            Part::Element | Part::Other => "",
        }
    }
}

/// The thing that has effects: an element, or a pseudo-element of an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Who {
    pub node: NodeId,
    pub part: Part,
}

impl Who {
    pub(crate) fn element(node: NodeId) -> Who {
        Who { node, part: Part::Element }
    }

    /// The style slot.
    fn style(self, dom: &Dom) -> Option<&Rc<ComputedStyle>> {
        match self.part {
            Part::Element => dom.style(self.node),
            Part::Other => None,
            part => dom.pseudo_style(self.node, part.pseudo()?),
        }
    }

    fn set_style(self, dom: &mut Dom, style: Rc<ComputedStyle>) {
        match (self.part, self.part.pseudo()) {
            (Part::Element, _) => dom.set_style(self.node, Some(style)),
            (_, Some(pseudo)) => dom.set_pseudo_style(self.node, pseudo, Some(style)),
            _ => {}
        }
    }
}

/// An event of a transition or of an animation that the page dispatches.
pub(crate) struct EffectEvent {
    pub node: NodeId,
    /// The pseudo-element of the effect, or `Part::Element`.
    pub part: Part,
    /// The type of the event, for example `transitionend`.
    pub kind: &'static str,
    /// The name of the property of a transition, or the name of an animation.
    pub name: String,
    /// The value of `elapsedTime`, in seconds.
    pub elapsed: f64,
}

/// The number of an animation in its document. The numbers grow: a larger number is a later animation.
pub(crate) type AnimId = u64;

/// The largest number of animations that the scripts of a document hold at one time.
pub(crate) const MAX_SCRIPT_ANIMATIONS: usize = 65536;
/// The largest number of keyframes of one effect of a script.
pub(crate) const MAX_KEYFRAMES: usize = 4096;
/// The bytes that one keyframe of a script holds for its element: its computed values, with a copy of each group
/// of the style.
pub(crate) const KEYFRAME_BYTES: usize = std::mem::size_of::<ComputedStyle>() + ComputedStyle::GROUPS + 256;

/// `CompositeOperation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Composite {
    Replace,
    Add,
    Accumulate,
}

impl From<AnimationComposition> for Composite {
    fn from(c: AnimationComposition) -> Composite {
        match c {
            AnimationComposition::Replace => Composite::Replace,
            AnimationComposition::Add => Composite::Add,
            AnimationComposition::Accumulate => Composite::Accumulate,
        }
    }
}

/// A keyframe that a script gave: its computed offset, its timing function, and its declarations.
pub(crate) struct ScriptFrame {
    pub offset: f64,
    pub easing: Easing,
    /// `None` is `auto`: the operation of the effect.
    pub composite: Option<Composite>,
    pub decls: Vec<Declaration>,
}

/// One keyframe with the values of an element: the base style with the declarations of the keyframe.
struct Frame {
    offset: f64,
    easing: Option<Easing>,
    composite: Option<Composite>,
    style: ComputedStyle,
    /// The properties that the keyframe sets.
    props: Vec<Prop>,
    /// The style is no owner of its lists for the layout limit (`ComputedStyle::kept_bytes`).
    _lists: Borrowed,
    /// The bytes of the style and of the lists that only this keyframe has, from the time when the cascade made it.
    bytes: usize,
}

/// One keyframe with its custom properties.
struct CustomFrame {
    /// The index of the keyframe in the list of the effect.
    place: usize,
    offset: f64,
    easing: Option<Easing>,
    composite: Option<Composite>,
    values: Vec<(Rc<str>, CustomValue)>,
}

/// The source of the values of an effect.
enum Body {
    /// The two values of the transition (`Owner::Transition`).
    Transition,
    /// The `@keyframes` rule with the name of the animation (`Owner::Css`).
    Rule,
    Script(Vec<ScriptFrame>),
}

/// The keyframe effect of an animation.
pub(crate) struct Effect {
    pub target: Option<NodeId>,
    /// The part of the target that the effect changes.
    pub part: Part,
    pub timing: Timing,
    pub composite: Composite,
    /// `iterationComposite: accumulate`: each iteration adds the values of the last keyframe.
    pub accumulate: bool,
    body: Body,
    /// The timing function between two keyframes that have none: `animation-timing-function`.
    default_easing: Easing,
    /// The keyframes with the values of the target, from the last cascade pass for the target.
    frames: Vec<Frame>,
    props: Vec<Prop>,
    /// The properties that the declarations of the keyframes of a script name.
    declared: Vec<Prop>,
    /// The keyframes with custom properties, and the names of these properties.
    custom_frames: Vec<CustomFrame>,
    customs: Vec<Rc<str>>,
    /// The memory of the keyframes of a script in the Blob budget of the page.
    _charge: Option<Charge>,
}

/// The part of the interval from `lo` to `hi` around `p` in which a timing function with steps has one value. `None`:
/// the function has no steps.
fn step_around(easing: &Easing, [lo, hi]: [f64; 2], p: f64) -> Option<[f64; 2]> {
    let Easing::Steps(count, _) = easing else { return None };
    let (n, size) = (*count as f64, hi - lo);
    let k = if size > 0.0 { ((p - lo) / size * n).floor().clamp(0.0, n - 1.0) } else { 0.0 };
    Some([lo + size * k / n, lo + size * (k + 1.0) / n])
}

impl Effect {
    /// The part of the iteration around the progress `p` (before the timing function of the effect) in which the effect
    /// has one value: a step of `steps()`, or the full iteration for an effect without properties. `None`: the values move.
    fn still(&self, p: f64) -> Option<[f64; 2]> {
        let empty = self.props.is_empty() && self.customs.is_empty() && !matches!(self.body, Body::Transition);
        if empty {
            return Some([0.0, 1.0]);
        }
        if self.timing.easing != Easing::Linear {
            return step_around(&self.timing.easing, [0.0, 1.0], p);
        }
        let steps = |e: &Easing| matches!(e, Easing::Steps(..));
        let mut easings = self.frames.iter().map(|f| &f.easing).chain(self.custom_frames.iter().map(|f| &f.easing)).flatten();
        if matches!(self.body, Body::Transition) || !(steps(&self.default_easing) || easings.any(steps)) {
            return None;
        }
        // The segments between two keyframes of a property, as `apply_frames` and `apply_custom` find them.
        let mut range = [0.0, 1.0];
        let mut cut = |own: &mut dyn Iterator<Item = (f64, &Option<Easing>)>| {
            let mut segment = (0.0, &None, 1.0);
            for (offset, easing) in own {
                if offset > p {
                    segment.2 = offset;
                    break;
                }
                // At the end, the last segment counts.
                if offset < 1.0 {
                    (segment.0, segment.1) = (offset, easing);
                }
            }
            let part = step_around(segment.1.as_ref().unwrap_or(&self.default_easing), [segment.0, segment.2], p)?;
            range = [f64::max(range[0], part[0]), f64::min(range[1], part[1])];
            Some(())
        };
        for prop in &self.props {
            cut(&mut self.frames.iter().filter(|f| f.props.contains(prop)).map(|f| (f.offset, &f.easing)))?;
        }
        for name in &self.customs {
            cut(&mut self.custom_frames.iter().filter(|f| f.values.iter().any(|(n, _)| n == name)).map(|f| (f.offset, &f.easing)))?;
        }
        Some(range)
    }
}

/// What a script gives for the effect of an animation.
pub(crate) struct EffectInit {
    pub target: Option<NodeId>,
    pub part: Part,
    pub timing: Timing,
    pub composite: Composite,
    pub accumulate: bool,
    /// `None`: the effect keeps the keyframes that it has.
    pub frames: Option<Vec<ScriptFrame>>,
    pub charge: Option<Charge>,
}

/// The members of the timing of a CSS animation that a script set (`updateTiming`): the cascade does not
/// change them again (CSS Animations 2, section 4.1).
pub(crate) const SET_DURATION: u8 = 1;
pub(crate) const SET_DELAY: u8 = 2;
pub(crate) const SET_ITERATIONS: u8 = 4;
pub(crate) const SET_DIRECTION: u8 = 8;
pub(crate) const SET_FILL: u8 = 16;

/// The thing that made an animation.
enum Owner {
    Script,
    /// An animation of `animation-name` of the element or pseudo-element `node`.
    Css {
        node: Who,
        name: Rc<str>,
        /// The place of the name in `animation-name`.
        index: usize,
        /// The cascade controls the animation. False after the name left `animation-name`.
        owned: bool,
        /// The value of `animation-play-state` at the last cascade pass.
        paused: bool,
        set: u8,
    },
    /// A transition of the property `prop` of the element or pseudo-element `node`.
    Transition {
        node: Who,
        prop: Name,
        /// The number of the cascade pass that started the transition.
        generation: u64,
        /// The transition is in the running transitions of its element.
        owned: bool,
        from: Value,
        to: Value,
        /// The start value of the transition that this transition reversed, and the part of the full duration that
        /// this transition has (CSS Transitions, section 3.1: faster reversing of interrupted transitions).
        reversing_start: Value,
        reversing_factor: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Replace {
    Active,
    Removed,
    Persisted,
}

struct Anim {
    owner: Owner,
    /// The origin time of the timeline of the animation, relative to the time origin of the document. `None`:
    /// the animation has no timeline.
    origin: Option<f64>,
    play: Playback,
    effect: Option<Effect>,
    replace: Replace,
    /// Lives while the `Animation` object of a script lives.
    token: Option<Weak<()>>,
    /// The animation told its `finish`.
    finish_sent: bool,
    was_relevant: bool,
    /// The phase, the iteration, and the local time at the last `advance`: the events of CSS come from their
    /// changes.
    phase: Phase,
    iteration: f64,
    last_local: f64,
}

impl Anim {
    fn new(owner: Owner, origin: Option<f64>) -> Anim {
        Anim {
            owner,
            origin,
            play: Playback::default(),
            effect: None,
            replace: Replace::Active,
            token: None,
            finish_sent: false,
            was_relevant: false,
            phase: Phase::Idle,
            iteration: 0.0,
            last_local: 0.0,
        }
    }

    /// The time of the timeline at the time `t` of the document.
    fn tl(&self, t: f64) -> Option<f64> {
        self.origin.map(|o| t - o)
    }

    fn end(&self) -> f64 {
        self.effect.as_ref().map_or(0.0, |e| e.timing.end_time())
    }

    fn local(&self, t: f64) -> Option<f64> {
        self.play.current(self.tl(t))
    }

    fn state(&self, t: f64) -> PlayState {
        self.play.state(self.tl(t), self.end())
    }

    fn watched(&self) -> bool {
        self.token.as_ref().is_some_and(|w| w.strong_count() > 0)
    }

    /// True while the cascade controls the animation.
    fn owned(&self) -> bool {
        matches!(self.owner, Owner::Css { owned: true, .. } | Owner::Transition { owned: true, .. })
    }

    /// The effect is current or in effect (Web Animations, section 4.8.3.6).
    fn relevant(&self, t: f64) -> bool {
        let Some(e) = &self.effect else { return false };
        if self.replace == Replace::Removed {
            return false;
        }
        let local = self.local(t);
        let c = e.timing.compute(local, self.play.rate);
        let current = match c.phase {
            Phase::Idle => false,
            Phase::Active => self.state(t) != PlayState::Finished,
            Phase::Before => self.play.rate > 0.0,
            Phase::After => self.play.rate < 0.0,
        };
        current || c.progress.is_some()
    }

    /// The place of the animation in the composite order of one element: the transitions, then the animations
    /// of CSS, then the other animations in the order in which the scripts made them.
    fn order(&self, id: AnimId) -> (u8, u64, &str, AnimId) {
        match &self.owner {
            Owner::Transition { owned: true, generation, prop, .. } => (0, *generation, prop.text(), id),
            Owner::Css { owned: true, index, .. } => (1, *index as u64, "", id),
            _ => (2, 0, "", id),
        }
    }

    /// The time of the document at which the animation needs the next `tick`, or `None` if time does not change it.
    /// `events` is true if a change of the iteration is an event for a listener.
    fn wake(&self, t: f64, events: bool) -> Option<f64> {
        let tl = self.tl(t)?;
        if self.play.pending != Pending::None {
            return Some(t);
        }
        if self.state(t) != PlayState::Running || self.play.rate == 0.0 {
            return None;
        }
        let Some(e) = &self.effect else { return Some(t) };
        let local = self.play.current(Some(tl))?;
        let now = e.timing.compute(Some(local), self.play.rate);
        let active_end = e.timing.delay + e.timing.active_duration();
        if now.phase == Phase::Active {
            // `steps()` needs no frame between two steps.
            let Some([lo, hi]) = e.still(now.directed) else { return Some(t + FRAME_MS) };
            let forward = self.play.rate > 0.0;
            let end = if forward { active_end - local } else { local - e.timing.delay };
            let full = !events && [lo, hi] == [0.0, 1.0] && (e.props.is_empty() && e.customs.is_empty());
            let part = if now.reversed == forward { now.directed - lo } else { hi - now.directed };
            let left = if full { end } else { (part * e.timing.duration()).min(end) };
            // A little more time: a rounded time must not be before the step.
            return Some(t + (left / self.play.rate.abs() + 0.002).max(FRAME_MS)).filter(|at| at.is_finite());
        }
        [e.timing.delay, active_end, e.timing.end_time(), 0.0]
            .into_iter()
            .map(|at| (at - local) / self.play.rate)
            .filter(|d| *d > 0.0 && d.is_finite())
            .reduce(f64::min)
            .map(|d| t + d)
    }
}

/// The values that effects gave to custom properties. `None`: the property has no value.
type CustomChanges = Vec<(Rc<str>, Option<Rc<str>>)>;

/// The properties that have an `!important` declaration in the cascade of an element: no animation changes them, and a
/// transition does (CSS Cascade 5, section 6.1).
#[derive(Default)]
pub(crate) struct Important {
    pub(crate) props: Vec<Prop>,
    pub(crate) customs: Vec<Rc<str>>,
    /// `all` is important: each property but `direction` and `unicode-bidi`.
    pub(crate) all: bool,
}

impl Important {
    fn has(&self, p: Prop) -> bool {
        self.props.contains(&p) || self.all && all_sets(p)
    }
}

/// The base style of an element with effects.
struct Element {
    /// The style of the cascade, without the effects.
    base: Rc<ComputedStyle>,
    /// The number of the cascade pass that saw the element last.
    pass: u64,
    /// The elements get their events in the order in which they got their first effect.
    order: u64,
    /// The custom properties that the effects of the element name, with the values of the base style.
    customs: Vec<(Rc<str>, CustomValue)>,
    /// The values that the effects gave to custom properties at the last cascade pass, and the style of the cascade
    /// with these values: `var()` reads them.
    shown: Option<(CustomChanges, Rc<ComputedStyle>)>,
    /// `tick` found other values than `shown`: the cascade runs for the element after it.
    stale: bool,
    /// `None`: the element has no `!important` declaration.
    important: Option<Box<Important>>,
    /// The properties whose transitions waited in the last cascade pass because an animation changed the property.
    /// When the animation stops, `tick` asks for a cascade pass, which compares the transition with the style.
    waits: Vec<Prop>,
    /// The memory of the large values of custom properties that the effects of the element hold, in the layout budget.
    _texts: Option<Charge>,
    /// `base` and the style of `shown` are no owners of their lists for the layout limit (`ComputedStyle::kept_bytes`).
    /// `None` while the cascade makes the keyframes: then the lists of these styles count nothing for a keyframe.
    _lists: Option<(Borrowed, Option<Borrowed>)>,
    /// The bytes of the two styles (`Animator::settle`), and true if the number is current.
    count: Cell<(usize, bool)>,
}

impl Element {
    /// The style below the effects on the properties that are not custom properties.
    fn under(&self) -> &Rc<ComputedStyle> {
        self.shown.as_ref().map_or(&self.base, |s| &s.1)
    }

    /// The bytes of the styles that the animator keeps for the element: the structures, and the lists and the groups
    /// that no style of an element has. An effect can give the style slot another list in each frame: then only the
    /// base style has the list of the cascade. So the function counts again in each call if the lists are large.
    fn bytes(&self) -> usize {
        let (bytes, current) = self.count.get();
        if current {
            return bytes;
        }
        let styles = || std::iter::once(&self.base).chain(self.shown.as_ref().map(|s| &s.1));
        let bytes = styles().map(|s| meter::STYLE + s.kept_bytes()).sum();
        // The bytes that the count can change by: the lists that the style slot has now.
        let lists: usize = styles().map(|s| s.list_bytes()).sum();
        self.count.set((bytes, lists < LARGE_LISTS));
        bytes
    }
}

/// The size of the lists of the kept styles of an element from which on each count reads them again. Below it, a count
/// can be wrong by this number of bytes.
const LARGE_LISTS: usize = 4096;

impl Effect {
    fn who(&self) -> Option<Who> {
        self.target.map(|node| Who { node, part: self.part })
    }
}

/// What the cascade gives to `Animator::restyle`: the `@keyframes` rules, and the values of a keyframe.
pub(crate) trait KeyframeSource {
    fn keyframes(&self, name: &str) -> Option<&Keyframes>;
    /// The base style with the declarations of a keyframe, and the properties that the declarations set.
    fn keyframe_style(&self, decls: &[Declaration], base: &ComputedStyle, parent: &ComputedStyle) -> (ComputedStyle, Vec<Prop>);
    /// The custom properties that the declarations of a keyframe set, with their computed values.
    fn keyframe_custom(&self, decls: &[Declaration], base: &ComputedStyle, parent: &ComputedStyle) -> Vec<(Rc<str>, CustomValue)>;
    /// The value of a custom property from its computed text.
    fn custom_value(&self, name: &str, text: Option<Rc<str>>) -> CustomValue;
    fn is_registered(&self, name: &str) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaybackKind {
    Finish,
    Cancel,
    Remove,
}

/// An event for the `Animation` object of a script (`AnimationPlaybackEvent`).
pub(crate) struct PlaybackEvent {
    pub id: AnimId,
    pub kind: PlaybackKind,
    pub current: Option<f64>,
    pub timeline: Option<f64>,
    /// A script made the change in a call: the bindings did the steps of the promises in that call.
    pub scripted: bool,
}

/// The target, its style, the properties, and the custom properties with their values (`Animator::committed`).
pub(crate) type Committed = (NodeId, ComputedStyle, Vec<Prop>, Vec<(Rc<str>, Rc<str>)>);

/// A keyframe of an effect of CSS for `getKeyframes`: the offset, the timing function, the style, and the
/// properties that the keyframe sets, and the custom properties that it sets.
pub(crate) type CssFrame = (f64, Easing, ComputedStyle, Vec<Prop>, Vec<(Rc<str>, Rc<str>)>);

/// What the bindings must know after a `tick` or a cascade pass.
#[derive(Default)]
pub(crate) struct Notes {
    /// The animations whose state changed.
    pub changed: Vec<AnimId>,
    pub events: Vec<PlaybackEvent>,
    /// The animations that the animator dropped.
    pub gone: Vec<AnimId>,
}

/// An operation of the `Animation` interface.
#[derive(Clone, Copy, Debug)]
pub(crate) enum AnimOp {
    Play,
    Pause,
    Finish,
    Cancel,
    Reverse,
    UpdateRate(f64),
    SetCurrent(Option<f64>),
    SetStart(Option<f64>),
    SetRate(f64),
    Persist,
    SetTimeline(Option<f64>),
}

/// The state of an animation for the bindings.
pub(crate) struct Info {
    pub state: PlayState,
    pub pending: bool,
    pub current: Option<f64>,
    pub start: Option<f64>,
    pub rate: f64,
    pub replace: Replace,
    pub relevant: bool,
    /// 0: of a script. 1: of `animation-name`. 2: a transition.
    pub kind: u8,
    /// The part of the target of the effect.
    pub part: Part,
    /// The composite operation of the effect.
    pub composite: Composite,
    /// The name of the animation of CSS, or the property of the transition.
    pub name: String,
}

/// The transitions and the animations of a document.
#[derive(Default)]
pub(crate) struct Animator {
    /// The time of the last `tick`.
    now: f64,
    /// The time origin of the document on the clock of `now`: the zero of the document timeline.
    pub(crate) zero: f64,
    /// The device pixels of a CSS pixel: the width of a line is a whole number of device pixels.
    pixel_ratio: f32,
    anims: BTreeMap<AnimId, Anim>,
    elements: HashMap<Who, Element>,
    /// The animations by the target of their effect.
    targets: HashMap<Who, Vec<AnimId>>,
    /// The animations that the cascade controls, by their element.
    owned: HashMap<Who, Vec<AnimId>>,
    events: Vec<EffectEvent>,
    notes: Notes,
    pass: u64,
    next_order: u64,
    next_id: AnimId,
    /// A change since the last `tick` that the next `tick` must see at the same time.
    dirty: bool,
    /// The number of animations that have an `Animation` object.
    scripted: usize,
    /// The last scan of `sync` found an animation that runs. `tick` clears it.
    busy: bool,
    /// An animation changed after the last scan of `sync`.
    unscanned: bool,
    /// The targets of the animations that a cascade pass changed for the element that names them, when the target
    /// is another element: a script moved the effect. The page gives these elements new styles after the pass.
    stale: Vec<NodeId>,
    update: Update,
    /// The layout budget of the page, and true for a foreign document.
    budget: Option<(Rc<Budget>, bool)>,
    /// The memory of the kept styles in the layout budget (`settle`).
    held: Option<Charge>,
    /// The styles that a frame took out of a style slot, while a box or a fragment has them. Such a style has lists
    /// of the base style of its element that the new style of the slot has too: it is no owner of them for the layout
    /// limit, or the new style counts only a part.
    retired: Vec<(std::rc::Weak<ComputedStyle>, Borrowed)>,
}

/// What the animator keeps while the page makes the styles and the layout current one time. If the size of a container
/// changes in the layout, the page computes some styles again (`css::container`). The styles of the passes before are
/// not a change of the style: a transition starts from the style before the update.
#[derive(Default)]
struct Update {
    /// The styles before the update, for the elements in a container that the passes of the update computed. `None`:
    /// the element had no box.
    before: HashMap<Who, Option<Rc<ComputedStyle>>>,
    /// The pass of now is not the first one of the update.
    again: bool,
    /// The number of the last animation and the number of the events before the update.
    animations: AnimId,
    events: usize,
}

/// The duration, the delay, the timing function, and the behavior (true: `allow-discrete`) of the transition of a
/// property, if `transition-property` has the property. The last item that matches wins.
///
/// `all` does not name the custom properties, as in Chrome.
fn transition_for(style: &ComputedStyle, p: &Name) -> Option<(f64, f64, Easing, bool)> {
    let items = &style.transition_property.0;
    let i = items.iter().rposition(|item| match (item, p) {
        (TransitionProperty::All, p) => matches!(p, Name::Prop(_)),
        (TransitionProperty::None, _) => false,
        (TransitionProperty::Name(name), Name::Prop(p)) => **name == *p.name() || shorthand(name).is_some_and(|list| list.contains(p)),
        (TransitionProperty::Name(name), Name::Custom(p)) => name == p,
    })?;
    let discrete = *style.transition_behavior.get(i) == TransitionBehavior::AllowDiscrete;
    Some((*style.transition_duration.get(i) as f64, *style.transition_delay.get(i) as f64, style.transition_timing_function.get(i).clone(), discrete))
}

/// True if a transition can start between the two values: they are different, and they have values between them
/// or the transition permits a change at the middle (`transition-behavior: allow-discrete`).
fn can_transition(a: &Value, b: &Value, discrete: bool) -> bool {
    a != b && (discrete || interpolate(a, b, 0.5).is_some())
}

/// True for a property that can have a transition. The properties of the effects have none.
fn transitionable(p: Prop) -> bool {
    !p.name().starts_with("animation-") && !p.name().starts_with("transition-") && !matches!(p, Prop::ContainerType | Prop::ContainerName) && !p.is_part()
}

/// `display` and the properties of the effects are not animated.
fn animated(p: Prop) -> bool {
    !matches!(p, Prop::Display | Prop::Position | Prop::Float | Prop::ContainerType | Prop::ContainerName) && !p.is_part() && !p.name().starts_with("animation-") && !p.name().starts_with("transition-")
}

/// The properties that the declarations of the keyframes of a script name.
fn declared_props(frames: &[ScriptFrame]) -> Vec<Prop> {
    let mut out: Vec<Prop> = Vec::new();
    for d in frames.iter().flat_map(|f| &f.decls) {
        let props = match &d.decl {
            Decl::Longhand(p, _) => vec![*p],
            Decl::WithVar(name, ..) => shorthand(name).unwrap_or_else(|| Prop::from_name(name).into_iter().collect()),
            // `all` sets no property of a keyframe, as in Chrome.
            Decl::Custom(..) | Decl::All(_) => Vec::new(),
        };
        for p in props {
            if animated(p) && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// The longhands that a declaration sets on an element with the style. `all` and a custom property have none.
pub(crate) fn longhands_of(d: &Declaration, style: &ComputedStyle) -> Vec<Prop> {
    let mut props = match &d.decl {
        Decl::Longhand(p, _) => vec![*p],
        Decl::WithVar(name, ..) => shorthand(name).unwrap_or_else(|| Prop::from_name(name).into_iter().collect()),
        Decl::Custom(..) | Decl::All(_) => Vec::new(),
    };
    if d.logical {
        props.iter_mut().for_each(|p| *p = p.physical(crate::writing::Mode::of(style.writing_mode), style.direction));
    }
    props
}

/// The custom properties that the declarations of the keyframes of a script name.
fn declared_customs(frames: &[ScriptFrame]) -> Vec<Rc<str>> {
    let mut out: Vec<Rc<str>> = Vec::new();
    for d in frames.iter().flat_map(|f| &f.decls) {
        if let Decl::Custom(name, _) = &d.decl {
            if !out.contains(name) {
                out.push(name.clone());
            }
        }
    }
    out
}

/// The two keyframes around the progress `p`, from the offsets of the keyframes. The first offset is 0 and the last one
/// is 1. `None`: the value is the value of the first keyframe of the result.
fn around(offsets: impl ExactSizeIterator<Item = f64> + DoubleEndedIterator + Clone, p: f64) -> (usize, Option<usize>) {
    let count = offsets.len();
    let zeros = offsets.clone().filter(|o| *o == 0.0).count();
    let ones = offsets.clone().filter(|o| *o == 1.0).count();
    if p < 0.0 && zeros > 1 {
        (0, None)
    } else if p >= 1.0 && ones > 1 {
        (count - 1, None)
    } else {
        let i = offsets.enumerate().rev().find(|(_, o)| *o <= p && *o < 1.0).map_or(zeros.saturating_sub(1), |(i, _)| i);
        (i, (i + 1 < count).then_some(i + 1))
    }
}

/// Puts the values of the custom properties of the keyframes of `e` at the progress `p` into `values`, as
/// `apply_frames`. A list of values has no sum with `iterationComposite: accumulate`.
fn apply_custom(e: &Effect, values: &mut [(Rc<str>, CustomValue)], p: f64) {
    for name in &e.customs {
        let Some((_, under)) = values.iter_mut().find(|(n, _)| n == name) else { continue };
        let mut points: Vec<(f64, Option<(&CustomFrame, &CustomValue)>)> = Vec::new();
        let own: Vec<_> = e.custom_frames.iter().filter_map(|f| Some((f, &f.values.iter().find(|(n, _)| n == name)?.1))).collect();
        if own.first().is_none_or(|(f, _)| f.offset != 0.0) {
            points.push((0.0, None));
        }
        points.extend(own.iter().map(|(f, v)| (f.offset, Some((*f, *v)))));
        if own.last().is_none_or(|(f, _)| f.offset != 1.0) {
            points.push((1.0, None));
        }
        let (i, j) = around(points.iter().map(|x| x.0), p);
        let value = |at: usize| -> Value {
            let below = Value::Custom(under.clone());
            let Some((f, v)) = points[at].1 else { return below };
            let v = Value::Custom(v.clone());
            match f.composite.unwrap_or(e.composite) {
                Composite::Replace => v,
                // The property of `combine` is only for `scale`.
                _ => combine(Prop::Width, &below, &v, true),
            }
        };
        let out = match j {
            None => value(i),
            Some(j) => {
                let (o0, o1) = (points[i].0, points[j].0);
                let distance = if o1 > o0 { (p - o0) / (o1 - o0) } else { 0.0 };
                let easing = points[i].1.and_then(|(f, _)| f.easing.clone()).unwrap_or_else(|| e.default_easing.clone());
                mix(&value(i), &value(j), ease(&easing, distance) as f32)
            }
        };
        if let Value::Custom(v) = out {
            *under = v;
        }
    }
}

/// Puts the values of the keyframes of `e` at the progress `p` into `s` (Web Animations, section 5.3.4: the
/// effect value of a keyframe effect). The value of `s` before the call is the underlying value. `iteration` is
/// the current iteration: with `iterationComposite: accumulate`, each iteration before it adds the value of the
/// last keyframe (Web Animations Level 2, section 5.3.4).
/// A property of `important` gets its value of the style `base` again, also after a transition, as in Chrome.
/// The values of the keyframes of an effect for a target with the style `base`, and the properties that they set.
/// `file`: the effect is in an SVG file, whose keyframes are in the limit for its styles.
fn frames_of(e: &Effect, owner: &Owner, base: &ComputedStyle, parent: &ComputedStyle, source: &dyn KeyframeSource, file: bool) -> (Vec<Frame>, Vec<Prop>) {
    let (mut frames, mut all) = (Vec::new(), Vec::new());
    let mut add = |offset: f64, easing: Option<Easing>, composite: Option<Composite>, decls: &[Declaration]| {
        // An SVG file has a limit for this work: an animation without keyframes has no effect.
        // The keyframes of a page are in the layout limit: a pass above it makes no more of them.
        if !crate::css::select::use_steps(STEPS_PER_KEYFRAME + 64 * decls.len() as u64) || meter::over() {
            return;
        }
        let (style, props) = source.keyframe_style(decls, base, parent);
        crate::css::select::use_steps(2 * style.list_bytes() as u64);
        if file {
            meter::add(meter::STYLE + style.list_bytes());
        }
        // The base style is an owner here (`Element::_lists`), so the keyframe counts only what it does not have from it.
        let lists = style.borrowed(&style, None);
        let bytes = meter::STYLE + style.kept_bytes();
        if !file {
            meter::replace(0, bytes);
        }
        let props: Vec<Prop> = props.into_iter().filter(|p| animated(*p)).collect();
        for p in &props {
            if !all.contains(p) {
                all.push(*p);
            }
        }
        frames.push(Frame { offset, easing, composite, style, props, _lists: lists, bytes });
    };
    match (&e.body, owner) {
        (Body::Transition, Owner::Transition { prop: Name::Prop(prop), .. }) => return (frames, vec![*prop]),
        (Body::Rule, Owner::Css { name, .. }) => {
            if let Some(rule) = source.keyframes(name) {
                for k in &rule.frames {
                    add(k.offset as f64, k.easing.clone(), k.composition.map(Composite::from), &k.declarations);
                }
            }
        }
        (Body::Script(list), _) => {
            for f in list {
                add(f.offset, Some(f.easing.clone()), f.composite, &f.decls);
            }
        }
        _ => {}
    }
    (frames, all)
}

/// `keyframes`: the values of the keyframes of `e` for the target, and the properties that they set (`frames_of`).
fn apply_frames(e: &Effect, keyframes: (&[Frame], &[Prop]), s: &mut ComputedStyle, p: f64, iteration: f64, important: Option<&Important>, base: &ComputedStyle) {
    let (frames, props) = keyframes;
    for &prop in props {
        if important.is_some_and(|i| i.has(prop)) {
            prop.copy(s, base);
            if prop == Prop::Color && s.inherited.color_wide != base.inherited.color_wide {
                s.inherited.color_wide = base.inherited.color_wide;
            }
            continue;
        }
        // The keyframes of the property. `None` is a neutral keyframe: the underlying value.
        let mut points: Vec<(f64, Option<&Frame>)> = Vec::new();
        let own = || frames.iter().filter(|f| f.props.contains(&prop));
        if own().next().is_none_or(|f| f.offset != 0.0) {
            points.push((0.0, None));
        }
        points.extend(own().map(|f| (f.offset, Some(f))));
        if own().next_back().is_none_or(|f| f.offset != 1.0) {
            points.push((1.0, None));
        }
        let (i, j) = around(points.iter().map(|x| x.0), p);
        let under = get(prop, s);
        // The sum of the value of the last keyframe for the iterations before this one. A missing keyframe at
        // the end has the underlying value. The sum has a closed form, so a large iteration needs no loop.
        let before = if e.accumulate && iteration >= 1.0 && iteration.is_finite() {
            let last = match points.last().and_then(|x| x.1) {
                Some(f) => get(prop, &f.style),
                None => under.clone(),
            };
            last.and_then(|v| scaled(&v, iteration as f32))
        } else {
            None
        };
        let value = |at: usize| -> Option<Value> {
            let v = match points[at].1 {
                None => under.clone()?,
                Some(f) => {
                    let v = get(prop, &f.style)?;
                    match (f.composite.unwrap_or(e.composite), &under) {
                        (Composite::Replace, _) | (_, None) => v,
                        (Composite::Add, Some(u)) => combine(prop, u, &v, false),
                        (Composite::Accumulate, Some(u)) => combine(prop, u, &v, true),
                    }
                }
            };
            Some(match &before {
                Some(sum) => combine(prop, sum, &v, true),
                None => v,
            })
        };
        // A property without a `Value` takes the value of one keyframe.
        let copy = |s: &mut ComputedStyle, at: usize| {
            if let Some(f) = points[at].1 {
                prop.copy(s, &f.style);
            }
        };
        let Some(j) = j else {
            match value(i) {
                Some(v) => set(prop, s, &v),
                None => copy(s, i),
            }
            continue;
        };
        let (o0, o1) = (points[i].0, points[j].0);
        let distance = if o1 > o0 { (p - o0) / (o1 - o0) } else { 0.0 };
        let easing = points[i].1.and_then(|f| f.easing.clone()).unwrap_or_else(|| e.default_easing.clone());
        let t = ease(&easing, distance) as f32;
        match (value(i), value(j)) {
            (Some(a), Some(b)) => set(prop, s, &mix(&a, &b, t)),
            _ => {
                let of = |at: usize| hides(prop, points[at].1.map_or(&*s, |f| &f.style));
                let at = match (of(i), of(j)) {
                    (from, to) if from == to || t <= 0.0 || t >= 1.0 => if t < 0.5 { i } else { j },
                    (from, _) => if from { j } else { i },
                };
                copy(s, at);
            }
        }
    }
}

/// The steps for an animation of an SVG file, and for the style that a keyframe holds (`select::use_steps`).
const STEPS_PER_ANIMATION: u64 = 2000;
const STEPS_PER_KEYFRAME: u64 = 8000;

/// Asks for new styles for the children and the pseudo-elements that read a property of this element with `inherit`
/// (`ComputedStyle::reads_parent`), after a change of a property that is not inherited.
fn restyle_readers(dom: &mut Dom, node: NodeId) {
    let reads = |s: Option<&Rc<ComputedStyle>>| s.is_some_and(|s| s.reads_parent);
    if Pseudo::ALL.iter().any(|p| reads(dom.pseudo_style(node, *p))) {
        return crate::dom::request_restyle(dom, node);
    }
    let readers: Vec<NodeId> = dom.flat_children(node).filter(|c| dom.is_element(*c) && reads(dom.style(*c))).collect();
    for child in readers {
        crate::dom::request_restyle(dom, child);
    }
}

impl Animator {
    pub(crate) fn has(&self, node: Who) -> bool {
        self.elements.contains_key(&node) || self.targets.contains_key(&node)
    }

    /// True if the animator has the base style of the element from the last cascade pass: the element has a
    /// style before the change.
    pub(crate) fn has_base(&self, node: Who) -> bool {
        self.elements.contains_key(&node)
    }

    /// True if an element whose style has `display: none` can keep its box: a transition of `display` runs, or
    /// the style asks for one.
    pub(crate) fn keeps_box(&self, node: Who, style: &ComputedStyle) -> bool {
        let wanted = transition_for(style, &Name::Prop(Prop::Display)).is_some_and(|(duration, delay, _, discrete)| discrete && duration.max(0.0) + delay > 0.0);
        wanted || self.owned.get(&node).into_iter().flatten().any(|id| matches!(self.anims.get(id).map(|a| &a.owner), Some(Owner::Transition { prop: Name::Prop(Prop::Display), .. })))
    }

    /// The nodes that the animator holds. The page keeps them for the GC while a script runs.
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.elements.keys().chain(self.targets.keys()).chain(self.owned.keys()).map(|who| who.node).chain(self.stale.iter().copied()).chain(self.events.iter().map(|e| e.node))
    }

    /// The time of the document timeline at the last `tick`.
    pub(crate) fn time(&self) -> f64 {
        ((self.now - self.zero) * 1000.0).round() / 1000.0
    }

    /// Drops the effects of CSS and the events of the nodes that are not in the document. An animation of a
    /// script keeps its target and its time.
    pub(crate) fn forget(&mut self, gone: &dyn Fn(&NodeId) -> bool) {
        let nodes: Vec<Who> = self.elements.keys().chain(self.owned.keys()).copied().filter(|n| gone(&n.node)).collect();
        for n in nodes {
            self.drop_part(n);
        }
        self.events.retain(|e| !gone(&e.node));
    }

    /// Sets the time, if no effect runs. A page without effects does not call `pump` for each frame, so the time
    /// of the last `tick` can be old: a transition that starts now must start at the time of the Clock.
    ///
    /// The result is the number of animations that the call read: the caller counts them as steps of its task.
    pub(crate) fn sync(&mut self, now: f64, zero: f64) -> usize {
        self.zero = zero;
        if self.busy {
            return 0;
        }
        let mut read = 0;
        if std::mem::take(&mut self.unscanned) {
            read = self.anims.len();
            self.busy = self.next_wake().is_some();
        }
        if !self.busy {
            self.now = now;
        }
        read
    }

    /// The page starts an update of the styles and of the layout.
    pub(crate) fn begin_update(&mut self, budget: &Rc<Budget>, foreign: bool, pixel_ratio: f32) {
        self.pixel_ratio = pixel_ratio;
        self.budget = Some((budget.clone(), foreign));
        // The page refused the document, and the pass makes each keyframe again. The animations whose objects a
        // collection freed go away first, or their keyframes make the pass larger than the limit.
        if self.held.is_none() && !self.anims.is_empty() {
            self.sweep(self.time());
        }
        self.update = Update { animations: self.next_id, events: self.events.len(), ..Update::default() };
    }

    /// The next passes compute styles again, for the sizes of the containers after the layout.
    pub(crate) fn repeat_update(&mut self) {
        self.update.again = true;
    }

    pub(crate) fn end_update(&mut self) {
        self.update = Update::default();
        // A layout pass dropped the boxes that had these styles.
        self.retired.retain(|(style, _)| style.strong_count() != 0);
    }

    /// Records the style of an element in a container before the first pass of the update that computes it.
    pub(crate) fn note_before(&mut self, node: Who, slot: Option<&Rc<ComputedStyle>>) {
        if self.update.before.contains_key(&node) {
            return;
        }
        let before = self.elements.get(&node).map(|el| el.base.clone()).or_else(|| slot.filter(|s| s.display != Display::None).cloned());
        if before.is_some() {
            meter::add(meter::STYLE);
        }
        self.update.before.insert(node, before);
    }

    /// The style before the update, if a pass of this update computed the style of the element before: `None` in the
    /// result means that the element had no box.
    pub(crate) fn before_update(&self, node: Who) -> Option<Option<&Rc<ComputedStyle>>> {
        if !self.update.again {
            return None;
        }
        self.update.before.get(&node).map(Option::as_ref)
    }

    pub(crate) fn begin_pass(&mut self) {
        self.pass += 1;
    }

    /// Drops the effects of CSS of an element that has no box, and of its pseudo-elements. No event tells it.
    pub(crate) fn drop_effects(&mut self, node: NodeId) {
        for part in Part::STYLED {
            self.drop_part(Who { node, part });
        }
    }

    /// Drops the effects of CSS of an element or of a pseudo-element that has no box. No event tells it.
    pub(crate) fn drop_part(&mut self, node: Who) {
        if !self.owned.contains_key(&node) && !self.elements.contains_key(&node) && !self.targets.contains_key(&node) {
            return;
        }
        let t = self.time();
        for id in self.owned.remove(&node).unwrap_or_default() {
            self.release(id, t, true);
        }
        self.elements.remove(&node);
        // The animations of scripts keep their keyframes; the values for the element go away.
        for id in self.targets.get(&node).cloned().unwrap_or_default() {
            if let Some(e) = self.anims.get_mut(&id).and_then(|a| a.effect.as_mut()) {
                e.frames.clear();
                e.custom_frames.clear();
            }
        }
    }

    /// Drops the effects of the elements that a cascade pass for the full document did not see: they are not in
    /// the document. A pass for a part of the document does not call this function.
    pub(crate) fn end_pass(&mut self) {
        let pass = self.pass;
        let stale: Vec<Who> = self.elements.iter().filter(|(_, el)| el.pass != pass).map(|(n, _)| *n).collect();
        for n in stale {
            self.drop_part(n);
        }
    }

    fn attach(&mut self, id: AnimId) {
        if let Some(n) = self.anims.get(&id).and_then(|a| a.effect.as_ref()).and_then(|e| e.who()) {
            let list = self.targets.entry(n).or_default();
            if !list.contains(&id) {
                list.push(id);
            }
        }
    }

    fn detach(&mut self, id: AnimId) {
        if let Some(n) = self.anims.get(&id).and_then(|a| a.effect.as_ref()).and_then(|e| e.who()) {
            if let Some(list) = self.targets.get_mut(&n) {
                list.retain(|x| *x != id);
                if list.is_empty() {
                    self.targets.remove(&n);
                }
            }
        }
    }

    fn disown(&mut self, id: AnimId) {
        let Some(a) = self.anims.get_mut(&id) else { return };
        let node = match &mut a.owner {
            Owner::Css { owned, node, .. } | Owner::Transition { owned, node, .. } if *owned => {
                *owned = false;
                *node
            }
            _ => return,
        };
        if let Some(list) = self.owned.get_mut(&node) {
            list.retain(|x| *x != id);
            if list.is_empty() {
                self.owned.remove(&node);
            }
        }
    }

    /// Removes an animation from the animator.
    fn delete(&mut self, id: AnimId) {
        self.disown(id);
        self.detach(id);
        self.unscanned = true;
        if self.anims.remove(&id).is_some_and(|a| a.token.is_some()) {
            self.scripted -= 1;
            self.notes.gone.push(id);
        }
    }

    /// The cascade stops an animation that it controls: the animation is canceled. With `silent`, no event of
    /// CSS tells it.
    fn release(&mut self, id: AnimId, t: f64, mut silent: bool) {
        self.moved(id);
        // An animation that a pass of this update made, and that the next pass does not have, did not exist.
        if self.update.again && id > self.update.animations {
            if let Some(Owner::Css { node, name, .. }) = self.anims.get(&id).map(|a| &a.owner) {
                let (node, name) = (*node, name.to_string());
                self.drop_events(node, &name);
            } else if let Some(Owner::Transition { node, prop, .. }) = self.anims.get(&id).map(|a| &a.owner) {
                let (node, name) = (*node, prop.text().to_string());
                self.drop_events(node, &name);
            }
            silent = true;
        }
        self.cancel(id, t, false);
        if silent {
            if let Some(a) = self.anims.get_mut(&id) {
                a.phase = Phase::Idle;
            }
        } else {
            self.advance(id, t);
        }
        self.disown(id);
        if self.anims.get(&id).is_some_and(|a| !a.watched()) {
            self.delete(id);
        }
    }

    /// Drops the events of this update for one animation of an element.
    fn drop_events(&mut self, node: Who, name: &str) {
        let mut tail = self.events.split_off(self.update.events.min(self.events.len()));
        tail.retain(|e| e.node != node.node || e.part != node.part || e.name != name);
        self.events.append(&mut tail);
    }

    /// "Cancel an animation". Returns true if the animation was not idle.
    fn cancel(&mut self, id: AnimId, t: f64, scripted: bool) -> bool {
        let Some(a) = self.anims.get_mut(&id) else { return false };
        let tl = a.tl(t);
        let was = a.play.cancel(tl, a.end());
        if was {
            a.finish_sent = false;
            if a.watched() {
                self.notes.events.push(PlaybackEvent { id, kind: PlaybackKind::Cancel, current: None, timeline: tl, scripted });
                self.notes.changed.push(id);
            }
        }
        was
    }

    /// Records the target of an animation of CSS, if a script moved the effect to another element: the cascade
    /// pass that changes the animation does not give that element a new style.
    fn moved(&mut self, id: AnimId) {
        let Some(a) = self.anims.get(&id) else { return };
        let (Owner::Css { node, .. } | Owner::Transition { node, .. }) = &a.owner else { return };
        if let Some(target) = a.effect.as_ref().and_then(|e| e.who()).filter(|t| t != node) {
            self.stale.push(target.node);
        }
    }

    /// The elements that need a new style after a cascade pass (`stale`).
    pub(crate) fn take_stale(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.stale)
    }

    /// Tells the bindings a change of the finished state of an animation.
    fn notify(&mut self, id: AnimId, t: f64) {
        let Some(a) = self.anims.get_mut(&id) else { return };
        let finished = a.state(t) == PlayState::Finished;
        if finished == a.finish_sent {
            return;
        }
        a.finish_sent = finished;
        if a.watched() {
            let tl = a.tl(t);
            if finished {
                self.notes.events.push(PlaybackEvent { id, kind: PlaybackKind::Finish, current: a.play.current(tl), timeline: tl, scripted: false });
            }
            self.notes.changed.push(id);
        }
    }

    /// Makes the events of CSS for the change of the phase and of the iteration of an animation of CSS since the
    /// last call. A transition that is at its end leaves the running transitions of its element.
    fn advance(&mut self, id: AnimId, t: f64) {
        let Some(a) = self.anims.get_mut(&id) else { return };
        if !a.owned() {
            return;
        }
        let local = a.local(t);
        let (phase, iteration, delay, duration, active) = match &a.effect {
            Some(e) => {
                let c = e.timing.compute(local, a.play.rate);
                (c.phase, c.iteration.unwrap_or(0.0), e.timing.delay, e.timing.duration(), e.timing.active_duration())
            }
            None => (Phase::Idle, 0.0, 0.0, 0.0, 0.0),
        };
        let was = a.phase;
        let mut out: Vec<(&'static str, f64)> = Vec::new();
        let (node, name, complete) = match &a.owner {
            Owner::Css { node, name, .. } => {
                let start = (-delay).min(active).max(0.0);
                match (was, phase) {
                    (Phase::Idle | Phase::Before, Phase::Active) => out.push(("animationstart", start)),
                    (Phase::Idle | Phase::Before, Phase::After) => out.extend([("animationstart", start), ("animationend", active)]),
                    (Phase::Active, Phase::Active) if iteration != a.iteration => out.push(("animationiteration", iteration * duration)),
                    (Phase::Active, Phase::After) => out.push(("animationend", active)),
                    (Phase::After, Phase::Active) => out.push(("animationstart", active)),
                    (Phase::Active, Phase::Before) => out.push(("animationend", start)),
                    (Phase::After, Phase::Before) => out.extend([("animationstart", active), ("animationend", start)]),
                    (Phase::Before | Phase::Active, Phase::Idle) => out.push(("animationcancel", (a.last_local - delay).clamp(0.0, active.max(0.0)))),
                    _ => {}
                }
                (*node, name.to_string(), false)
            }
            Owner::Transition { node, prop, .. } => {
                let start = (-delay).clamp(0.0, duration.max(0.0));
                match (was, phase) {
                    (Phase::Idle, Phase::Before) => out.push(("transitionrun", 0.0)),
                    (Phase::Idle, Phase::Active) => out.extend([("transitionrun", 0.0), ("transitionstart", start)]),
                    (Phase::Idle, Phase::After) => out.extend([("transitionrun", 0.0), ("transitionstart", start), ("transitionend", duration)]),
                    (Phase::Before, Phase::Active) => out.push(("transitionstart", start)),
                    (Phase::Before, Phase::After) => out.extend([("transitionstart", start), ("transitionend", duration)]),
                    (Phase::Active, Phase::After) => out.push(("transitionend", duration)),
                    (Phase::After, Phase::Active) => out.push(("transitionstart", duration)),
                    (Phase::Active, Phase::Before) => out.push(("transitionend", start)),
                    (Phase::After, Phase::Before) => out.extend([("transitionstart", duration), ("transitionend", start)]),
                    (Phase::Before | Phase::Active, Phase::Idle) => out.push(("transitioncancel", (a.last_local - delay).clamp(0.0, duration.max(0.0)))),
                    _ => {}
                }
                (*node, prop.text().to_string(), matches!(phase, Phase::After | Phase::Idle))
            }
            Owner::Script => return,
        };
        a.phase = phase;
        a.iteration = iteration;
        if let Some(l) = local {
            a.last_local = l;
        }
        for (kind, elapsed) in out {
            self.events.push(EffectEvent { node: node.node, part: node.part, kind, name: name.clone(), elapsed: elapsed / 1000.0 });
        }
        if complete {
            self.disown(id);
        }
    }

    fn new_id(&mut self) -> AnimId {
        self.next_id += 1;
        self.next_id
    }

    /// Makes the values of the keyframes of an effect for its target.
    fn compile(&mut self, id: AnimId, base: &ComputedStyle, parent: &ComputedStyle, source: &dyn KeyframeSource) {
        // The keyframes of an SVG file are in the limit for its styles.
        let file = self.budget.is_none();
        let counted = self.held.is_some();
        let Some(a) = self.anims.get_mut(&id) else { return };
        let Some(e) = &a.effect else { return };
        // The new keyframes take the place of the old ones, which the budget has.
        if counted {
            meter::replace(e.frames.iter().map(|f| f.bytes).sum(), 0);
        }
        let (frames, props) = frames_of(e, &a.owner, base, parent, source, file);
        if let Some(e) = &mut a.effect {
            (e.frames, e.props) = (frames, props);
        }
    }

    /// Makes the values of the custom properties of an effect for its target.
    fn compile_custom(&mut self, id: AnimId, base: &ComputedStyle, parent: &ComputedStyle, source: &dyn KeyframeSource) {
        let Some(a) = self.anims.get_mut(&id) else { return };
        let Some(e) = &mut a.effect else { return };
        e.custom_frames.clear();
        e.customs.clear();
        let mut add = |place: usize, offset: f64, easing: Option<Easing>, composite: Option<Composite>, decls: &[Declaration]| {
            // Most keyframes have no custom property.
            if !decls.iter().any(|d| matches!(d.decl, Decl::Custom(..))) {
                return;
            }
            let values = source.keyframe_custom(decls, base, parent);
            for (name, _) in &values {
                if !e.customs.contains(name) {
                    e.customs.push(name.clone());
                }
            }
            e.custom_frames.push(CustomFrame { place, offset, easing, composite, values });
        };
        match (&e.body, &a.owner) {
            (Body::Transition, Owner::Transition { prop: Name::Custom(name), .. }) => e.customs.push(name.clone()),
            (Body::Rule, Owner::Css { name, .. }) => {
                for (i, k) in source.keyframes(name).into_iter().flat_map(|rule| &rule.frames).enumerate() {
                    add(i, k.offset as f64, k.easing.clone(), None, &k.declarations);
                }
            }
            (Body::Script(list), _) => {
                for (i, f) in list.iter().enumerate() {
                    add(i, f.offset, Some(f.easing.clone()), f.composite, &f.decls);
                }
            }
            _ => {}
        }
    }

    /// Counts the large values of the custom properties that the effects of an element hold. A script can give such values
    /// to many elements, and no style holds them. Without room in the budget the effects change no custom property.
    fn charge_texts(&mut self, node: Who, ids: &[AnimId], customs: &mut Vec<(Rc<str>, CustomValue)>) -> Option<Charge> {
        // The element has its old values until now.
        if let Some(el) = self.elements.get_mut(&node) {
            el._texts = None;
        }
        let frames = ids.iter().filter_map(|id| self.anims.get(id)?.effect.as_ref()).flat_map(|e| &e.custom_frames);
        let ends = self.owned.get(&node).into_iter().flatten().filter_map(|id| match &self.anims.get(id)?.owner {
            Owner::Transition { from: Value::Custom(from), to: Value::Custom(to), .. } => Some([from, to]),
            _ => None,
        });
        let values = frames.flat_map(|f| &f.values).chain(customs.iter()).map(|(_, v)| v).chain(ends.flatten());
        let bytes: usize = values.map(CustomValue::bytes).sum();
        // Usual values are small.
        if bytes < LARGE_TEXTS {
            return None;
        }
        let (budget, foreign) = self.budget.as_ref()?;
        let charge = Charge::take(budget, bytes, *foreign);
        if charge.is_none() {
            customs.clear();
            for id in ids {
                if let Some(e) = self.anims.get_mut(id).and_then(|a| a.effect.as_mut()) {
                    e.custom_frames.clear();
                    e.customs.clear();
                }
            }
        }
        charge
    }

    /// The custom properties of an element whose value with the effects is not the value of the base style. `until`
    /// is the argument of `compose`.
    fn compose_custom(&self, node: Who, t: f64, until: Option<AnimId>) -> CustomChanges {
        let Some(el) = self.elements.get(&node).filter(|el| !el.customs.is_empty()) else { return Vec::new() };
        let mut values = el.customs.clone();
        for id in self.stack(node) {
            let Some(a) = self.anims.get(&id) else { continue };
            let last = until == Some(id);
            if let (Some(e), true) = (&a.effect, a.replace != Replace::Removed || last) {
                if let Some(p) = e.timing.compute(a.local(t), a.play.rate).progress {
                    match (&e.body, &a.owner) {
                        (Body::Transition, Owner::Transition { prop: Name::Custom(name), from, to, .. }) => {
                            if let (Some(slot), Value::Custom(v)) = (values.iter_mut().find(|(n, _)| n == name), mix(from, to, p as f32)) {
                                slot.1 = v;
                            }
                        }
                        (Body::Transition, _) => {}
                        _ => {
                            apply_custom(e, &mut values, p);
                            for name in el.important.iter().flat_map(|i| &i.customs).filter(|n| e.customs.contains(n)) {
                                if let (Some(slot), Some(base)) = (values.iter_mut().find(|(n, _)| n == name), el.customs.iter().find(|(n, _)| n == name)) {
                                    slot.1 = base.1.clone();
                                }
                            }
                        }
                    }
                }
            }
            if last {
                break;
            }
        }
        values.into_iter().zip(&el.customs).filter(|(new, old)| new.1.text != old.1.text).map(|((name, v), _)| (name, v.text)).collect()
    }

    /// The ids of the animations with the target `node`, in the composite order.
    fn stack(&self, node: Who) -> Vec<AnimId> {
        let mut ids = self.targets.get(&node).cloned().unwrap_or_default();
        ids.sort_by_key(|id| self.anims.get(id).map(|a| a.order(*id)));
        ids
    }

    /// The base style of an element with its effects at the time `t`. With `until`, the effects after that
    /// animation do not apply, and that animation applies also if it is removed.
    fn compose(&self, node: Who, t: f64, until: Option<AnimId>) -> Option<ComputedStyle> {
        let el = self.elements.get(&node)?;
        let mut s = (**el.under()).clone();
        for id in self.stack(node) {
            let Some(a) = self.anims.get(&id) else { continue };
            let last = until == Some(id);
            if let (Some(e), true) = (&a.effect, a.replace != Replace::Removed || last) {
                let c = e.timing.compute(a.local(t), a.play.rate);
                if let Some(p) = c.progress {
                    match (&e.body, &a.owner) {
                        (Body::Transition, Owner::Transition { prop: Name::Prop(prop), from, to, .. }) => set(*prop, &mut s, &mix(from, to, p as f32)),
                        (Body::Transition, _) => {}
                        _ => apply_frames(e, (&e.frames, &e.props), &mut s, p, c.iteration.unwrap_or(0.0), el.important.as_deref(), el.under()),
                    }
                }
            }
            if last {
                break;
            }
        }
        // The values that depend on other properties, as the cascade computes them.
        s.opacity = s.opacity.clamp(0.0, 1.0);
        s.snap_lines(self.pixel_ratio);
        s.decorate_again();
        Some(s)
    }

    /// True if an animation of a script has the element or the pseudo-element as its target.
    pub(crate) fn has_script_effects(&self, node: Who) -> bool {
        self.targets.get(&node).is_some_and(|ids| ids.iter().any(|id| self.anims.get(id).and_then(|a| a.effect.as_ref()).is_some_and(|e| matches!(e.body, Body::Script(_)))))
    }

    /// The style of an element without a box with the effects of the animations of scripts now, for a script
    /// (`page::Core::style_of`). The cascade gives no effects to an element without a box, but the animations of
    /// scripts keep their target (Web Animations, section 5.3; Chrome does the same). The element has no transitions
    /// and no animations of CSS. The custom properties do not change. `base` is the style of the cascade. `None`: no
    /// animation of a script has the element as its target.
    pub(crate) fn sample(&self, node: Who, base: &ComputedStyle, parent: &ComputedStyle, source: &dyn KeyframeSource, important: Option<&Important>) -> Option<ComputedStyle> {
        if !self.has_script_effects(node) {
            return None;
        }
        let t = self.time();
        let mut s = base.clone();
        for id in self.stack(node) {
            let Some(a) = self.anims.get(&id).filter(|a| a.replace != Replace::Removed) else { continue };
            let Some(e) = a.effect.as_ref().filter(|e| matches!(e.body, Body::Script(_))) else { continue };
            let c = e.timing.compute(a.local(t), a.play.rate);
            let Some(p) = c.progress else { continue };
            let (frames, props) = frames_of(e, &a.owner, base, parent, source, false);
            apply_frames(e, (&frames, &props), &mut s, p, c.iteration.unwrap_or(0.0), important, base);
        }
        s.opacity = s.opacity.clamp(0.0, 1.0);
        s.snap_lines(self.pixel_ratio);
        s.decorate_again();
        Some(s)
    }

    /// The properties that the effects of an element can change.
    fn props(&self, node: Who) -> Vec<Prop> {
        let mut props: Vec<Prop> = Vec::new();
        for id in self.targets.get(&node).into_iter().flatten() {
            for p in self.anims.get(id).and_then(|a| a.effect.as_ref()).map(|e| &e.props).into_iter().flatten() {
                if !props.contains(p) {
                    props.push(*p);
                }
            }
        }
        props
    }

    fn start_transition(&mut self, node: Who, prop: Name, ends: (Value, Value), timing: (f64, f64, Easing), reversing: (Value, f64), t: f64) {
        let (from, to) = ends;
        let id = self.new_id();
        let (duration, delay, easing) = timing;
        let props = match &prop {
            Name::Prop(p) => vec![*p],
            Name::Custom(_) => Vec::new(),
        };
        let mut a = Anim::new(
            Owner::Transition { node, prop, generation: self.pass, owned: true, from, to, reversing_start: reversing.0, reversing_factor: reversing.1 },
            Some(0.0),
        );
        a.play.start = Some(t);
        a.effect = Some(Effect {
            target: Some(node.node),
            part: node.part,
            timing: Timing { delay, duration: Some(duration.max(0.0)), fill: Fill::Backwards, easing, ..Timing::default() },
            composite: Composite::Replace,
            accumulate: false,
            body: Body::Transition,
            default_easing: Easing::Linear,
            frames: Vec::new(),
            declared: props.clone(),
            props,
            custom_frames: Vec::new(),
            customs: Vec::new(),
            _charge: None,
        });
        self.anims.insert(id, a);
        self.owned.entry(node).or_default().push(id);
        self.attach(id);
        self.advance(id, t);
    }

    /// The running transition of a property of an element.
    fn running(&self, node: Who, name: &Name) -> Option<AnimId> {
        self.owned.get(&node)?.iter().copied().find(|id| matches!(self.anims.get(id).map(|a| &a.owner), Some(Owner::Transition { prop, .. }) if prop == name))
    }

    /// Starts, stops, or reverses the transition of a property whose value in the base style changed, or which has a
    /// running transition. `values` has the value before the change and the value after it.
    fn change(&mut self, node: Who, name: Name, running: Option<AnimId>, values: (Value, Value), base: &ComputedStyle, t: f64) {
        let (old_value, new_value) = values;
        let wanted = transition_for(base, &name).filter(|(duration, delay, ..)| duration.max(0.0) + delay > 0.0);
        let Some(id) = running else {
            let Some((duration, delay, easing, discrete)) = wanted else { return };
            if can_transition(&old_value, &new_value, discrete) {
                self.start_transition(node, name, (old_value.clone(), new_value), (duration, delay, easing), (old_value, 1.0), t);
            }
            return;
        };
        let Some(a) = self.anims.get(&id) else { return };
        let Owner::Transition { from, to, reversing_start, reversing_factor, .. } = &a.owner else { return };
        if *to == new_value && wanted.is_some() {
            return;
        }
        // The value changed again, or the style has no transition for the property: the transition
        // stops. A new transition starts from the value of now.
        let progress = a.effect.as_ref().and_then(|e| e.timing.compute(a.local(t), a.play.rate).progress).unwrap_or(1.0);
        let current = mix(from, to, progress as f32);
        let (old_to, old_start, old_factor) = (to.clone(), reversing_start.clone(), *reversing_factor);
        self.release(id, t, false);
        let Some((duration, delay, easing, discrete)) = wanted else { return };
        if !can_transition(&current, &new_value, discrete) {
            return;
        }
        let mut timing = (duration, delay, easing);
        let mut reversing = (current.clone(), 1.0);
        if new_value == old_start {
            // The transition goes back: it takes the part of the time that the first one used.
            let factor = (progress * old_factor + (1.0 - old_factor)).clamp(0.0, 1.0);
            timing.1 = if delay < 0.0 { delay * factor } else { delay };
            timing.0 = duration * factor;
            reversing = (old_to, factor);
        }
        self.start_transition(node, name, (current, new_value), timing, reversing, t);
    }

    /// The properties that the animations of an element change now. A transition of such a property does not start, as in
    /// Chrome. `source` has the rules of animations that have no values yet.
    fn animated_now(&self, node: Who, t: f64, base: &ComputedStyle, source: Option<&dyn KeyframeSource>) -> Vec<Prop> {
        let mut out = Vec::new();
        for a in self.targets.get(&node).into_iter().flatten().filter_map(|id| self.anims.get(id)) {
            let Some(e) = a.effect.as_ref().filter(|e| !matches!(e.body, Body::Transition) && a.replace != Replace::Removed) else { continue };
            if e.timing.compute(a.local(t), a.play.rate).progress.is_none() {
                continue;
            }
            match (&e.body, &a.owner, source) {
                (Body::Rule, Owner::Css { name, .. }, Some(source)) => {
                    let frames = source.keyframes(name).into_iter().flat_map(|rule| &rule.frames);
                    out.extend(frames.flat_map(|k| &k.declarations).flat_map(|d| longhands_of(d, base)));
                }
                (Body::Script(_), ..) => out.extend(&e.declared),
                _ => out.extend(&e.props),
            }
        }
        out
    }

    /// Gives the style of an element or of a pseudo-element with its effects. `style` is the style of the cascade. `slot` is the style
    /// slot: the style of the last pass. `starting` is the starting style (`@starting-style`): the style before
    /// the change of an element that had no style or no box. `again` gives the style of the cascade with other values of
    /// custom properties. `important` has the properties that no animation changes. See the comment of the module.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn restyle(
        &mut self,
        node: Who,
        style: ComputedStyle,
        slot: Option<&Rc<ComputedStyle>>,
        starting: Option<ComputedStyle>,
        parent: &ComputedStyle,
        source: &dyn KeyframeSource,
        again: &dyn Fn(&crate::css::custom::Effects) -> ComputedStyle,
        important: Option<Box<Important>>,
    ) -> ComputedStyle {
        self.dirty = true;
        self.unscanned = true;
        let t = self.time();
        let base = Rc::new(style);
        // The style before the change: the base style of the last pass. An element without effects has it in its slot.
        // An element that had no box starts a transition only from its starting style.
        let before = match (self.before_update(node), self.elements.get(&node)) {
            (Some(before), _) => before.cloned().or_else(|| starting.map(Rc::new)),
            (None, Some(el)) => Some(el.base.clone()),
            (None, None) => slot.filter(|s| s.display != Display::None).cloned().or_else(|| starting.map(Rc::new)),
        };
        // Most elements with effects have only transitions. These are the properties that the animations changed
        // before the pass: an animation that the pass ends is one of them.
        let ended = if before.is_some() && self.targets.contains_key(&node) { self.animated_now(node, t, &base, None) } else { Vec::new() };
        // An element without a box has no animations of `animation-name`. It has a box only while a transition
        // of `display` runs.
        let hidden = base.display == Display::None;
        let mark = self.events.len();
        let pass = self.pass;
        match self.elements.get_mut(&node) {
            Some(el) => {
                el.base = base.clone();
                el.pass = pass;
                el.important = important;
                el._lists = None;
            }
            None => {
                self.next_order += 1;
                self.elements.insert(node, Element { base: base.clone(), pass, order: self.next_order, customs: Vec::new(), shown: None, stale: false, important, waits: Vec::new(), _texts: None, _lists: None, count: Cell::default() });
            }
        }

        // The animations: one for each name of `animation-name` that has an `@keyframes` rule.
        let is_css = |a: Option<&Anim>| matches!(a.map(|a| &a.owner), Some(Owner::Css { .. }));
        let mut old: Vec<AnimId> = self.owned.get(&node).into_iter().flatten().copied().filter(|id| is_css(self.anims.get(id))).collect();
        for (i, name) in base.animation_name.0.iter().enumerate() {
            let Some(name) = name.as_ref().filter(|_| !hidden) else { continue };
            if source.keyframes(name).is_none() || !crate::css::select::use_steps(STEPS_PER_ANIMATION) {
                continue;
            }
            let paused_now = *base.animation_play_state.get(i) == AnimationPlayState::Paused;
            let found = old.iter().position(|id| matches!(self.anims.get(id).map(|a| &a.owner), Some(Owner::Css { name: n, .. }) if n == name));
            let id = match found {
                Some(at) => old.remove(at),
                None => {
                    let id = self.new_id();
                    let mut a = Anim::new(Owner::Css { node, name: name.clone(), index: i, owned: true, paused: paused_now, set: 0 }, Some(0.0));
                    if paused_now {
                        a.play.hold = Some(0.0);
                    } else {
                        a.play.start = Some(t);
                    }
                    a.effect = Some(Effect {
                        target: Some(node.node),
                        part: node.part,
                        timing: Timing::default(),
                        composite: Composite::Replace,
                        accumulate: false,
                        body: Body::Rule,
                        default_easing: Easing::EASE,
                        frames: Vec::new(),
                        props: Vec::new(),
                        declared: Vec::new(),
                        custom_frames: Vec::new(),
                        customs: Vec::new(),
                        _charge: None,
                    });
                    self.anims.insert(id, a);
                    self.owned.entry(node).or_default().push(id);
                    self.attach(id);
                    id
                }
            };
            let Some(a) = self.anims.get_mut(&id) else { continue };
            let tl = a.tl(t);
            let before = a.effect.as_ref().map(|e| (e.timing.clone(), e.default_easing.clone(), a.play.clone()));
            if let Owner::Css { index, paused, set, .. } = &mut a.owner {
                *index = i;
                if let Some(e) = &mut a.effect {
                    if *set & SET_DURATION == 0 {
                        e.timing.duration = Some((*base.animation_duration.get(i) as f64).max(0.0));
                    }
                    if *set & SET_DELAY == 0 {
                        e.timing.delay = *base.animation_delay.get(i) as f64;
                    }
                    if *set & SET_ITERATIONS == 0 {
                        e.timing.iterations = *base.animation_iteration_count.get(i) as f64;
                    }
                    if *set & SET_DIRECTION == 0 {
                        e.timing.direction = *base.animation_direction.get(i);
                    }
                    if *set & SET_FILL == 0 {
                        e.timing.fill = match *base.animation_fill_mode.get(i) {
                            AnimationFillMode::None => Fill::None,
                            AnimationFillMode::Forwards => Fill::Forwards,
                            AnimationFillMode::Backwards => Fill::Backwards,
                            AnimationFillMode::Both => Fill::Both,
                        };
                    }
                    // The keyframes of a script have their own timing functions.
                    if matches!(e.body, Body::Rule) {
                        e.default_easing = base.animation_timing_function.get(i).clone();
                        e.composite = (*base.animation_composition.get(i)).into();
                    }
                }
                // A change of `animation-play-state` wins over a call of `play` or `pause` before it.
                if *paused != paused_now {
                    *paused = paused_now;
                    let end = a.effect.as_ref().map_or(0.0, |e| e.timing.end_time());
                    let _ = if paused_now { a.play.pause(tl, end) } else { a.play.play(tl, end, false) };
                    a.play.ready(tl, end);
                    if a.watched() {
                        self.notes.changed.push(id);
                    }
                }
            }
            if before != a.effect.as_ref().map(|e| (e.timing.clone(), e.default_easing.clone(), a.play.clone())) {
                self.moved(id);
            }
            self.advance(id, t);
        }
        for id in old {
            self.release(id, t, hidden);
        }

        // The transitions: one for each property whose base value changed. The properties without a `Value`
        // change only at the middle of a transition, so they need `transition-behavior: allow-discrete`.
        if let Some(before) = before {
            let discrete = base.transition_behavior.0.contains(&TransitionBehavior::AllowDiscrete);
            let has_running = self.owned.contains_key(&node);
            let held = if self.targets.contains_key(&node) { self.animated_now(node, t, &base, Some(source)) } else { Vec::new() };
            // The properties with a `Value` come first, in their order; then the other properties.
            let others: &[Prop] = if discrete || has_running { Prop::ALL } else { &[] };
            let mut waits = Vec::new();
            for &p in ANIMATABLE.iter().chain(others.iter().filter(|p| !ANIMATABLE.contains(p))) {
                let name = Name::Prop(p);
                let running = if has_running { self.running(node, &name) } else { None };
                // A transition does not start for a property that an animation changes, or changed until this pass. A
                // running transition waits only while an animation changes the property: after that it must end at
                // the value of the style, also if no later pass comes.
                if running.is_some() && held.contains(&p) {
                    waits.push(p);
                }
                if !transitionable(p) || held.contains(&p) || (running.is_none() && (p.same(&before, &base) || ended.contains(&p))) {
                    continue;
                }
                self.change(node, name, running, (value_of(p, &before), value_of(p, &base)), &base, t);
            }
            if let Some(el) = self.elements.get_mut(&node) {
                el.waits = waits;
            }
            // The custom properties: the ones that `transition-property` names, and the ones with a transition.
            let mut names: Vec<Rc<str>> = Vec::new();
            for item in base.transition_property.0.iter() {
                if let TransitionProperty::Name(name) = item {
                    if name.starts_with("--") && !names.contains(name) {
                        names.push(name.clone());
                    }
                }
            }
            for id in self.owned.get(&node).into_iter().flatten() {
                if let Some(Owner::Transition { prop: Name::Custom(name), .. }) = self.anims.get(id).map(|a| &a.owner) {
                    if !names.contains(name) {
                        names.push(name.clone());
                    }
                }
            }
            for custom in names {
                let name = Name::Custom(custom.clone());
                let running = self.running(node, &name);
                let (old, new) = (before.custom.get(&*custom), base.custom.get(&*custom));
                if running.is_none() && (old == new || !source.is_registered(&custom)) {
                    continue;
                }
                let value = |text: Option<&Rc<str>>| Value::Custom(source.custom_value(&custom, text.cloned()));
                self.change(node, name, running, (value(old), value(new)), &base, t);
            }
        }

        let ids = self.targets.get(&node).cloned().unwrap_or_default();
        let mut customs: Vec<(Rc<str>, CustomValue)> = Vec::new();
        for &id in &ids {
            self.compile_custom(id, &base, parent, source);
            for name in self.anims.get(&id).and_then(|a| a.effect.as_ref()).into_iter().flat_map(|e| &e.customs) {
                if !customs.iter().any(|(n, _)| n == name) {
                    customs.push((name.clone(), source.custom_value(name, base.custom.get(&**name).cloned())));
                }
            }
        }
        let texts = self.charge_texts(node, &ids, &mut customs);
        if let Some(el) = self.elements.get_mut(&node) {
            el._texts = texts;
            el.customs = customs;
            (el.shown, el.stale) = (None, false);
        }
        let effects = self.compose_custom(node, t, None);
        let mut under = base.clone();
        if !effects.is_empty() {
            under = Rc::new(again(&effects));
            if let Some(el) = self.elements.get_mut(&node) {
                el.shown = Some((effects, under.clone()));
            }
        }
        for id in ids {
            self.compile(id, &under, parent, source);
        }
        let out = self.compose(node, t, None).unwrap_or_else(|| (*base).clone());
        if hidden && out.display == Display::None {
            // No transition of `display` keeps the box: the element has no effects, and no event tells it. Its
            // style is the style of the cascade, as in a pass that finds the element without effects: a transition
            // that this pass started must not show in it.
            self.events.truncate(mark);
            self.drop_part(node);
            return (*base).clone();
        } else if !self.targets.contains_key(&node) && !self.owned.contains_key(&node) {
            self.elements.remove(&node);
        }
        // The style of the result has the lists of the kept styles from now on, and the page counts them there.
        let (counted, file) = (self.held.is_some(), self.budget.is_none());
        if let Some(el) = self.elements.get_mut(&node) {
            el._lists = Some((el.base.borrowed(&el.base, None), el.shown.as_ref().map(|s| s.1.borrowed(&s.1, None))));
            let old = el.count.replace((0, false)).0;
            if !file {
                meter::replace(if counted { old } else { 0 }, meter::STYLE * (1 + el.shown.iter().count()));
            }
        }
        out
    }

    /// Removes the animations that are replaced (Web Animations, section 5.5): a finished animation of a script
    /// whose properties are all set by later animations of its target.
    fn remove_replaced(&mut self, t: f64) {
        let nodes: Vec<Who> = self.targets.keys().copied().collect();
        for node in nodes {
            let mut covered: Vec<Prop> = Vec::new();
            let mut covered_customs: Vec<Rc<str>> = Vec::new();
            let mut removed = Vec::new();
            for id in self.stack(node).into_iter().rev() {
                let Some(a) = self.anims.get_mut(&id) else { continue };
                let Some(e) = &a.effect else { continue };
                if a.replace == Replace::Removed {
                    continue;
                }
                let props = if matches!(e.body, Body::Script(_)) { e.declared.clone() } else { e.props.clone() };
                let replaceable = !a.owned() && a.replace == Replace::Active && a.origin.is_some() && a.play.state(a.origin.map(|o| t - o), e.timing.end_time()) == PlayState::Finished;
                let customs = e.customs.clone();
                if replaceable && props.iter().all(|p| covered.contains(p)) && customs.iter().all(|n| covered_customs.contains(n)) {
                    a.replace = Replace::Removed;
                    if a.watched() {
                        let tl = a.tl(t);
                        removed.push(PlaybackEvent { id, kind: PlaybackKind::Remove, current: a.play.current(tl), timeline: tl, scripted: false });
                        self.notes.changed.push(id);
                    }
                    continue;
                }
                for p in props {
                    if !covered.contains(&p) {
                        covered.push(p);
                    }
                }
                covered_customs.extend(customs);
            }
            // The walk went from the top of the stack: the events go out in the composite order.
            self.notes.events.extend(removed.into_iter().rev());
        }
    }

    /// Drops the animations that no script holds and that have no effect now, and tells the bindings each change
    /// of the relevance of an animation.
    fn sweep(&mut self, t: f64) {
        let mut dead = Vec::new();
        for (id, a) in self.anims.iter_mut() {
            let relevant = a.relevant(t);
            let watched = a.watched();
            if watched && relevant != a.was_relevant {
                self.notes.changed.push(*id);
            }
            a.was_relevant = relevant;
            if !watched && !relevant && !a.owned() && a.play.pending == Pending::None {
                dead.push(*id);
            }
        }
        for id in dead {
            self.delete(id);
        }
    }

    /// Moves the time to `now`: does the pending tasks of the animations, makes the events, removes the
    /// transitions that ended, and writes the style of each element with an effect into its style slot. With
    /// `restyle_follows` the cascade runs after this call, so the function does not write the slots. Returns the
    /// damage (`None`, `Paint`, or `Layout`), and for each element whose new style needs no layout the old and the
    /// new style of its slot. For each element with a change of an inherited property, the function asks the
    /// document for new styles for the descendants.
    ///
    /// The function makes a style for each element in each frame, so it counts for the layout limit as a pass of the
    /// cascade does: each new style goes to `meter::replace`, with the bytes that the page counted for the style before
    /// it (`ComputedStyle::counted`). When `meter::over()` is true, the function writes no more slots and puts the old styles back
    /// into the slots that it wrote. The caller starts the meter.
    pub(crate) fn tick(&mut self, now: f64, dom: &mut Dom, restyle_follows: bool) -> (Damage, Vec<Patch>) {
        let mut damage = Damage::None;
        let mut patches = Vec::new();
        if self.anims.is_empty() || (now == self.now && !self.dirty) {
            self.now = now;
            return (damage, patches);
        }
        self.now = now;
        self.dirty = false;
        self.busy = false;
        self.unscanned = true;
        let t = self.time();
        let ids: Vec<AnimId> = self.anims.keys().copied().collect();
        for &id in &ids {
            let Some(a) = self.anims.get_mut(&id) else { continue };
            let (tl, end) = (a.tl(t), a.end());
            if a.play.pending != Pending::None {
                if a.play.ready(tl, end) && a.watched() {
                    self.notes.changed.push(id);
                }
            } else {
                a.play.update_finished(tl, end, false);
            }
            self.notify(id, t);
        }
        let mut nodes: Vec<(u64, Who)> = self.elements.iter().map(|(n, el)| (el.order, *n)).collect();
        nodes.sort_by_key(|x| x.0);
        // The properties before the transitions that end leave their elements.
        let props: Vec<Vec<Prop>> = nodes.iter().map(|(_, n)| self.props(*n)).collect();
        for (_, node) in &nodes {
            // The animations of an element get their events before its transitions.
            let mut owned = self.owned.get(node).cloned().unwrap_or_default();
            owned.sort_by_key(|id| self.anims.get(id).map(|a| std::cmp::Reverse(a.order(*id).0)));
            for id in owned {
                self.advance(id, t);
            }
        }
        self.remove_replaced(t);
        let mut room = crate::layout::TRANSFORM_WALK;
        // The slots that this frame wrote, with the styles before it.
        let mut written: Vec<(Who, Rc<ComputedStyle>)> = Vec::new();
        for ((_, node), props) in nodes.iter().zip(props) {
            if restyle_follows {
                continue;
            }
            if meter::over() {
                break;
            }
            let node = *node;
            // The animation of a property stopped, and a transition of the property waited for that.
            if let Some(base) = self.elements.get(&node).filter(|el| !el.waits.is_empty()).map(|el| el.base.clone()) {
                let held = self.animated_now(node, t, &base, None);
                let running = |p: Prop| self.running(node, &Name::Prop(p)).is_some();
                let mut waits = self.elements.get(&node).map_or_else(Vec::new, |el| el.waits.clone());
                waits.retain(|p| running(*p));
                if waits.iter().any(|p| !held.contains(p)) {
                    waits.retain(|p| held.contains(p));
                    crate::dom::request_restyle(dom, node.node);
                }
                if let Some(el) = self.elements.get_mut(&node) {
                    el.waits = waits;
                }
            }
            // A custom property that changed gives the element and its descendants new styles: the cascade runs.
            if self.elements.get(&node).is_some_and(|el| !el.customs.is_empty()) {
                let effects = self.compose_custom(node, t, None);
                if let Some(el) = self.elements.get_mut(&node).filter(|el| el.shown.as_ref().map_or(&[][..], |s| &s.0) != effects) {
                    el.stale = true;
                    crate::dom::request_restyle(dom, node.node);
                    continue;
                }
            }
            let Some(old) = node.style(dom).cloned() else { continue };
            let Some(new) = self.compose(node, t, None) else { continue };
            // The largest damage of a property whose value changed. A property without a `Value` counts as changed.
            let differs = |p: Prop| match (get(p, &old), get(p, &new)) {
                (Some(a), Some(b)) => a != b,
                _ => !p.same(&old, &new),
            };
            let d = props.iter().filter(|p| differs(**p)).map(|p| damage_of(*p)).max().unwrap_or(Damage::None);
            if d == Damage::None {
                continue;
            }
            let new = Rc::new(new);
            let bytes = match node.part {
                Part::Element => new.count_in(dom.flat_parent_element(node.node).and_then(|p| dom.style(p)).map(|s| &**s), false),
                _ => new.count_in(dom.style(node.node).map(|s| &**s), false),
            };
            meter::replace(old.counted(), bytes);
            // An element with small lists does not need the record.
            if self.budget.is_some() && self.elements.get(&node).is_some_and(|el| !el.count.get().1) {
                self.retired.push((Rc::downgrade(&old), old.borrowed(&new, None)));
            }
            written.push((node, old.clone()));
            node.set_style(dom, new.clone());
            // The content of a pseudo-element has the style of the pseudo-element: no other style reads it.
            if d == Damage::Inherit && node.part == Part::Element {
                crate::dom::request_restyle(dom, node.node);
            } else if node.part == Part::Element {
                restyle_readers(dom, node.node);
            }
            // A filter that becomes `none`, or the reverse, changes the containing blocks: `same_layout` is false.
            // The box of a pseudo-element has no descendants that a transform can move, but the columns do not break
            // it with a transform.
            if matches!(d, Damage::Paint | Damage::Inherit)
                && old.same_layout(&new)
                && !(if node.part == Part::Element {
                    crate::layout::transform_moves_boxes(dom, node.node, &old, &new, &mut room)
                } else {
                    crate::layout::transform_in_columns(dom, Some(node.node), &old, &new, &mut room)
                })
            {
                patches.push((old, new));
                damage = damage.max(Damage::Paint);
            } else {
                damage = damage.max(Damage::Layout);
            }
        }
        // The new styles of this frame are larger than the limit. The page refuses them, so the slots get the styles
        // that the page counted again: a frame leaves no style that no pass counts.
        if meter::over() {
            for (node, old) in written {
                node.set_style(dom, old);
            }
        }
        self.sweep(t);
        if !restyle_follows && !meter::over() {
            // An element whose effects ended has its base values in the slot now. Before a cascade pass the element
            // stays: its slot has the values of the last frame, and `restyle` needs its base style. A frame that
            // stopped did not write each slot, and the next pass of the cascade computes all styles.
            let (targets, owned) = (&self.targets, &self.owned);
            self.elements.retain(|n, el| el.stale || targets.contains_key(n) || owned.contains_key(n));
        }
        (damage, patches)
    }

    /// The time at which the page must call `pump` again for the effects, or `None` if no effect needs it.
    pub(crate) fn next_wake(&self) -> Option<f64> {
        self.wake(true)
    }

    /// The time of the next `tick` that can change a style. No one listens to the events.
    pub(crate) fn next_change(&self) -> Option<f64> {
        self.wake(false)
    }

    fn wake(&self, events: bool) -> Option<f64> {
        if !self.events.is_empty() || self.has_notes() {
            return Some(self.now);
        }
        let t = self.time();
        self.anims.values().filter_map(|a| a.wake(t, events)).reduce(f64::min).map(|w| self.now + (w - t))
    }

    /// The bytes of the styles and of the custom properties that the effects hold.
    pub(crate) fn bytes(&self) -> usize {
        let effects = self.anims.values().filter_map(|a| a.effect.as_ref());
        let frames = effects.flat_map(|e| e.custom_frames.iter().flat_map(|f| &f.values).map(|(_, v)| v.bytes()));
        let bases = self.elements.values().map(|el| el.customs.iter().map(|(_, v)| v.bytes()).sum::<usize>());
        self.style_bytes() + frames.chain(bases).sum::<usize>()
    }

    /// The bytes of the styles that the animator keeps, and of the values of the transitions. No style of an element
    /// counts them: a kept style is no owner of the lists that it has from the cascade (`ComputedStyle::kept_bytes`).
    fn style_bytes(&self) -> usize {
        let bases = self.elements.values().map(Element::bytes);
        self.anims.values().map(|a| self.anim_bytes(a)).chain(bases).sum()
    }

    /// The bytes of the keyframes of an animation, and of the values of a transition.
    fn anim_bytes(&self, a: &Anim) -> usize {
        let frames: usize = a.effect.iter().flat_map(|e| &e.frames).map(|f| f.bytes).sum();
        let ends = match &a.owner {
            Owner::Transition { node, from, to, reversing_start, .. } => {
                let base = self.elements.get(node).map(|el| &el.base);
                [from, to, reversing_start].into_iter().map(|v| v.bytes(base)).sum()
            }
            _ => 0,
        };
        frames + ends
    }

    /// The bytes of the animations that have no effect now and that live only while a script has their objects
    /// (`sweep`). A collection of the engine frees the ones whose objects have no reference.
    pub(crate) fn garbage_bytes(&self) -> usize {
        let t = self.time();
        let kept = |a: &&Anim| a.watched() && !a.relevant(t) && !a.owned() && a.play.pending == Pending::None;
        self.anims.values().filter(kept).map(|a| self.anim_bytes(a)).sum()
    }

    /// The engine collected: drops the animations whose objects went away.
    pub(crate) fn collected(&mut self) {
        self.sweep(self.time());
    }

    /// Puts the styles that the animator keeps into the layout budget (docs/browser-design.md, section 9, "The layout
    /// limit"). The page calls it after each pass of the cascade and after each frame, when the style slots have their
    /// new styles. Returns false if the budget has no room: the page refuses the document.
    pub(crate) fn settle(&mut self) -> bool {
        let Some((budget, foreign)) = &self.budget else { return true };
        let (budget, foreign) = (budget.clone(), *foreign);
        self.retired.retain(|(style, _)| style.strong_count() != 0);
        let old = self.held.take().map_or(0, |c| c.bytes());
        // Styles that became smaller always fit.
        let take = |bytes: usize| if bytes <= old { Some(Charge::force(&budget, bytes, foreign)) } else { Charge::take(&budget, bytes, foreign) };
        self.held = take(self.style_bytes());
        if self.held.is_none() {
            // The cascade stopped animations in this pass, and the next frame drops them: their keyframes go away now.
            self.sweep(self.time());
            self.held = take(self.style_bytes());
        }
        self.held.is_some()
    }

    /// The page refused the document: the budget has nothing of the animator until the next pass of the cascade.
    /// The kept styles go away, as the styles of the nodes do: the next pass of the cascade computes all styles and
    /// makes the kept styles of each element with an effect again. A pass that stops does not reach each element, so a
    /// kept style that stays would be a style that no pass counts.
    pub(crate) fn unsettle(&mut self) {
        self.held = None;
        self.elements.clear();
        self.retired.clear();
        for e in self.anims.values_mut().filter_map(|a| a.effect.as_mut()) {
            e.frames = Vec::new();
        }
    }

    /// The work of one frame in steps of the drawings of SVG (`svg::sheet`): the effects read the lists in the keyframes.
    pub(crate) fn frame_steps(&self) -> u64 {
        let effects = self.anims.values().filter_map(|a| a.effect.as_ref());
        effects.map(|e| STEPS_PER_ANIMATION + 64 * e.props.len() as u64 + e.frames.iter().map(|f| 8 + f.style.list_bytes() as u64 / 8).sum::<u64>()).sum()
    }

    pub(crate) fn take_events(&mut self) -> Vec<EffectEvent> {
        std::mem::take(&mut self.events)
    }

    // ---- The interface for the bindings (`js/animations.rs`) ----

    pub(crate) fn has_notes(&self) -> bool {
        !self.notes.changed.is_empty() || !self.notes.events.is_empty() || !self.notes.gone.is_empty()
    }

    pub(crate) fn take_notes(&mut self) -> Notes {
        let mut notes = std::mem::take(&mut self.notes);
        notes.changed.sort_unstable();
        notes.changed.dedup();
        notes
    }

    /// Makes an idle animation of a script without an effect. `None`: the document has too many animations.
    pub(crate) fn create(&mut self, origin: Option<f64>, token: &Rc<()>) -> Option<AnimId> {
        if self.scripted >= MAX_SCRIPT_ANIMATIONS {
            self.sweep(self.time());
            if self.scripted >= MAX_SCRIPT_ANIMATIONS {
                return None;
            }
        }
        self.dirty = true;
        let id = self.new_id();
        let mut a = Anim::new(Owner::Script, origin);
        a.token = Some(Rc::downgrade(token));
        self.anims.insert(id, a);
        self.scripted += 1;
        Some(id)
    }

    /// Gives an animation of CSS to a new `Animation` object. False: the animator has no such animation.
    pub(crate) fn adopt(&mut self, id: AnimId, token: &Rc<()>) -> bool {
        if self.scripted >= MAX_SCRIPT_ANIMATIONS {
            return false;
        }
        let t = self.time();
        match self.anims.get_mut(&id) {
            Some(a) => {
                if a.token.is_none() {
                    self.scripted += 1;
                }
                a.token = Some(Rc::downgrade(token));
                a.was_relevant = a.relevant(t);
                true
            }
            None => false,
        }
    }

    pub(crate) fn target(&self, id: AnimId) -> Option<NodeId> {
        self.anims.get(&id)?.effect.as_ref()?.target
    }

    /// Sets or removes the effect of an animation. Returns the old target and the new target: their styles
    /// must be made again.
    pub(crate) fn set_effect(&mut self, id: AnimId, init: Option<EffectInit>) -> [Option<NodeId>; 2] {
        let t = self.time();
        self.dirty = true;
        self.unscanned = true;
        let old_target = self.target(id);
        self.detach(id);
        let Some(a) = self.anims.get_mut(&id) else { return [None, None] };
        let old = a.effect.take();
        a.effect = init.map(|i| {
            let (body, default_easing, charge, declared, customs) = match (i.frames, old) {
                (Some(frames), _) => {
                    let (declared, customs) = (declared_props(&frames), declared_customs(&frames));
                    (Body::Script(frames), Easing::Linear, i.charge, declared, customs)
                }
                (None, Some(e)) => (e.body, e.default_easing, e._charge, e.declared, e.customs),
                (None, None) => (Body::Script(Vec::new()), Easing::Linear, None, Vec::new(), Vec::new()),
            };
            Effect { target: i.target, part: i.part, timing: i.timing, composite: i.composite, accumulate: i.accumulate, body, default_easing, frames: Vec::new(), props: Vec::new(), declared, custom_frames: Vec::new(), customs, _charge: charge }
        });
        let (tl, end) = (a.tl(t), a.end());
        a.play.update_finished(tl, end, false);
        let new_target = a.effect.as_ref().and_then(|e| e.target);
        self.attach(id);
        self.notify(id, t);
        self.advance(id, t);
        [old_target, new_target]
    }

    pub(crate) fn timing(&self, id: AnimId) -> Option<Timing> {
        Some(self.anims.get(&id)?.effect.as_ref()?.timing.clone())
    }

    /// Sets the timing of the effect of an animation. `set` has the members that the script gave.
    pub(crate) fn set_timing(&mut self, id: AnimId, timing: Timing, set: u8) {
        let t = self.time();
        self.dirty = true;
        self.unscanned = true;
        let Some(a) = self.anims.get_mut(&id) else { return };
        let Some(e) = &mut a.effect else { return };
        e.timing = timing;
        if let Owner::Css { set: s, .. } = &mut a.owner {
            *s |= set;
        }
        let (tl, end) = (a.tl(t), a.end());
        a.play.update_finished(tl, end, false);
        self.notify(id, t);
        self.advance(id, t);
    }

    /// Does an operation of the `Animation` interface. `Ok(true)`: a `cancel` of an animation that was not idle.
    pub(crate) fn op(&mut self, id: AnimId, op: AnimOp) -> Result<bool, Refused> {
        let t = self.time();
        self.dirty = true;
        self.unscanned = true;
        let Some(a) = self.anims.get_mut(&id) else { return Ok(false) };
        let (tl, end) = (a.tl(t), a.end());
        let mut was = false;
        match op {
            AnimOp::Play => a.play.play(tl, end, true)?,
            AnimOp::Pause => a.play.pause(tl, end)?,
            AnimOp::Finish => a.play.finish(tl, end)?,
            AnimOp::Reverse => a.play.reverse(tl, end)?,
            AnimOp::UpdateRate(r) => a.play.update_rate(tl, end, r),
            AnimOp::SetCurrent(c) => a.play.set_current(tl, end, c)?,
            AnimOp::SetStart(s) => a.play.set_start(tl, end, s),
            AnimOp::SetRate(r) => a.play.set_rate(tl, end, r),
            AnimOp::Persist => a.replace = Replace::Persisted,
            AnimOp::SetTimeline(origin) => {
                a.origin = origin;
                let new = a.tl(t);
                a.play.set_timeline(tl, new, end);
            }
            AnimOp::Cancel => was = self.cancel(id, t, true),
        }
        self.notify(id, t);
        self.advance(id, t);
        // A transition that a script canceled is not a running transition of its element.
        if matches!(op, AnimOp::Cancel) && matches!(self.anims.get(&id).map(|a| &a.owner), Some(Owner::Transition { .. })) {
            self.disown(id);
        }
        Ok(was)
    }

    pub(crate) fn info(&self, id: AnimId) -> Option<Info> {
        let t = self.time();
        let a = self.anims.get(&id)?;
        let tl = a.tl(t);
        let (kind, name) = match &a.owner {
            Owner::Script => (0, String::new()),
            Owner::Css { name, .. } => (1, name.to_string()),
            Owner::Transition { prop, .. } => (2, prop.text().to_string()),
        };
        Some(Info {
            part: a.effect.as_ref().map_or(Part::Element, |e| e.part),
            state: a.state(t),
            pending: a.play.pending != Pending::None,
            current: a.play.current(tl),
            start: a.play.start,
            rate: a.play.pending_rate.unwrap_or(a.play.rate),
            replace: a.replace,
            relevant: a.relevant(t),
            kind,
            composite: a.effect.as_ref().map_or(Composite::Replace, |e| e.composite),
            name,
        })
    }

    /// The local time and the playback rate of an animation, for the calculated timing of its effect.
    pub(crate) fn local(&self, id: AnimId) -> Option<(Option<f64>, f64)> {
        let a = self.anims.get(&id)?;
        Some((a.local(self.time()), a.play.rate))
    }

    /// The relevant animations whose target passes `filter`, in the composite order. `filter` gets the element
    /// of the target, and true if the target is a pseudo-element of it. `place` gives the place of an element in
    /// the tree: the transitions and the animations of CSS of an earlier element come first, and the ones of an
    /// element come before the ones of its pseudo-elements.
    pub(crate) fn list(&self, filter: &dyn Fn(NodeId, bool) -> bool, place: &dyn Fn(NodeId) -> usize) -> Vec<AnimId> {
        let t = self.time();
        // The key of the order: the class, the place of the element, the part, and the order in the class.
        type Key<'a> = (u8, usize, Part, u64, &'a str, AnimId);
        let mut out: Vec<(Key, AnimId)> = Vec::new();
        for (id, a) in &self.anims {
            let Some(target) = a.effect.as_ref().and_then(|e| e.who()) else { continue };
            if !a.relevant(t) || !filter(target.node, target.part != Part::Element) {
                continue;
            }
            let (class, sub, name, _) = a.order(*id);
            let (at, part) = match &a.owner {
                Owner::Css { node, owned: true, .. } | Owner::Transition { node, owned: true, .. } => (place(node.node), node.part),
                _ => (0, Part::Element),
            };
            out.push(((class, at, part, sub, name, *id), *id));
        }
        out.sort();
        out.into_iter().map(|x| x.1).collect()
    }

    /// The keyframes of an effect whose values come from CSS, with the values of its target: the offset, the
    /// timing function, the style, and the properties. `None`: the keyframes are the keyframes of a script.
    pub(crate) fn css_frames(&self, id: AnimId) -> Option<Vec<CssFrame>> {
        let a = self.anims.get(&id)?;
        let e = a.effect.as_ref()?;
        match (&e.body, &a.owner) {
            (Body::Script(_), _) => None,
            (Body::Transition, Owner::Transition { node, prop, from, to, .. }) => {
                let base = self.elements.get(node).map(|el| (*el.base).clone())?;
                let frame = |offset: f64, v: &Value| {
                    let mut s = base.clone();
                    let (mut props, mut customs) = (Vec::new(), Vec::new());
                    match (prop, v) {
                        (Name::Prop(prop), v) => {
                            set(*prop, &mut s, v);
                            props.push(*prop);
                        }
                        (Name::Custom(name), Value::Custom(v)) => customs.push((name.clone(), v.text.clone().unwrap_or_else(|| "".into()))),
                        _ => {}
                    }
                    (offset, Easing::Linear, s, props, customs)
                };
                Some(vec![frame(0.0, from), frame(1.0, to)])
            }
            (Body::Rule, _) => {
                // A keyframe has a place in `custom_frames` only if it has custom properties.
                let mut customs = e.custom_frames.iter().peekable();
                let mut out = Vec::with_capacity(e.frames.len());
                for f in &e.frames {
                    let own = customs.next_if(|c| c.place == out.len()).into_iter().flat_map(|c| &c.values);
                    let own = own.map(|(name, v)| (name.clone(), v.text.clone().unwrap_or_else(|| "".into()))).collect();
                    out.push((f.offset, f.easing.clone().unwrap_or_else(|| e.default_easing.clone()), f.style.clone(), f.props.clone(), own));
                }
                Some(out)
            }
            _ => None,
        }
    }

    /// The style of the target of an animation with the effects up to that animation, and the properties of the
    /// animation (`commitStyles`), with the values of its custom properties. `None`: the target has no style.
    pub(crate) fn committed(&self, id: AnimId) -> Option<Committed> {
        let e = self.anims.get(&id)?.effect.as_ref()?;
        let node = e.who()?;
        let style = self.compose(node, self.time(), Some(id))?;
        let values = self.compose_custom(node, self.time(), Some(id));
        let own = |name: &Rc<str>| {
            let text = match values.iter().find(|(n, _)| n == name) {
                Some((_, text)) => text.clone(),
                None => self.elements.get(&node)?.base.custom.get(&**name).cloned(),
            };
            let text = text?;
            Some((name.clone(), if crate::css::functions::is_tainted(&text) { crate::css::functions::without_marks(&text).into() } else { text }))
        };
        Some((node.node, style, e.props.clone(), e.customs.iter().filter_map(own).collect()))
    }

    /// The part of the target of the effect of an animation.
    pub(crate) fn part(&self, id: AnimId) -> Option<Part> {
        Some(self.anims.get(&id)?.effect.as_ref()?.part)
    }
}

/// Samples the effects of the page at the time of the Clock and marks the stages that must run again.
/// `Page::pump` calls it before style and layout.
pub(crate) fn sample(core: &mut Core, dom: &mut Dom) {
    let now = core.script_clock();
    core.animator.zero = core.time_origin();
    if core.layout_refused {
        // The page refused the styles of the document, so a frame writes no style: the frames must not fill the
        // nodes with styles that no pass counts. A frame that can change a style is a change of the document: the
        // page tries again, and that pass of the cascade makes the styles of the effects in its limit.
        let due = core.animator.next_change().is_some_and(|at| at <= now);
        core.animator.tick(now, dom, true);
        core.layout_dirty |= due;
        return;
    }
    let restyle_follows = core.full_restyle_follows(dom);
    // The styles of one frame can be larger than the styles before them by the room of the layout limit.
    meter::begin(core.frame_room(dom));
    let (damage, patches) = core.animator.tick(now, dom, restyle_follows);
    if meter::end().1 {
        core.refuse_layout(dom);
        return;
    }
    match damage {
        Damage::None => {}
        Damage::Inherit | Damage::Layout => core.layout_dirty = true,
        // Only paint properties changed: the fragment tree stays, and its fragments get the new styles.
        // The page counts the new styles for the layout limit there.
        Damage::Paint => {
            if !core.patch_styles(dom, &patches) {
                return;
            }
        }
    }
    // The old styles of the slots went away: a list that only a kept style has now counts for the animator.
    drop(patches);
    if !core.animator.settle() {
        core.refuse_layout(dom);
    }
}

impl Page {
    /// Dispatches the events of the transitions and of the animations.
    pub(crate) fn dispatch_effect_events(&mut self) {
        for e in self.c.animator.take_events() {
            if !self.dom.is_connected(e.node) {
                continue;
            }
            let transition = e.kind.starts_with("transition");
            let event = DomEvent::new(e.kind, true, false)
                .interface(if transition { "TransitionEvent" } else { "AnimationEvent" })
                .with(if transition { "propertyName" } else { "animationName" }, EventField::Text(e.name))
                .with("elapsedTime", EventField::Number(e.elapsed))
                .with("pseudoElement", EventField::Text(e.part.selector().to_string()));
            self.dispatch_event(e.node, event);
        }
        self.animation_notes();
    }

    /// Gives the bindings the changes of the animations that scripts hold: the promises of the `Animation`
    /// objects settle, and their events go out (`hooks.animationsUpdate` of `js/animations.js`).
    fn animation_notes(&mut self) {
        if !self.c.animator.has_notes() {
            return;
        }
        // The promises settle in a first task, so their reactions run before the events of the same frame.
        let mut notes = self.c.animator.take_notes();
        let changed = Notes { changed: std::mem::take(&mut notes.changed), ..Notes::default() };
        self.task(move |vm| crate::js::animations::deliver(vm, changed, false));
        self.task(move |vm| crate::js::animations::deliver(vm, notes, true));
    }
}
