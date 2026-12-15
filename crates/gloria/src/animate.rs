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

use crate::css::properties::{shorthand, Declaration, Prop};
use crate::css::sheet::Keyframes;
use crate::css::values::{CssColor, LP};
use crate::dom::{Dom, DomTree, NodeId};
use crate::geom::Color;
use crate::layout::tree::Patch;
use crate::page::{Core, DomEvent, EventField, Page};
use crate::style::*;
use std::collections::HashMap;
use std::rc::Rc;

/// The time between two frames while an effect runs.
pub const FRAME_MS: f64 = 16.0;

// ---- Timing functions ----

/// The output of a timing function for an input from 0 to 1.
pub fn ease(easing: &Easing, t: f64) -> f64 {
    match *easing {
        Easing::Linear => t,
        Easing::CubicBezier(x1, y1, x2, y2) => cubic_bezier(x1 as f64, y1 as f64, x2 as f64, y2 as f64, t),
        Easing::Steps(count, position) => {
            let n = count as f64;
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
    Num2([f32; 2]),
    Transform(Rc<[TransformOp<LP>]>),
    /// Shadows. Their colors are resolved.
    Shadows(Rc<[Shadow]>),
    /// A filter list. The colors of the shadows are resolved.
    Filters(Rc<[FilterFn<f32>]>),
    Visibility(Visibility),
    LineHeight(LineHeight),
}

/// A field of `ComputedStyle` that has a `Value`.
trait Animate: Sized {
    /// The value of the field. `style` gives `currentColor`.
    fn value(&self, style: &ComputedStyle) -> Value;
    fn from_value(v: &Value) -> Option<Self>;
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
animate_plain!([f32; 2], Num2);
animate_plain!(Rc<[TransformOp<LP>]>, Transform);
animate_plain!(Visibility, Visibility);
animate_plain!(LineHeight, LineHeight);

/// `column-count`: an integer, or `auto`, which has no values between it and an integer.
impl Animate for Option<i32> {
    fn value(&self, _style: &ComputedStyle) -> Value {
        match self {
            Some(n) => Value::Num(*n as f32),
            None => Value::Size(Size::Auto),
        }
    }
    fn from_value(v: &Value) -> Option<Option<i32>> {
        match v {
            Value::Num(n) => Some(Some((n.round() as i32).max(1))),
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

macro_rules! animatable {
    ($($prop:ident => $field:ident,)*) => {
        /// The properties that have a `Value`. A transition is possible only for them.
        pub(crate) const ANIMATABLE: &[Prop] = &[$(Prop::$prop),*];

        /// The value of a property in a style, or `None` for a property that is not in `ANIMATABLE`.
        pub(crate) fn get(p: Prop, s: &ComputedStyle) -> Option<Value> {
            match p {
                $(Prop::$prop => Some(s.$field.value(s)),)*
                _ => None,
            }
        }

        fn set_field(p: Prop, s: &mut ComputedStyle, v: &Value) {
            match p {
                $(Prop::$prop => if let Some(x) = Animate::from_value(v) { s.$field = x; },)*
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
    OutlineColor => outline_color,
    OutlineWidth => outline_width,
    OutlineOffset => outline_offset,
    TextDecorationColor => text_decoration_color,
    FlexGrow => flex_grow,
    FlexShrink => flex_shrink,
    FlexBasis => flex_basis,
    RowGap => row_gap,
    ColumnGap => column_gap,
    ColumnCount => column_count,
    ColumnWidth => column_width,
    ColumnRuleColor => column_rule_color,
    ColumnRuleWidth => column_rule_width,
    BoxShadow => box_shadow,
    TextShadow => text_shadow,
    Filter => filter,
    BackdropFilter => backdrop_filter,
    Transform => transform,
    TransformOrigin => transform_origin,
    Translate => translate,
    Rotate => rotate,
    Scale => scale,
    ObjectPosition => object_position,
    Color => color,
    FontSize => font_size,
    LineHeight => line_height,
    LetterSpacing => letter_spacing,
    WordSpacing => word_spacing,
    TextIndent => text_indent,
    BorderSpacing => border_spacing,
    Visibility => visibility,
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
            | P::RowGap | P::ColumnGap | P::ColumnWidth | P::ColumnRuleWidth
    )
}

fn set(p: Prop, s: &mut ComputedStyle, v: &Value) {
    if non_negative(p) {
        let lp = |l: LP| if l.percent == 0.0 { LP::px(l.px.max(0.0)) } else { l };
        let v = match v {
            Value::Num(n) => Value::Num(n.max(0.0)),
            Value::Lp(l) => Value::Lp(lp(*l)),
            Value::Size(Size::Lp(l)) => Value::Size(Size::Lp(lp(*l))),
            Value::Lp2(pair) => Value::Lp2(pair.map(lp)),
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

fn lp_mix(a: &LP, b: &LP, t: f32) -> Option<LP> {
    // A length with the limits of `min()` or `max()` has no value between two ends.
    let plain = |l: &LP| l.lo == f32::NEG_INFINITY && l.hi == f32::INFINITY;
    (plain(a) && plain(b)).then(|| LP::new(lerp(a.px, b.px, t), lerp(a.percent, b.percent, t)))
}

fn color_mix(a: Color, b: Color, t: f32) -> Color {
    // The colors are interpolated with the alpha multiplied in.
    let (aa, ba) = (a.a as f32 / 255.0, b.a as f32 / 255.0);
    let alpha = lerp(aa, ba, t);
    if alpha <= 0.0 {
        return Color::TRANSPARENT;
    }
    let channel = |x: u8, y: u8| (lerp(x as f32 * aa, y as f32 * ba, t) / alpha).round().clamp(0.0, 255.0) as u8;
    Color { r: channel(a.r, b.r), g: channel(a.g, b.g), b: channel(a.b, b.b), a: (alpha * 255.0).round().clamp(0.0, 255.0) as u8 }
}

/// The value between `a` and `b` at `t`, or `None` if the two values have no values between them.
fn interpolate(a: &Value, b: &Value, t: f32) -> Option<Value> {
    Some(match (a, b) {
        (Value::Num(x), Value::Num(y)) => Value::Num(lerp(*x, *y, t)),
        (Value::Lp(x), Value::Lp(y)) => Value::Lp(lp_mix(x, y, t)?),
        (Value::Size(Size::Lp(x)), Value::Size(Size::Lp(y))) => Value::Size(Size::Lp(lp_mix(x, y, t)?)),
        (Value::Color(x), Value::Color(y)) => Value::Color(color_mix(*x, *y, t)),
        (Value::Lp2(x), Value::Lp2(y)) => Value::Lp2([lp_mix(&x[0], &y[0], t)?, lp_mix(&x[1], &y[1], t)?]),
        (Value::Num2(x), Value::Num2(y)) => Value::Num2([lerp(x[0], y[0], t), lerp(x[1], y[1], t)]),
        (Value::Transform(x), Value::Transform(y)) => Value::Transform(transform_mix(x, y, t)?),
        (Value::Shadows(x), Value::Shadows(y)) => Value::Shadows(shadows_mix(x, y, t)?),
        (Value::Filters(x), Value::Filters(y)) => Value::Filters(filters_mix(x, y, t)?),
        (Value::LineHeight(LineHeight::Number(x)), Value::LineHeight(LineHeight::Number(y))) => Value::LineHeight(LineHeight::Number(lerp(*x, *y, t))),
        (Value::LineHeight(LineHeight::Px(x)), Value::LineHeight(LineHeight::Px(y))) => Value::LineHeight(LineHeight::Px(lerp(*x, *y, t))),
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

/// The value at `t`. Two values without values between them change at the middle.
fn mix(a: &Value, b: &Value, t: f32) -> Value {
    interpolate(a, b, t).unwrap_or_else(|| if t < 0.5 { a.clone() } else { b.clone() })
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
    }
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
            out.push(match (x, y) {
                (Op::Translate(ax, ay), Op::Translate(bx, by)) => Op::Translate(lp_mix(&ax, &bx, t)?, lp_mix(&ay, &by, t)?),
                (Op::Scale(ax, ay), Op::Scale(bx, by)) => Op::Scale(lerp(ax, bx, t), lerp(ay, by, t)),
                (Op::Rotate(x), Op::Rotate(y)) => Op::Rotate(lerp(x, y, t)),
                (Op::Skew(ax, ay), Op::Skew(bx, by)) => Op::Skew(lerp(ax, bx, t), lerp(ay, by, t)),
                (Op::Matrix(x), Op::Matrix(y)) => Op::Matrix(matrix_mix(x, y, t)),
                _ => return None,
            });
        }
        Some(out)
    };
    if let Some(list) = pairs() {
        return Some(list.into());
    }
    Some(Rc::from(vec![Op::Matrix(matrix_mix(list_matrix(a)?, list_matrix(b)?, t))]))
}

/// The matrix of a list of functions, or `None` if a translation has a percentage: its length needs the box.
fn list_matrix(ops: &[Op]) -> Option<[f32; 6]> {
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
    // `text-decoration-color` gives `decor_color`, which the descendants inherit.
    if p.inherited() || p == P::TextDecorationColor {
        return Damage::Inherit;
    }
    match p {
        P::Opacity | P::BackgroundColor | P::BorderTopColor | P::BorderRightColor | P::BorderBottomColor | P::BorderLeftColor
        | P::BorderTopLeftRadius | P::BorderTopRightRadius | P::BorderBottomRightRadius | P::BorderBottomLeftRadius
        | P::OutlineColor | P::OutlineWidth | P::OutlineOffset | P::ColumnRuleColor | P::ColumnRuleWidth | P::BoxShadow | P::Transform | P::TransformOrigin
        | P::Translate | P::Rotate | P::Scale | P::Filter | P::BackdropFilter => Damage::Paint,
        _ => Damage::Layout,
    }
}

/// An event of a transition or of an animation that the page dispatches.
pub(crate) struct EffectEvent {
    pub node: NodeId,
    /// The type of the event, for example `transitionend`.
    pub kind: &'static str,
    /// The name of the property of a transition, or the name of an animation.
    pub name: String,
    /// The value of `elapsedTime`, in seconds.
    pub elapsed: f64,
}

struct Transition {
    prop: Prop,
    from: Value,
    to: Value,
    /// The time at which the delay ends.
    start: f64,
    delay: f64,
    duration: f64,
    easing: Easing,
    /// True after `transitionstart`.
    started: bool,
    /// The start value of the transition that this transition reversed, and the part of the full duration that
    /// this transition has (CSS Transitions, section 3.1: faster reversing of interrupted transitions).
    reversing_start: Value,
    reversing_factor: f64,
}

impl Transition {
    /// The progress after the timing function.
    fn progress(&self, now: f64) -> f64 {
        let t = if now < self.start {
            0.0
        } else if self.duration <= 0.0 {
            1.0
        } else {
            ((now - self.start) / self.duration).min(1.0)
        };
        ease(&self.easing, t)
    }

    fn value(&self, now: f64) -> Value {
        mix(&self.from, &self.to, self.progress(now) as f32)
    }

    fn event(&self, node: NodeId, kind: &'static str, elapsed: f64) -> EffectEvent {
        EffectEvent { node, kind, name: self.prop.name().to_string(), elapsed: elapsed / 1000.0 }
    }

    /// Makes the events of a new transition: `transitionrun`, and `transitionstart` if it has no delay.
    fn begin(mut self, node: NodeId, now: f64, events: &mut Vec<EffectEvent>) -> Transition {
        events.push(self.event(node, "transitionrun", 0.0));
        if now >= self.start {
            self.started = true;
            events.push(self.event(node, "transitionstart", (-self.delay).clamp(0.0, self.duration)));
        }
        self
    }

    /// The time since the start of the transition, as `elapsedTime` gives it.
    fn elapsed(&self, now: f64) -> f64 {
        (now - self.start).clamp(0.0, self.duration)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Before,
    Active,
    After,
}

/// One keyframe with the values of an element: the base style with the declarations of the keyframe.
struct Frame {
    offset: f64,
    easing: Option<Easing>,
    style: ComputedStyle,
    /// The properties that the keyframe sets.
    props: Vec<Prop>,
}

struct Animation {
    name: Rc<str>,
    /// The time at which the animation started. A pause moves it.
    start: f64,
    /// The time since `start` at which a paused animation stays.
    hold: Option<f64>,
    duration: f64,
    delay: f64,
    iterations: f64,
    direction: AnimationDirection,
    fill: AnimationFillMode,
    easing: Easing,
    frames: Vec<Frame>,
    /// The properties that the keyframes set.
    props: Vec<Prop>,
    /// The phase and the iteration at the last `advance`: the events come from their changes.
    phase: Phase,
    iteration: f64,
}

impl Animation {
    /// The time since the end of the delay.
    fn active_time(&self, now: f64) -> f64 {
        self.hold.unwrap_or(now - self.start) - self.delay
    }

    fn active_duration(&self) -> f64 {
        if self.duration <= 0.0 {
            0.0
        } else {
            self.duration * self.iterations
        }
    }

    fn phase(&self, now: f64) -> Phase {
        let t = self.active_time(now);
        if t < 0.0 {
            Phase::Before
        } else if t >= self.active_duration() {
            Phase::After
        } else {
            Phase::Active
        }
    }

    /// The progress in the keyframes (0 to 1, after the direction) and the number of the iteration, or `None`
    /// if the animation has no effect now.
    fn progress(&self, now: f64) -> Option<(f64, f64)> {
        let phase = self.phase(now);
        let fills = |a: AnimationFillMode| self.fill == a || self.fill == AnimationFillMode::Both;
        let overall = match phase {
            Phase::Before if fills(AnimationFillMode::Backwards) => 0.0,
            Phase::After if fills(AnimationFillMode::Forwards) => self.iterations,
            Phase::Active => self.active_time(now) / self.duration,
            _ => return None,
        };
        let (mut iteration, mut simple) = if overall.is_finite() { (overall.floor(), overall - overall.floor()) } else { (0.0, 1.0) };
        // The end of the last iteration is the end of the keyframes, not their start.
        if simple == 0.0 && phase == Phase::After && iteration > 0.0 {
            simple = 1.0;
            iteration -= 1.0;
        }
        let odd = iteration % 2.0 == 1.0;
        let reversed = match self.direction {
            AnimationDirection::Normal => false,
            AnimationDirection::Reverse => true,
            AnimationDirection::Alternate => odd,
            AnimationDirection::AlternateReverse => !odd,
        };
        Some((if reversed { 1.0 - simple } else { simple }, iteration))
    }

    /// Puts the values of the animation at `now` into `s`. `base` gives the value of a property for a place
    /// before the first keyframe that has it, and after the last one.
    fn apply(&self, s: &mut ComputedStyle, base: &ComputedStyle, now: f64) {
        let Some((p, _)) = self.progress(now) else { return };
        for &prop in &self.props {
            let (mut from, mut to): (Option<&Frame>, Option<&Frame>) = (None, None);
            for f in self.frames.iter().filter(|f| f.props.contains(&prop)) {
                if f.offset <= p {
                    from = Some(f);
                } else if to.is_none() {
                    to = Some(f);
                }
            }
            let (o0, easing, s0) = from.map_or((0.0, None, base), |f| (f.offset, f.easing, &f.style));
            let (o1, s1) = to.map_or((1.0, base), |f| (f.offset, &f.style));
            let local = if o1 > o0 { ((p - o0) / (o1 - o0)).clamp(0.0, 1.0) } else { 0.0 };
            let t = ease(&easing.unwrap_or(self.easing), local) as f32;
            match (get(prop, s0), get(prop, s1)) {
                (Some(a), Some(b)) => set(prop, s, &mix(&a, &b, t)),
                // A property without a `Value` takes the value of the nearer keyframe.
                _ => prop.copy(s, if t < 0.5 { s0 } else { s1 }),
            }
        }
    }

    fn event(&self, node: NodeId, kind: &'static str, elapsed: f64) -> EffectEvent {
        EffectEvent { node, kind, name: self.name.to_string(), elapsed: elapsed / 1000.0 }
    }

    /// Makes the events for the change of the phase and of the iteration since the last call.
    fn advance(&mut self, now: f64, node: NodeId, events: &mut Vec<EffectEvent>) {
        let phase = self.phase(now);
        let iteration = if phase == Phase::Active { (self.active_time(now) / self.duration).floor() } else { 0.0 };
        let start = (-self.delay).clamp(0.0, self.active_duration());
        match (self.phase, phase) {
            (Phase::Before, Phase::Active) => events.push(self.event(node, "animationstart", start)),
            (Phase::Before, Phase::After) => {
                events.push(self.event(node, "animationstart", start));
                events.push(self.event(node, "animationend", self.active_duration()));
            }
            (Phase::Active, Phase::Active) if iteration != self.iteration => {
                events.push(self.event(node, "animationiteration", iteration * self.duration))
            }
            (Phase::Active, Phase::After) => events.push(self.event(node, "animationend", self.active_duration())),
            _ => {}
        }
        self.phase = phase;
        self.iteration = iteration;
    }

    /// The time at which the animation needs the next `tick`, or `None` if time does not change it.
    fn wake(&self, now: f64) -> Option<f64> {
        if self.hold.is_some() {
            return None;
        }
        match self.phase(now) {
            Phase::Before => Some(self.start + self.delay),
            Phase::Active => Some(now + FRAME_MS),
            Phase::After => None,
        }
    }
}

/// The effects of one element.
struct Element {
    /// The style of the cascade, without the effects.
    base: Rc<ComputedStyle>,
    transitions: Vec<Transition>,
    animations: Vec<Animation>,
    /// The number of the cascade pass that saw the element last.
    pass: u64,
    /// The elements get their events in the order in which they got their first effect.
    order: u64,
}

impl Element {
    /// The base style with the effects at `now`. An animation wins over a transition.
    fn compose(&self, now: f64) -> ComputedStyle {
        let mut s = (*self.base).clone();
        for t in &self.transitions {
            set(t.prop, &mut s, &t.value(now));
        }
        for a in &self.animations {
            a.apply(&mut s, &self.base, now);
        }
        // The values that depend on other properties, as the cascade computes them.
        s.opacity = s.opacity.clamp(0.0, 1.0);
        if s.text_decoration_line.0 != 0 {
            s.decor_color = s.text_decoration_color.resolve(s.color);
        }
        s
    }

    /// The properties that the effects can change.
    fn props(&self) -> Vec<Prop> {
        let mut props: Vec<Prop> = self.transitions.iter().map(|t| t.prop).collect();
        for a in &self.animations {
            for p in &a.props {
                if !props.contains(p) {
                    props.push(*p);
                }
            }
        }
        props
    }
}

/// What the cascade gives to `Animator::restyle`: the `@keyframes` rules, and the values of a keyframe.
pub(crate) trait KeyframeSource {
    fn keyframes(&self, name: &str) -> Option<&Keyframes>;
    /// The base style with the declarations of a keyframe, and the properties that the declarations set.
    fn keyframe_style(&self, decls: &[Declaration], base: &ComputedStyle, parent: &ComputedStyle) -> (ComputedStyle, Vec<Prop>);
}

/// The transitions and the animations of a document.
#[derive(Default)]
pub(crate) struct Animator {
    /// The time of the last `tick`.
    now: f64,
    elements: HashMap<NodeId, Element>,
    events: Vec<EffectEvent>,
    pass: u64,
    next_order: u64,
}

/// The duration, the delay, and the timing function of the transition of a property, if `transition-property`
/// has the property. The last item that matches wins.
fn transition_for(style: &ComputedStyle, p: Prop) -> Option<(f64, f64, Easing)> {
    let items = &style.transition_property.0;
    let i = items.iter().rposition(|item| match item {
        TransitionProperty::All => true,
        TransitionProperty::None => false,
        TransitionProperty::Name(name) => **name == *p.name() || shorthand(name).is_some_and(|list| list.contains(&p)),
    })?;
    Some((*style.transition_duration.get(i) as f64, *style.transition_delay.get(i) as f64, *style.transition_timing_function.get(i)))
}

impl Animator {
    pub(crate) fn has(&self, node: NodeId) -> bool {
        self.elements.contains_key(&node)
    }

    /// The nodes that the animator holds. The page keeps them for the GC while a script runs.
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.elements.keys().copied().chain(self.events.iter().map(|e| e.node))
    }

    /// Drops the effects and the events of the nodes that are not in the document.
    pub(crate) fn forget(&mut self, gone: &dyn Fn(&NodeId) -> bool) {
        self.elements.retain(|n, _| !gone(n));
        self.events.retain(|e| !gone(&e.node));
    }

    /// Sets the time, if no effect runs. A page without effects does not call `pump` for each frame, so the time
    /// of the last `tick` can be old: a transition that starts now must start at the time of the Clock.
    pub(crate) fn sync(&mut self, now: f64) {
        if self.next_wake().is_none() {
            self.now = now;
        }
    }

    pub(crate) fn begin_pass(&mut self) {
        self.pass += 1;
    }

    /// Drops the effects of an element that has no box.
    pub(crate) fn drop_effects(&mut self, node: NodeId) {
        self.elements.remove(&node);
    }

    /// Drops the effects of the elements that a cascade pass for the full document did not see: they are not in
    /// the document. A pass for a part of the document does not call this function.
    pub(crate) fn end_pass(&mut self) {
        let pass = self.pass;
        self.elements.retain(|_, el| el.pass == pass);
    }

    /// Gives the style of an element with its effects. `style` is the style of the cascade. `slot` is the style
    /// slot: the style of the last pass. See the comment of the module.
    pub(crate) fn restyle(
        &mut self,
        node: NodeId,
        style: ComputedStyle,
        slot: Option<&Rc<ComputedStyle>>,
        parent: &ComputedStyle,
        source: &dyn KeyframeSource,
    ) -> ComputedStyle {
        let now = self.now;
        let base = Rc::new(style);
        let old = self.elements.remove(&node);
        // The style before the change: the base style of the last pass. An element without effects has it in its slot.
        // An element that had no box starts no transition.
        let before = old.as_ref().map(|el| el.base.clone()).or_else(|| slot.cloned()).filter(|s| s.display != Display::None);
        let mut el = old.unwrap_or_else(|| {
            self.next_order += 1;
            Element { base: base.clone(), transitions: Vec::new(), animations: Vec::new(), pass: 0, order: self.next_order }
        });
        el.base = base.clone();
        el.pass = self.pass;

        // The animations: one for each name of `animation-name` that has an `@keyframes` rule.
        let mut old_animations = std::mem::take(&mut el.animations);
        for (i, name) in base.animation_name.0.iter().enumerate() {
            let Some(name) = name else { continue };
            let Some(rule) = source.keyframes(name) else { continue };
            let mut a = match old_animations.iter().position(|a| a.name == *name) {
                Some(at) => old_animations.remove(at),
                None => Animation {
                    name: name.clone(),
                    start: now,
                    hold: None,
                    duration: 0.0,
                    delay: 0.0,
                    iterations: 1.0,
                    direction: AnimationDirection::Normal,
                    fill: AnimationFillMode::None,
                    easing: Easing::EASE,
                    frames: Vec::new(),
                    props: Vec::new(),
                    phase: Phase::Before,
                    iteration: 0.0,
                },
            };
            a.duration = *base.animation_duration.get(i) as f64;
            a.delay = *base.animation_delay.get(i) as f64;
            a.iterations = *base.animation_iteration_count.get(i) as f64;
            a.direction = *base.animation_direction.get(i);
            a.fill = *base.animation_fill_mode.get(i);
            a.easing = *base.animation_timing_function.get(i);
            let paused = *base.animation_play_state.get(i) == AnimationPlayState::Paused;
            match (paused, a.hold) {
                (true, None) => a.hold = Some(now - a.start),
                (false, Some(held)) => {
                    a.start = now - held;
                    a.hold = None;
                }
                _ => {}
            }
            a.frames.clear();
            a.props.clear();
            for k in &rule.frames {
                let (style, props) = source.keyframe_style(&k.declarations, &base, parent);
                // `display` and the properties of the effects are not animated.
                let props: Vec<Prop> = props
                    .into_iter()
                    .filter(|p| !matches!(p, Prop::Display | Prop::Position | Prop::Float) && !p.name().starts_with("animation-") && !p.name().starts_with("transition-"))
                    .collect();
                for p in &props {
                    if !a.props.contains(p) {
                        a.props.push(*p);
                    }
                }
                a.frames.push(Frame { offset: k.offset as f64, easing: k.easing, style, props });
            }
            a.advance(now, node, &mut self.events);
            el.animations.push(a);
        }
        for a in old_animations {
            if a.phase != Phase::After {
                self.events.push(a.event(node, "animationcancel", a.active_time(now).clamp(0.0, a.active_duration())));
            }
        }

        // The transitions: one for each property whose base value changed.
        if let Some(before) = before {
            for &p in ANIMATABLE {
                let (Some(old_value), Some(new_value)) = (get(p, &before), get(p, &base)) else { continue };
                let wanted = transition_for(&base, p).filter(|(duration, delay, _)| duration.max(0.0) + delay > 0.0);
                match el.transitions.iter().position(|t| t.prop == p) {
                    Some(at) => {
                        if el.transitions[at].to == new_value && wanted.is_some() {
                            continue;
                        }
                        // The value changed again, or the style has no transition for the property: the transition
                        // stops. A new transition starts from the value of now.
                        let old = el.transitions.remove(at);
                        let current = old.value(now);
                        self.events.push(old.event(node, "transitioncancel", old.elapsed(now)));
                        let Some((duration, delay, easing)) = wanted else { continue };
                        if current == new_value || interpolate(&current, &new_value, 0.5).is_none() {
                            continue;
                        }
                        let mut t = Transition {
                            prop: p,
                            from: current.clone(),
                            to: new_value.clone(),
                            start: now + delay,
                            delay,
                            duration,
                            easing,
                            started: false,
                            reversing_start: current,
                            reversing_factor: 1.0,
                        };
                        if new_value == old.reversing_start {
                            // The transition goes back: it takes the part of the time that the first one used.
                            let factor = (old.progress(now) * old.reversing_factor + (1.0 - old.reversing_factor)).clamp(0.0, 1.0);
                            t.delay = if delay < 0.0 { delay * factor } else { delay };
                            t.start = now + t.delay;
                            t.duration = duration * factor;
                            t.reversing_start = old.to.clone();
                            t.reversing_factor = factor;
                        }
                        el.transitions.push(t.begin(node, now, &mut self.events));
                    }
                    None => {
                        let Some((duration, delay, easing)) = wanted else { continue };
                        if old_value == new_value || interpolate(&old_value, &new_value, 0.5).is_none() {
                            continue;
                        }
                        let t = Transition {
                            prop: p,
                            from: old_value.clone(),
                            to: new_value,
                            start: now + delay,
                            delay,
                            duration,
                            easing,
                            started: false,
                            reversing_start: old_value,
                            reversing_factor: 1.0,
                        };
                        el.transitions.push(t.begin(node, now, &mut self.events));
                    }
                }
            }
        }

        let out = el.compose(now);
        if !el.transitions.is_empty() || !el.animations.is_empty() {
            self.elements.insert(node, el);
        }
        out
    }

    /// Moves the time to `now`: makes the events, removes the transitions that ended, and writes the style of each
    /// element with an effect into its style slot. With `restyle_follows` the cascade runs after this call, so the
    /// function does not write the slots. Returns the damage (`None`, `Paint`, or `Layout`), and for each element
    /// whose new style needs no layout the old and the new style of its slot. For each element with a change of an
    /// inherited property, the function asks the document for new styles for the descendants.
    pub(crate) fn tick(&mut self, now: f64, dom: &mut Dom, restyle_follows: bool) -> (Damage, Vec<Patch>) {
        let mut damage = Damage::None;
        let mut patches = Vec::new();
        if self.elements.is_empty() || now == self.now {
            self.now = now;
            return (damage, patches);
        }
        self.now = now;
        let mut nodes: Vec<(u64, NodeId)> = self.elements.iter().map(|(n, el)| (el.order, *n)).collect();
        nodes.sort();
        for (_, node) in nodes {
            let Some(el) = self.elements.get_mut(&node) else { continue };
            let props = el.props();
            for a in &mut el.animations {
                a.advance(now, node, &mut self.events);
            }
            let events = &mut self.events;
            el.transitions.retain_mut(|t| {
                if !t.started && now >= t.start {
                    t.started = true;
                    events.push(t.event(node, "transitionstart", (-t.delay).clamp(0.0, t.duration)));
                }
                if now >= t.start + t.duration {
                    events.push(t.event(node, "transitionend", t.duration));
                    return false;
                }
                true
            });
            if restyle_follows {
                continue;
            }
            let Some(old) = dom.style(node).cloned() else { continue };
            let new = el.compose(now);
            // The largest damage of a property whose value changed. A property without a `Value` counts as changed.
            let d = props.iter().filter(|p| get(**p, &old) != get(**p, &new) || get(**p, &old).is_none()).map(|p| damage_of(*p)).max().unwrap_or(Damage::None);
            if d == Damage::None {
                continue;
            }
            let new = Rc::new(new);
            dom.set_style(node, Some(new.clone()));
            if d == Damage::Inherit {
                crate::dom::request_restyle(dom, node);
            }
            // A filter that becomes `none`, or the reverse, changes the containing blocks: `same_layout` is false.
            if matches!(d, Damage::Paint | Damage::Inherit) && old.same_layout(&new) {
                patches.push((old, new));
                damage = damage.max(Damage::Paint);
            } else {
                damage = damage.max(Damage::Layout);
            }
        }
        if !restyle_follows {
            // An element whose effects ended has its base values in the slot now. Before a cascade pass the element
            // stays: its slot has the values of the last frame, and `restyle` needs its base style.
            self.elements.retain(|_, el| !el.transitions.is_empty() || !el.animations.is_empty());
        }
        (damage, patches)
    }

    /// The time at which the page must call `pump` again for the effects, or `None` if no effect needs it.
    pub(crate) fn next_wake(&self) -> Option<f64> {
        if !self.events.is_empty() {
            return Some(self.now);
        }
        let now = self.now;
        let mut wake: Option<f64> = None;
        for el in self.elements.values() {
            let transitions = el.transitions.iter().map(|t| Some(if now < t.start { t.start } else { now + FRAME_MS }));
            let animations = el.animations.iter().map(|a| a.wake(now));
            for w in transitions.chain(animations).flatten() {
                wake = Some(wake.map_or(w, |x| x.min(w)));
            }
        }
        wake
    }

    pub(crate) fn take_events(&mut self) -> Vec<EffectEvent> {
        std::mem::take(&mut self.events)
    }
}

/// Samples the effects of the page at the time of the Clock and marks the stages that must run again.
/// `Page::pump` calls it before style and layout.
pub(crate) fn sample(core: &mut Core, dom: &mut Dom) {
    let now = core.script_clock();
    let restyle_follows = core.full_restyle_follows(dom);
    let (damage, patches) = core.animator.tick(now, dom, restyle_follows);
    match damage {
        Damage::None => {}
        Damage::Inherit | Damage::Layout => core.layout_dirty = true,
        // Only paint properties changed: the fragment tree stays, and its fragments get the new styles.
        Damage::Paint => core.patch_styles(&patches),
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
                .with("pseudoElement", EventField::Text(String::new()));
            self.dispatch_event(e.node, event);
        }
    }
}
